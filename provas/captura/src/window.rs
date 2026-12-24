//! Janela nossa, toda clara, que pode pedir ao Windows para não ser capturada. Faz o papel do conteúdo protegido.

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::CreateSolidBrush,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

use crate::{
    Result,
    capture::{Source, Wgc},
};

/// Captura só a nossa janela e muda o tamanho dela aos 2 e aos 4 segundos.
pub fn resize() -> Result<()> {
    // SAFETY: a janela é desta thread e vive até o fim da função.
    unsafe {
        let window = create()?;
        let mut source = Wgc::window(window)?;
        let start = Instant::now();
        let mut events = Vec::new();
        let mut frames = 0;
        let mut sizes = [(2, 1280, 720), (4, 640, 360)].into_iter().peekable();
        while start.elapsed() < Duration::from_secs(6) {
            if let Some((_, width, height)) = sizes.next_if(|(second, ..)| start.elapsed() >= Duration::from_secs(*second)) {
                println!("{} ms: janela pedida em {width}x{height}", start.elapsed().as_millis());
                SetWindowPos(window, None, 0, 0, width, height, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)?;
            }
            if !pump() {
                break;
            }
            frames += source.poll(&mut events)?;
            for event in events.drain(..) {
                println!("{} ms: {event}", start.elapsed().as_millis());
            }
        }
        let size = source.image()?.map(|image| (image.width, image.height));
        println!("{frames} quadros; tamanho do último: {size:?}");
        drop(source);
        DestroyWindow(window)?;
    }
    Ok(())
}

/// Trata as mensagens pendentes. Falso quando a janela foi fechada.
fn pump() -> bool {
    let mut message = MSG::default();
    // SAFETY: `message` é nossa e só é lida depois de preenchida.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            if message.message == WM_QUIT {
                return false;
            }
            DispatchMessageW(&message);
        }
    }
    true
}

fn create() -> Result<HWND> {
    // SAFETY: classe e janela são desta thread, e os textos são estáticos.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("RewindeckProva"),
            hbrBackground: CreateSolidBrush(COLORREF(0x0000_C8FF)),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            class.lpszClassName,
            w!("Rewindeck: janela de teste"),
            WS_OVERLAPPEDWINDOW,
            200,
            150,
            960,
            540,
            None,
            None,
            Some(instance),
            None,
        )?;
        // Aparece sem tirar o foco de quem está usando o computador.
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(window)
    }
}

pub fn show(protected: bool, seconds: u64) -> Result<()> {
    // SAFETY: a janela é desta thread.
    unsafe {
        let window = create()?;
        if protected {
            SetWindowDisplayAffinity(window, WDA_MONITOR)?;
        }
        println!("janela aberta, protegida: {protected}");
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            if !pump() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        DestroyWindow(window)?;
    }
    Ok(())
}

extern "system" fn procedure(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    // SAFETY: repassa ao Windows os mesmos valores que ele mandou.
    unsafe {
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(window, message, first, second)
    }
}
