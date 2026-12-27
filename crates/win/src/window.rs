//! As janelas deste programa: fora da captura, sem borda, e mostradas sem tirar o foco do jogo.

use std::sync::{
    OnceLock,
    atomic::{AtomicI32, Ordering},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::*,
            Gdi::{
                BLACKNESS, COMPLEXREGION, CombineRgn, CreateRectRgn, DeleteObject, GetDC, GetMonitorInfoW, MONITOR_DEFAULTTONULL,
                MONITORINFO, MonitorFromPoint, PatBlt, RGN_DIFF, ReleaseDC, SetWindowRgn,
            },
        },
        System::Threading::GetCurrentThreadId,
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::BOOL,
};

/// Pedidos internos do tema do Windows para pintar o título e a moldura. Não estão no SDK.
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

static MONITORS_CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Chama isto quando um monitor entra, sai ou muda, ou o principal passa a ser outro. Só vale a primeira vez, e só depois de
/// `prepare`. Roda na thread das janelas, uma vez por janela: não pode demorar.
pub fn when_monitors_change(act: impl Fn() + Send + Sync + 'static) {
    if MONITORS_CHANGED.set(Box::new(act)).is_err() {
        tracing::debug!("já havia quem ouvisse a troca de monitor");
    }
}

/// Apaga a borda, a sombra e o canto redondo que o Windows põe nas janelas com estes títulos.
/// Verdadeiro quando todas já existem. Chame na thread das janelas.
pub fn prepare(titles: &[&str]) -> bool {
    let windows: Vec<HWND> = titles.iter().filter_map(|title| find(title)).collect();
    if windows.len() < titles.len() {
        return false;
    }
    for window in windows {
        // O Windows 10 não conhece os dois e recusa. Lá também não há o que apagar.
        // `DWMWA_NCRENDERING_POLICY` fica como está: desligada, o Windows pinta a moldura cinza antiga por cima da janela.
        for (attribute, value) in [(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32)] {
            // SAFETY: os dois atributos são números de 4 bytes, e o ponteiro vale durante a chamada.
            if let Err(error) = unsafe { DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), size_of::<u32>() as u32) } {
                tracing::debug!("DwmSetWindowAttribute {}: {error}", attribute.0);
            }
        }
        // SAFETY: a janela é desta thread e está viva, e a função vale enquanto o programa roda. Pedir de novo não repete.
        if !unsafe { SetWindowSubclass(window, Some(without_frame), 1, 0) }.as_bool() {
            tracing::error!("uma janela pode mostrar a barra de título antiga do Windows");
        }
    }
    true
}

/// O `winit` só esconde a barra de título: para o Windows a janela ainda tem uma. Numa janela com recorte quem pinta a barra é o
/// próprio Windows, no estilo antigo e por cima do nosso desenho, sempre que ela abre, fecha ou ganha o foco.
unsafe extern "system" fn without_frame(window: HWND, message: u32, wide: WPARAM, long: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match message {
        WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => LRESULT(0),
        WM_WINDOWPOSCHANGING => cut_size(window, message, wide, long, monitor_size()),
        WM_DISPLAYCHANGE => {
            if let Some(act) = MONITORS_CHANGED.get() {
                act();
            }
            // SAFETY: os mesmos valores que o Windows mandou.
            unsafe { DefSubclassProc(window, message, wide, long) }
        }
        // -1 é como se pede a troca de foco sem a pintura.
        // SAFETY: são os valores que o Windows mandou para esta janela.
        WM_NCACTIVATE => unsafe { DefSubclassProc(window, message, wide, LPARAM(-1)) },
        // SAFETY: os mesmos valores, sem mudança.
        _ => unsafe { DefSubclassProc(window, message, wide, long) },
    }
}

/// O maior lado que a placa aceita desenhar, no mínimo que o `wgpu` promete.
const LARGEST: i32 = 8192;

/// Impede que a janela com este título passe do que a placa desenha. Falso se ela ainda não existe. As de `prepare` já vêm assim.
///
/// Quando a escala do monitor muda, o `winit` multiplica o tamanho da janela por ela: 3840 pixels a 300% viram 11520.
pub fn limit_size(title: &str) -> bool {
    let Some(window) = find(title) else { return false };
    // SAFETY: a janela é desta thread e está viva, e a função vale enquanto o programa roda. Pedir de novo não repete.
    if !unsafe { SetWindowSubclass(window, Some(within_limits), 2, 0) }.as_bool() {
        tracing::error!("a janela pode não resistir a uma troca de monitor");
    }
    true
}

