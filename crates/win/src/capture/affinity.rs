//! Janelas que pedem ao Windows para não ser capturadas. Só se lê o pedido: nada aqui muda ou contorna.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowDisplayAffinity, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        },
    },
    core::BOOL,
};

pub struct ProtectedWindow {
    pub title: String,
    /// Some da imagem, em vez de sair preta.
    pub invisible: bool,
}

/// As que estão à vista, menos as nossas.
pub fn protected_windows() -> Vec<ProtectedWindow> {
    let mut found: Vec<ProtectedWindow> = Vec::new();
    // SAFETY: `visit` só recebe este ponteiro durante a chamada, na mesma thread, e `found` não é usado enquanto isso.
    if let Err(error) = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut found as isize)) } {
        tracing::warn!("listar as janelas protegidas: {error}");
    }
    found
}

/// O NvFBC recusa a tela enquanto qualquer janela à vista pedir para não ser capturada, até uma nossa.
pub fn blocks_nvfbc() -> bool {
    let mut found = false;
    // SAFETY: `seek` só recebe este ponteiro durante a chamada, na mesma thread. Parar no meio também devolve erro, que aqui
    // não é falha.
    let _ = unsafe { EnumWindows(Some(seek), LPARAM(&raw mut found as isize)) };
    found
}

extern "system" fn seek(window: HWND, found: LPARAM) -> BOOL {
    let protected = is_protected(window);
    if protected {
        // SAFETY: `found` é o `bool` de `blocks_nvfbc`.
        unsafe { *(found.0 as *mut bool) = true };
    }
    (!protected).into()
}

fn is_protected(window: HWND) -> bool {
    let mut affinity = WDA_NONE.0;
    // SAFETY: só lê uma janela que pode até já ter fechado: aí falha, e o valor de partida quer dizer "sem proteção".
    unsafe {
        let _ = GetWindowDisplayAffinity(window, &mut affinity);
        affinity != WDA_NONE.0 && IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool()
    }
}

extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
    let (mut affinity, mut process) = (WDA_NONE.0, 0);
    // SAFETY: `found` é o vetor de `protected_windows`. As outras chamadas só leem uma janela que pode até já ter fechado:
    // nesse caso falham, e o valor de partida quer dizer "sem proteção".
    unsafe {
        let _ = GetWindowDisplayAffinity(window, &mut affinity);
        if affinity == WDA_NONE.0 || !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return true.into();
        }
        GetWindowThreadProcessId(window, Some(&mut process));
        if process != GetCurrentProcessId() {
            let mut title = [0; 256];
            let length = GetWindowTextW(window, &mut title);
            let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
            (*(found.0 as *mut Vec<ProtectedWindow>)).push(ProtectedWindow { title, invisible: affinity == WDA_EXCLUDEFROMCAPTURE.0 });
        }
    }
    true.into()
}
