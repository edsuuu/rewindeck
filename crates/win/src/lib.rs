//! Bordas do Windows. Tudo que é `unsafe` mora aqui.
#![cfg(windows)]

pub mod assemble;
pub mod audio;
pub mod blink;
pub mod capture;
pub mod clock;
pub mod device;
pub mod display;
pub mod elevation;
pub mod encode;
pub mod export;
pub mod fps;
pub mod game;
pub mod instance;
pub mod player;
pub mod startup;
pub mod window;

use rewindeck_core::contract::Error;
use windows::Win32::{
    System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
};

/// Primeira chamada do programa: recusa Windows antigo, pede medidas em pixels de verdade e prepara o COM desta thread.
/// Não use na thread que abre janela: a biblioteca de janelas precisa do outro modelo de COM e não abre.
pub fn start() -> Result<(), Error> {
    let build = device::windows_build();
    if build < device::OLDEST_BUILD {
        return Err(Error::OldWindows(build));
    }
    // Sem isto, num monitor com escala de 150% o Windows diz que 1920 × 1080 são 1280 × 720.
    // SAFETY: sem ponteiros. Falha se o processo já escolheu, e aí vale a escolha dele.
    if let Err(error) = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        tracing::debug!("SetProcessDpiAwarenessContext: {error}");
    }
    // SAFETY: sem ponteiros. Falha só se a thread já escolheu outro modelo, e a primeira chamada é nossa.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(capture_error("COM"))
}

/// Erro do Windows com a chamada que falhou, para o relatório dizer onde foi.
fn capture_error(call: &str) -> impl FnOnce(windows::core::Error) -> Error {
    move |error| Error::Capture(describe(call, &error))
}

fn encoder_error(call: &str) -> impl FnOnce(windows::core::Error) -> Error {
    move |error| Error::Encoder(describe(call, &error))
}

fn describe(call: &str, error: &windows::core::Error) -> String {
    format!("{call}: {} (0x{:08X})", error.message().trim(), error.code().0)
}