unsafe extern "system" fn within_limits(window: HWND, message: u32, wide: WPARAM, long: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match message {
        WM_WINDOWPOSCHANGING => cut_size(window, message, wide, long, (LARGEST, LARGEST)),
        // SAFETY: os mesmos valores que o Windows mandou.
        _ => unsafe { DefSubclassProc(window, message, wide, long) },
    }
}

/// Deixa os outros decidirem o tamanho novo, e corta o que passar.
fn cut_size(window: HWND, message: u32, wide: WPARAM, long: LPARAM, (width, height): (i32, i32)) -> LRESULT {
    // SAFETY: nesta mensagem `long` aponta para um `WINDOWPOS` que quem recebe pode mudar, vivo até a volta.
    unsafe {
        let result = DefSubclassProc(window, message, wide, long);
        if let Some(position) = (long.0 as *mut WINDOWPOS).as_mut()
            && !position.flags.contains(SWP_NOSIZE)
        {
            (position.cx, position.cy) = (position.cx.min(width), position.cy.min(height));
        }
        result
    }
}

/// Tamanho do monitor que a sobreposição cobre. Zero: ninguém disse, e vale o principal.
static COVERED: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];

/// Diz que as janelas de `prepare` podem ter até este tamanho. Chame antes de aumentar.
pub fn cover((width, height): (u32, u32)) {
    for (covered, side) in COVERED.iter().zip([width, height]) {
        covered.store(side.min(LARGEST as u32) as i32, Ordering::Relaxed);
    }
}

/// O monitor que a sobreposição cobre, em pixels.
fn monitor_size() -> (i32, i32) {
    let [width, height] = COVERED.each_ref().map(|side| side.load(Ordering::Relaxed));
    if width > 0 && height > 0 {
        return (width, height);
    }
    // SAFETY: sem ponteiros. Zero quer dizer que o Windows não sabe.
    let side = |metric| match unsafe { GetSystemMetrics(metric) } {
        0 => LARGEST,
        side => side.min(LARGEST),
    };
    (side(SM_CXSCREEN), side(SM_CYSCREEN))
}

/// Tira da captura as janelas com estes títulos, ou as devolve.
pub fn exclude_from_capture(titles: &[&str], excluded: bool) {
    let affinity = if excluded { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    for window in titles.iter().filter_map(|title| find(title)) {
        // SAFETY: a janela é desta thread e está viva.
        if let Err(error) = unsafe { SetWindowDisplayAffinity(window, affinity) } {
            tracing::error!("SetWindowDisplayAffinity: {error}");
        }
    }
}

/// Recorta um pixel do canto de baixo desta janela. O Chrome, a Steam e o Discord param de desenhar quando uma janela
/// retangular os cobre, mesmo transparente, e o vídeo atrás da sobreposição ficava preto. Com recorte, eles seguem.
/// Vale até a janela mudar de tamanho: chame antes de mostrar.
pub fn keep_background_alive(title: &str) {
    let Some(window) = find(title) else { return };
    let mut rect = RECT::default();
    // SAFETY: a janela é desta thread e está viva, e a saída é local.
    if let Err(error) = unsafe { GetWindowRect(window, &mut rect) } {
        return tracing::error!("GetWindowRect: {error}");
    }
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    // SAFETY: as três regiões são desta função. A que `SetWindowRgn` aceita passa a ser do Windows; as outras são soltas aqui.
    unsafe {
        let (wanted, corner) = (CreateRectRgn(0, 0, width, height), CreateRectRgn(width - 1, height - 1, width, height));
        let cut = CombineRgn(Some(wanted), Some(wanted), Some(corner), RGN_DIFF) == COMPLEXREGION;
        let _ = DeleteObject(corner.into());
        if !cut || SetWindowRgn(window, Some(wanted), true) == 0 {
            tracing::error!("a sobreposição ficou sem o recorte: o que está atrás dela pode parar");
            let _ = DeleteObject(wanted.into());
        }
    }
}

/// Mostra a janela neste canto, em pixels, ou esconde se não houver um. Nunca ativa: o `winit` só respeita isso na
/// primeira vez, e depois tiraria o foco do jogo. Mover e mostrar vão juntos, para ela não piscar no lugar velho.
pub fn place(title: &str, corner: Option<(i32, i32)>) {
    let Some(window) = find(title) else { return };
    let change = if corner.is_some() { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW | SWP_NOMOVE };
    let (x, y) = corner.unwrap_or_default();
    // SAFETY: a janela é desta thread e está viva.
    let shown = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), x, y, 0, 0, change | SWP_NOSIZE | SWP_NOACTIVATE) };
    if let Err(error) = shown {
        tracing::error!("SetWindowPos em \"{title}\": {error}");
    }
}

