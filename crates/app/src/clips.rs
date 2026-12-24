//! O que o editor manda salvar: um clipe por vez, numa thread, sem parar a janela.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use eframe::egui::{Color32, ColorImage};
use rewindeck_core::contract::Error;
use rewindeck_ui::{Clip, Export, Exporter, Shape};

use crate::{
    library::{self, THUMBNAIL},
    places::Places,
};

/// Escreve o clipe perto deste caminho e devolve o que valeu. A função que ele recebe leva o andamento e responde se é para seguir.
pub type Cut = fn(&Clip, &Path, &mut dyn FnMut(f32) -> bool) -> Result<PathBuf, Error>;

/// Chama a janela para ela se redesenhar.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct ClipMaker {
    cut: Cut,
    places: Places,
    state: Arc<Mutex<Export>>,
    cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    wake: Wake,
}

impl ClipMaker {
    pub fn new(cut: Cut, places: Places, wake: Wake) -> Self {
        Self { cut, places, state: Arc::default(), cancelled: Arc::default(), thread: None, wake }
    }
}

impl Exporter for ClipMaker {
    fn start(&mut self, clip: Clip) {
        if self.thread.as_ref().is_some_and(|thread| !thread.is_finished()) {
            return;
        }
        self.cancelled = Arc::default();
        put(&self.state, Export::Working(0.0));
        let (cut, places, state, cancelled, wake) =
            (self.cut, self.places.clone(), self.state.clone(), self.cancelled.clone(), self.wake.clone());
        self.thread = Some(thread::spawn(move || {
            let mut shown = 0;
            let mut progress = |part: f32| {
                let percent = (part * 100.0) as u32;
                if percent != shown {
                    shown = percent;
                    put(&state, Export::Working(part));
                    wake();
                }
                !cancelled.load(Ordering::Relaxed)
            };
            let made = cut(&clip, &beside(&clip.source), &mut progress);
            let end = match made {
                Ok(path) => {
                    if let Some(cover) = &clip.cover {
                        let saved = library::save_png(&places.thumbnail(&path), &thumbnail(cover, &clip));
                        saved.unwrap_or_else(|error| tracing::warn!("miniatura do clipe: {error}"));
                    }
                    Export::Done(path)
                }
                Err(_) if cancelled.load(Ordering::Relaxed) => Export::Idle,
                Err(error) => {
                    tracing::error!("salvar o clipe: {error}");
                    Export::Failed(error.to_string())
                }
            };
            put(&state, end);
            wake();
        }));
    }

    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    fn state(&self) -> Export {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for ClipMaker {
    /// Clipe pela metade não serve: quem o escreve apaga o pedaço antes de sair.
    fn drop(&mut self) {
        self.cancel();
        if self.thread.take().is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("a thread do clipe caiu");
        }
    }
}

fn put(state: &Mutex<Export>, value: Export) {
    *state.lock().unwrap_or_else(PoisonError::into_inner) = value;
}

/// `Nome (clipe).mp4`, na mesma pasta. O número, se já existir, é de quem escreve.
fn beside(source: &Path) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    source.with_file_name(format!("{stem} (clipe).mp4"))
}

/// O quadro que estava na tela. No vertical, só a parte que ficou, com preto dos lados.
fn thumbnail(cover: &ColorImage, clip: &Clip) -> ColorImage {
    let [width, height] = cover.resolution();
    let tall = (height * 9 / 16).max(1);
    if clip.shape == Shape::Original || tall >= width {
        return library::shrink(cover, THUMBNAIL);
    }
    let left = ((width - tall) as f32 * clip.focus.clamp(0.0, 1.0)) as usize;
    let mut pixels: Vec<Color32> = Vec::with_capacity(tall * height);
    for line in cover.pixels().chunks_exact(width) {
        pixels.extend_from_slice(&line[left..left + tall]);
    }
    library::shrink(&ColorImage::new([tall, height], pixels), THUMBNAIL)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use super::*;

    fn clip(folder: &Path) -> Clip {
        let source = folder.join("jogo.mp4");
        fs::write(&source, "vídeo").unwrap();
        let cover = ColorImage::filled([640, 360], Color32::RED);
        Clip { source, from: 0, to: 10, sound: true, shape: Shape::Vertical, focus: 0.5, cover: Some(Arc::new(cover)) }
    }

    fn settle(maker: &ClipMaker) -> Export {
        let since = Instant::now();
        while matches!(maker.state(), Export::Working(_)) {
            assert!(since.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(5));
        }
        maker.state()
    }

    #[test]
    fn a_clip_is_named_after_its_video_and_gets_a_thumbnail() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let cut: Cut = |_, wanted, progress| {
            assert!(progress(0.5));
            fs::write(wanted, "clipe")?;
            Ok(wanted.to_owned())
        };
        let mut maker = ClipMaker::new(cut, places.clone(), Arc::new(|| {}));
        maker.start(clip(folder.path()));
        let wanted = folder.path().join("jogo (clipe).mp4");
        assert_eq!(settle(&maker), Export::Done(wanted.clone()));
        let saved = library::load_thumbnail(&places.thumbnail(&wanted)).unwrap();
        let line = &saved.pixels()[90 * 320..91 * 320];
        assert!(line[0] == Color32::BLACK && line[160] == Color32::RED && line[319] == Color32::BLACK, "vertical no meio");
    }

    #[test]
    fn cancelling_or_failing_leaves_the_state_ready_for_another() {
        let folder = tempfile::tempdir().unwrap();
        let endless: Cut = |_, _, progress| {
            while progress(0.1) {
                thread::sleep(Duration::from_millis(1));
            }
            Err(Error::InvalidFile("parado".into()))
        };
        let mut maker = ClipMaker::new(endless, Places::inside(folder.path()), Arc::new(|| {}));
        maker.start(clip(folder.path()));
        maker.cancel();
        assert_eq!(settle(&maker), Export::Idle);
        maker.start(clip(folder.path()));
        drop(maker);

        let broken: Cut = |_, _, _| Err(Error::InvalidFile("sem espaço".into()));
        let mut maker = ClipMaker::new(broken, Places::inside(folder.path()), Arc::new(|| {}));
        maker.start(clip(folder.path()));
        assert!(matches!(settle(&maker), Export::Failed(reason) if reason.contains("sem espaço")));
    }
}
