//! Aviso por cima do jogo com uma janela nossa: transparente, sem foco e sem receber clique.
//! Não toca no processo do jogo. Uso: `prova-overlay <segundos>`.

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::SHQueryUserNotificationState, WindowsAndMessaging::*},
    },
    core::w,
};

const WIDTH: i32 = 340;
const HEIGHT: i32 = 72;
const MARGIN: i32 = 24;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let seconds = std::env::args().nth(1).ok_or("uso: prova-overlay <segundos>")?.parse()?;
    // SAFETY: a classe e a janela são desta thread, e os textos são estáticos.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("RewindeckOverlay"),
            hbrBackground: CreateSolidBrush(COLORREF(0x0020_1A18)),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let left = GetSystemMetrics(SM_CXSCREEN) - WIDTH - MARGIN;
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Rewindeck"),
            WS_POPUP,
            left,
            MARGIN,
            WIDTH,
            HEIGHT,
            None,
            None,
            Some(instance),
            None,
        )?;
        SetLayeredWindowAttributes(window, COLORREF(0), 235, LWA_ALPHA)?;
        let before = GetForegroundWindow();
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        println!("foco mantido ao abrir: {}", GetForegroundWindow() == before);

        let end = Instant::now() + Duration::from_secs(seconds);
        let mut next = Instant::now();
        let mut last = None;
        while Instant::now() < end {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            if Instant::now() >= next {
                next += Duration::from_millis(500);
                // Um jogo sem borda também pode se pôr no topo: pedimos o topo de novo.
                SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
                let under = WindowFromPoint(POINT { x: left + WIDTH / 2, y: MARGIN + HEIGHT / 2 });
                // 3 é jogo em tela cheia exclusiva, onde esta janela não aparece.
                let state = (SHQueryUserNotificationState()?.0, under != window, GetForegroundWindow() != window);
                if last != Some(state) {
                    println!("estado da tela {}, clique passa: {}, sem foco: {}", state.0, state.1, state.2);
                    last = Some(state);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        DestroyWindow(window)?;
    }
    Ok(())
}

extern "system" fn procedure(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    // SAFETY: o desenho usa só a janela recebida, dentro de BeginPaint e EndPaint.
    unsafe {
        if message == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let context = BeginPaint(window, &mut paint);
            let accent = CreateSolidBrush(COLORREF(0x004A_4AFF));
            FillRect(context, &RECT { left: 0, top: 0, right: 5, bottom: HEIGHT }, accent);
            let _ = DeleteObject(accent.into());
            SetBkMode(context, TRANSPARENT);
            SetTextColor(context, COLORREF(0x00FF_FFFF));
            let mut area = RECT { left: 24, top: 0, right: WIDTH, bottom: HEIGHT };
            let mut text: Vec<u16> = "Rewindeck: replay ligado".encode_utf16().collect();
            DrawTextW(context, &mut text, &mut area, DT_SINGLELINE | DT_VCENTER);
            let _ = EndPaint(window, &paint);
            return LRESULT(0);
        }
        DefWindowProcW(window, message, first, second)
    }
}