/// Tira a janela da vista sem escondê-la: ela pinta como se estivesse na tela. É como mostrar uma janela sem o branco de antes
/// do primeiro quadro.
pub fn cloak(title: &str, cloaked: bool) {
    let Some(window) = find(title) else { return };
    let value = BOOL::from(cloaked);
    // SAFETY: o atributo é um `BOOL`, e o ponteiro vale durante a chamada.
    if let Err(error) = unsafe { DwmSetWindowAttribute(window, DWMWA_CLOAK, (&raw const value).cast(), size_of::<BOOL>() as u32) } {
        tracing::warn!("DWMWA_CLOAK: {error}");
    }
}

/// Se a janela está fora da vista por `cloak`.
pub fn is_cloaked(title: &str) -> bool {
    let Some(window) = find(title) else { return false };
    let mut value = 0_u32;
    // SAFETY: o atributo é um `DWORD`, e a saída é local.
    let read = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut value).cast(), size_of::<u32>() as u32) };
    read.inspect_err(|error| tracing::warn!("DWMWA_CLOAKED: {error}")).is_ok() && value != 0
}

/// Apaga o fundo que o Windows deu à janela, que é branco e aparece por trás do que ela deixa transparente. Chame com ela já
/// mostrada: escondida, não há onde pintar.
pub fn clear(title: &str) {
    let Some(window) = find(title) else { return };
    let mut area = RECT::default();
    // SAFETY: a janela é desta thread e está viva, a saída é local, e o contexto pego é solto aqui.
    unsafe {
        if GetClientRect(window, &mut area).is_err() {
            return;
        }
        let context = GetDC(Some(window));
        // Preto com transparência é nada.
        if !PatBlt(context, 0, 0, area.right, area.bottom, BLACKNESS).as_bool() {
            tracing::debug!("PatBlt em \"{title}\"");
        }
        ReleaseDC(Some(window), context);
    }
}

/// O monitor que começa neste canto sem a barra de tarefas, em pixels a partir do canto: esquerda, topo, direita e base.
pub fn work_area((x, y): (i32, i32)) -> Option<[i32; 4]> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: a saída é local e tem o tamanho declarado. Sem monitor ali, a segunda chamada recusa.
    let read = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL), &mut info) };
    let area = info.rcWork;
    read.as_bool().then_some([area.left - x, area.top - y, area.right - x, area.bottom - y])
}

/// Procura só nas janelas desta thread: outro programa pode ter uma com o mesmo título.
fn find(title: &str) -> Option<HWND> {
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: `collect` recebe o ponteiro desta lista e só roda até a chamada voltar.
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(collect), LPARAM(&raw mut windows as isize)) };
    windows.into_iter().find(|window| {
        let mut text = [0; 64];
        // SAFETY: escreve no máximo o tamanho da lista.
        let length = unsafe { GetWindowTextW(*window, &mut text) };
        String::from_utf16_lossy(&text[..length as usize]) == title
    })
}

unsafe extern "system" fn collect(window: HWND, windows: LPARAM) -> BOOL {
    // SAFETY: é o ponteiro que `find` passou, e ele espera a enumeração acabar.
    unsafe { &mut *(windows.0 as *mut Vec<HWND>) }.push(window);
    true.into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use windows::core::{HSTRING, w};

    use super::*;

    /// Uma janela escondida, e o tamanho com que ela fica depois de alguém pedir 11520 × 6477.
    fn asked_for_too_much(title: &str, protect: impl Fn()) -> (i32, i32) {
        // SAFETY: a janela é desta thread, some no fim, e a saída é local.
        unsafe {
            let title = HSTRING::from(title);
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), &title, WS_POPUP, 0, 0, 100, 100, None, None, None, None).unwrap();
            protect();
            SetWindowPos(window, None, 0, 0, 11520, 6477, SWP_NOACTIVATE | SWP_NOZORDER).unwrap();
            let mut area = RECT::default();
            GetClientRect(window, &mut area).unwrap();
            DestroyWindow(window).unwrap();
            (area.right, area.bottom)
        }
    }

    /// Foi assim que o programa parou de responder numa troca de monitor de 100% para 300%.
    #[test]
    fn no_window_grows_past_what_the_card_draws() {
        assert_eq!(asked_for_too_much("teste comum", || ()), (11520, 6477), "sem a proteção o Windows aceita");
        assert_eq!(asked_for_too_much("teste limite", || assert!(limit_size("teste limite"))), (LARGEST, 6477));
        assert_eq!(asked_for_too_much("teste monitor", || assert!(prepare(&["teste monitor"]))), monitor_size());
    }
}
