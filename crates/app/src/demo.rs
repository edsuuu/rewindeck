//! O motor de verdade com a tela, o som e o codificador simulados, para o Mac, o CI e os testes.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use rewindeck_core::{
    black::{Limits, PROBE_SIZE},
    contract::{Config, Error, NvFbcState, Probe, SECOND, Tick, Track},
};
use rewindeck_engine::{
    capture::{CaptureMethod, Open, Setup, Switcher},
    session::{Engine, Parts, Sound},
    sim::{AudioScript, Signal, SimAudio, TestEncoder, WallClock},
    sources::{Clock, Frame, Image, PcmEncoder},
};
use rewindeck_ui::scene;

use crate::bridge::{NewEngine, NewPath};

/// Múltiplo de 16, que o codificador de teste pede.
pub const SIZE: (u32, u32) = (640, 352);
pub const MONITOR: &str = "DEMO1";

/// A cena da demonstração vista por um método. O WGC ganha um buraco preto quando o roteiro pede.
struct SceneMethod {
    size: (u32, u32),
    fps: u32,
    hole: Option<Arc<AtomicBool>>,
    /// O quadro da cena e se ele já tinha buraco.
    shown: Option<(Tick, bool)>,
}

impl SceneMethod {
    fn draw(&self, (width, height): (u32, u32)) -> Option<Vec<u8>> {
        let (index, hole) = self.shown?;
        let seconds = index as f64 / f64::from(self.fps);
        let mut bgra = scene::bgra(&scene::draw([width as usize, height as usize], seconds));
        if hole {
            let covered = |at: u32, side: u32| (side / 4..side * 3 / 4).contains(&at);
            for (index, pixel) in (0..).zip(bgra.as_chunks_mut::<4>().0) {
                if covered(index % width, width) && covered(index / width, height) {
                    *pixel = [0, 0, 0, 255];
                }
            }
        }
        Some(bgra)
    }
}

impl CaptureMethod for SceneMethod {
    fn poll(&mut self, until: Tick) -> Result<bool, Error> {
        let hole = self.hole.as_ref().is_some_and(|hole| hole.load(Ordering::SeqCst));
        let now = Some((until * Tick::from(self.fps) / SECOND, hole));
        Ok(std::mem::replace(&mut self.shown, now) != now)
    }

    fn frame(&mut self) -> Result<Option<Frame>, Error> {
        let image = self.draw(self.size).map(|bgra| Image::Bgra(bgra.into()));
        Ok(image.map(|image| Frame { width: self.size.0, height: self.size.1, at: 0, image }))
    }

    fn probe(&mut self) -> Result<Option<Probe>, Error> {
        Ok(self.draw((PROBE_SIZE.0 as u32, PROBE_SIZE.1 as u32)).map(|bgra| Probe { bgra, protected: false }))
    }
}

pub fn new_engine(size: (u32, u32), hole: Arc<AtomicBool>) -> NewEngine {
    Box::new(move |config, new_path, _| Ok(engine(size, &hole, config, new_path)))
}

fn engine(size: (u32, u32), hole: &Arc<AtomicBool>, config: &Config, new_path: NewPath) -> Engine {
    let fps = config.fps;
    let open = |hole: Option<Arc<AtomicBool>>| -> Open {
        Box::new(move || Ok(Box::new(SceneMethod { size, fps, hole: hole.clone(), shown: None })))
    };
    let clock: Arc<dyn Clock> = Arc::new(WallClock::start());
    let source = Switcher::new(Setup {
        monitor: MONITOR.into(),
        size,
        config: config.capture.clone(),
        limits: Limits::default(),
        wgc: open(Some(hole.clone())),
        dda: open(None),
        nvfbc: None,
        nvfbc_state: Box::new(|| NvFbcState::Unavailable),
        protected_windows: Box::new(Vec::new),
    });
    let sound = |signal| SimAudio::new(clock.clone(), AudioScript::new(signal));
    let sound = Sound {
        system: Box::new(sound(Signal::Clicks { every: SECOND })),
        microphone: Some(Box::new(sound(Signal::Sine { hertz: 440.0 }))),
        new_encoder: Box::new(|track: Track| Ok(Box::new(PcmEncoder::new(track)))),
    };
    let parts = Parts { source: Box::new(source), encoder: Box::new(TestEncoder::new(size, fps)), clock, config: config.clone(), new_path };
    Engine::new(parts).with_new_encoder(Box::new(move || Ok(Box::new(TestEncoder::new(size, fps))))).with_sound(sound)
}
