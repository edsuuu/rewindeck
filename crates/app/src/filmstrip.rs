//! Os quadros da faixa de corte, lidos numa thread enquanto o vídeo está aberto.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::ColorImage;
use rewindeck_ui::STRIP_FRAMES;
use rewindeck_win::export::filmstrip::Filmstrip;

use crate::{clips::Wake, library};

/// Quanto a janela espera a leitura soltar o arquivo.
const PATIENCE: Duration = Duration::from_secs(1);

type Frames = Arc<Mutex<Vec<Option<Arc<ColorImage>>>>>;

pub struct StripReader {
    frames: Frames,
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl StripReader {
    pub fn start(video: PathBuf, wake: Wake) -> Self {
        let frames: Frames = Arc::new(Mutex::new(vec![None; STRIP_FRAMES]));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (filled, stop) = (frames.clone(), cancelled.clone());
        let thread = thread::spawn(move || {
            let read = Filmstrip { video, count: STRIP_FRAMES }.run(&mut |index, frame| {
                if stop.load(Ordering::Relaxed) {
                    return false;
                }
                match library::picture(&frame, (frame.width, frame.height)) {
                    Ok(image) => filled.lock().unwrap_or_else(PoisonError::into_inner)[index] = Some(Arc::new(image)),
                    Err(error) => tracing::debug!("quadro {index} da faixa: {error}"),
                }
                wake();
                true
            });
            if let Err(error) = read {
                tracing::warn!("a faixa de corte ficou sem os quadros do vídeo: {error}");
            }
        });
        Self { frames, cancelled, thread }
    }

    pub fn frames(&self) -> Vec<Option<Arc<ColorImage>>> {
        self.frames.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for StripReader {
    /// Com o arquivo ainda aberto, o Windows não deixaria apagar nem trocar o nome do vídeo.
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let since = Instant::now();
        while !self.thread.is_finished() && since.elapsed() < PATIENCE {
            thread::sleep(Duration::from_millis(2));
        }
    }
}
