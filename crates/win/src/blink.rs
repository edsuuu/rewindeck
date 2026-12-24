//! Janela que clareia e toca um bipe no mesmo instante, para a medida de sincronia.

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use rewindeck_core::{
    audio,
    contract::{Error, SECOND, Tick},
};
use rewindeck_engine::sources::Clock;
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{BLACK_BRUSH, FillRect, GetDC, GetStockObject, HBRUSH, ReleaseDC, WHITE_BRUSH},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

use crate::{capture_error, clock::SystemClock};

const SIDE: i32 = 400;
/// O clarão e o bipe duram um décimo de segundo.
const LENGTH: Tick = SECOND / 10;

/// Pisca a cada segundo até ser solto.
pub struct Blinker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Blinker {
    pub fn start(clock: Arc<SystemClock>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            if let Err(error) = blink(&clock, &stopped) {
                tracing::error!("a janela que pisca parou: {error}");
            }
        });
        Self { stop, thread: Some(thread) }
    }
}

impl Drop for Blinker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if self.thread.take().is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("a janela que pisca caiu");
        }
    }
}

fn blink(clock: &SystemClock, stop: &AtomicBool) -> Result<(), Error> {
    crate::start()?;
    let sound = |error: WasapiError| Error::Capture(format!("saída de som: {error}"));
    let mut client = DeviceEnumerator::new()
        .and_then(|devices| devices.get_default_device(Direction::Render))
        .and_then(|device| device.get_iaudioclient())
        .map_err(sound)?;
    let format = WaveFormat::new(32, 32, SampleType::Float, audio::RATE as usize, 2, None);
    let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 2 * LENGTH };
    client.initialize_client(&format, Direction::Render, mode, None).map_err(sound)?;
    let output = client.get_audiorenderclient().map_err(sound)?;
    // A saída anda vazia. Assim o bipe entra na próxima leitura do Windows, em até 10 ms, e não atrás de uma fila.
    client.start_stream().map_err(sound)?;
    let tone = |position: u32| 0.3 * (TAU * 1_000.0 * position as f32 / audio::RATE as f32).sin();
    let beep: Vec<u8> = (0..audio::RATE / 10).flat_map(|position| [tone(position); 2]).flat_map(|sample| sample.to_le_bytes()).collect();

    let window = Window::open()?;
    let mut lit = None;
    while !stop.load(Ordering::Relaxed) {
        window.answer();
        let now = clock.now().rem_euclid(SECOND) < LENGTH;
        if lit.replace(now) != Some(now) {
            window.paint(now);
            if now {
                output.write_to_device(&beep, None).map_err(sound)?;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    client.stop_stream().map_err(sound)
}

struct Window(HWND);

impl Window {
    /// No meio do monitor principal, na frente de tudo e sem tomar o teclado.
    fn open() -> Result<Self, Error> {
        // SAFETY: a classe STATIC é do Windows, e a janela é desta thread.
        let window = unsafe {
            let (left, top) = ((GetSystemMetrics(SM_CXSCREEN) - SIDE) / 2, (GetSystemMetrics(SM_CYSCREEN) - SIDE) / 2);
            let extended = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            CreateWindowExW(extended, w!("STATIC"), None, WS_POPUP | WS_VISIBLE, left, top, SIDE, SIDE, None, None, None, None)
        };
        window.map(Self).map_err(capture_error("CreateWindowExW"))
    }

    /// Janela que não atende o Windows ganha a película branca de "não está respondendo".
    fn answer(&self) {
        let mut message = MSG::default();
        // SAFETY: estrutura nossa, na thread dona da janela.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }

    fn paint(&self, lit: bool) {
        // SAFETY: a janela está viva, os pincéis são do Windows e o contexto é devolvido.
        unsafe {
            let context = GetDC(Some(self.0));
            let brush = GetStockObject(if lit { WHITE_BRUSH } else { BLACK_BRUSH });
            FillRect(context, &RECT { left: 0, top: 0, right: SIDE, bottom: SIDE }, HBRUSH(brush.0));
            ReleaseDC(Some(self.0), context);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a janela é desta thread.
        if let Err(error) = unsafe { DestroyWindow(self.0) } {
            tracing::debug!("DestroyWindow: {error}");
        }
    }
}
