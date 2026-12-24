//! A distância entre som e imagem, medida nos carimbos do motor, antes de qualquer codificador.

use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use clap::{Args, value_parser};
use rewindeck_core::{
    audio,
    contract::{Config, Error, Packet, Request, SECOND, Tick, Track},
    pacing,
};
use rewindeck_engine::{
    disk::Storage,
    session::{Engine, Parts, Sound},
    sim::TestEncoder,
    sources::{AudioCodec, AudioEncoder, AudioSource, Clock, CodecConfig, Encoder, Frame, Image, VideoSource},
};

const FPS: u32 = 60;
/// O critério 3 aceita 40 ms.
const LIMIT: Tick = SECOND / 25;
/// Som mais fraco que isto não é o bipe.
const LOUD: f32 = 0.05;
/// Silêncio que separa dois bipes, em amostras.
const PAUSE: u64 = audio::RATE as u64 / 10;
/// Quanto a medida pode demorar além do tempo pedido.
const GRACE: Tick = 10 * SECOND;
const DOT: (u32, u32) = (16, 16);

#[derive(Args)]
pub struct Options {
    /// Quanto tempo medir, em segundos
    #[arg(long, default_value_t = 10, value_parser = value_parser!(u32).range(3..=3_600))]
    seconds: u32,
}

#[cfg(windows)]
pub fn run(options: Options) -> Result<(), Error> {
    use rewindeck_core::black::Limits;
    use rewindeck_win::{assemble, audio::DefaultDevice, blink::Blinker, clock::SystemClock};

    let clock = Arc::new(SystemClock::start());
    let source = assemble::screen(clock.clone(), None, Default::default(), Default::default(), Limits::default())?;
    let sound = Box::new(DefaultDevice::system(clock.clone()));
    println!("Não cubra a janela que pisca e não toque outro som.");
    let _blinker = Blinker::start(clock.clone());
    report(&measure(source, sound, clock, options.seconds)?)
}

#[cfg(not(windows))]
pub fn run(options: Options) -> Result<(), Error> {
    Err(Error::Capture(format!("a medida de {} s precisa da tela e do som do Windows", options.seconds)))
}

/// Quando cada clarão e cada bipe começaram, contados do primeiro quadro.
#[derive(Default)]
struct Marks {
    start: Option<Tick>,
    end: Tick,
    flashes: Vec<Tick>,
    beeps: Vec<Tick>,
}

type Shared = Arc<Mutex<Marks>>;

fn lock(marks: &Shared) -> MutexGuard<'_, Marks> {
    marks.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Passa pelo motor inteiro, com o mesmo relógio, ritmo e mistura de uma gravação. Nada vai para o disco.
#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "a tela e o som de verdade só existem no Windows"))]
fn measure(source: Box<dyn VideoSource>, system: Box<dyn AudioSource>, clock: Arc<dyn Clock>, seconds: u32) -> Result<Marks, Error> {
    let marks = Shared::default();
    let encoder = Box::new(FlashFinder { marks: marks.clone(), dot: TestEncoder::new(DOT, FPS), lit: true });
    let heard = marks.clone();
    let new_encoder = Box::new(move |track| Ok(Box::new(BeepFinder { marks: heard.clone(), track, position: 0, quiet: 0 }) as _));
    let config = Config { fps: FPS, ..Default::default() };
    let mut engine = Engine::new(Parts { source, encoder, clock: clock.clone(), config, new_path: Box::new(PathBuf::new) })
        .with_sound(Sound { system, microphone: None, new_encoder })
        .with_storage(Storage { open: Box::new(|_| Ok(Box::new(io::empty()))), ..Default::default() });
    engine.handle(Request::StartRecording)?;
    let length = Tick::from(seconds) * SECOND;
    while engine.snapshot().recording < Some(length) {
        engine.step()?;
        if clock.now() > length + GRACE {
            return Err(Error::Capture("a captura não chegou, ou recomeçou no meio da medida".into()));
        }
    }
    engine.handle(Request::Quit)?;
    let marks = std::mem::take(&mut *lock(&marks));
    Ok(marks)
}

/// Hora de cada clarão e quanto depois dele o bipe começou.
#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "a tela e o som de verdade só existem no Windows"))]
fn distances(marks: &Marks) -> Result<Vec<(Tick, Tick)>, Error> {
    let half = SECOND / 2;
    // Perto das pontas, o bipe pode ter ficado de fora.
    let flashes: Vec<_> = marks.flashes.iter().copied().filter(|flash| (half..marks.end - half).contains(flash)).collect();
    if flashes.is_empty() {
        return Err(Error::Capture("nenhum clarão apareceu. Há outra janela na frente?".into()));
    }
    let nearest = |flash: Tick| marks.beeps.iter().map(|beep| beep - flash).min_by_key(|distance| distance.abs());
    let pairs: Vec<_> =
        flashes.iter().filter_map(|&flash| Some((flash, nearest(flash).filter(|distance| distance.abs() < half)?))).collect();
    if pairs.len() < flashes.len() {
        let missing = flashes.len() - pairs.len();
        return Err(Error::Capture(format!("{missing} de {} clarões ficaram sem bipe. O som está ligado?", flashes.len())));
    }
    Ok(pairs)
}

#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "a tela e o som de verdade só existem no Windows"))]
fn report(marks: &Marks) -> Result<(), Error> {
    let pairs = distances(marks)?;
    let milliseconds = |ticks: Tick| format!("{:.1} ms", ticks as f64 * 1_000.0 / SECOND as f64).replace('.', ",");
    let worst = pairs.iter().copied().max_by_key(|(_, distance)| distance.abs()).unwrap_or_default();
    println!("{} clarões. Positivo é som depois da imagem.", pairs.len());
    for (name, (at, distance)) in [("começo", pairs[0]), ("meio", pairs[pairs.len() / 2]), ("fim", pairs[pairs.len() - 1]), ("pior", worst)]
    {
        println!("{name}, aos {} s: {}", at / SECOND, milliseconds(distance));
    }
    if worst.1.abs() > LIMIT {
        return Err(Error::Capture(format!(
            "som e imagem se afastaram {}, e o limite é {}",
            milliseconds(worst.1.abs()),
            milliseconds(LIMIT)
        )));
    }
    Ok(())
}

/// No lugar do codificador de vídeo: olha o meio da imagem e entrega um pontinho preto, para o motor seguir a vida.
struct FlashFinder {
    marks: Shared,
    dot: TestEncoder,
    lit: bool,
}

impl Encoder for FlashFinder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        let (width, height) = (frame.width as usize, frame.height as usize);
        let lit = frame.nv12()?[height / 2 * width + width / 2] > 128;
        let now = pacing::tick_of(index, FPS);
        let mut marks = lock(&self.marks);
        let start = *marks.start.get_or_insert(now);
        marks.end = now - start;
        if lit && !std::mem::replace(&mut self.lit, lit) {
            marks.flashes.push(now - start);
        }
        self.lit = lit;
        let mut black = vec![16; (DOT.0 * DOT.1) as usize];
        black.resize(black.len() * 3 / 2, 128);
        self.dot.encode(&Frame { width: DOT.0, height: DOT.1, at: frame.at, image: Image::Nv12(black.into()) }, index, force_key)
    }

    fn codec(&self) -> CodecConfig {
        self.dot.codec()
    }
}

/// No lugar do codificador de som: anota onde cada bipe começa.
struct BeepFinder {
    marks: Shared,
    track: Track,
    position: u64,
    /// Amostras em silêncio até agora.
    quiet: u64,
}

impl AudioEncoder for BeepFinder {
    fn encode(&mut self, pcm: &[f32]) -> Result<Vec<Packet>, Error> {
        let pts = audio::tick_of(self.position);
        for [left, _] in pcm.as_chunks::<2>().0 {
            if left.abs() < LOUD {
                self.quiet += 1;
            } else if std::mem::take(&mut self.quiet) >= PAUSE {
                lock(&self.marks).beeps.push(audio::tick_of(self.position));
            }
            self.position += 1;
        }
        Ok(vec![Packet { track: self.track, pts, duration: audio::tick_of(self.position) - pts, key: true, data: vec![0] }])
    }

    fn delay(&self) -> u32 {
        0
    }

    fn codec(&self) -> AudioCodec {
        AudioCodec::Aac(vec![0x11, 0x90])
    }
}

#[cfg(test)]
mod tests {
    use rewindeck_engine::sim::SimClock;

    use super::*;
    use crate::record::clicks;

    /// Tela preta que clareia por 100 ms, `late` depois de cada segundo cheio.
    struct Blinking {
        late: Tick,
    }

    impl VideoSource for Blinking {
        fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
            let lit = (until - self.late).rem_euclid(SECOND) < SECOND / 10;
            Ok(Some(Frame {
                width: 64,
                height: 48,
                at: until,
                image: Image::Nv12(vec![if lit { 235 } else { 16 }; 64 * 48 * 3 / 2].into()),
            }))
        }

        fn size(&self) -> (u32, u32) {
            (64, 48)
        }
    }

    fn measured(late: Tick) -> Marks {
        let clock = Arc::new(SimClock::default());
        measure(Box::new(Blinking { late }), Box::new(clicks(clock.clone())), clock, 5).unwrap()
    }

    #[test]
    fn sound_and_image_together_measure_zero() {
        let marks = measured(0);
        assert_eq!(distances(&marks).unwrap(), [1, 2, 3, 4].map(|second| (second * SECOND, 0)));
        report(&marks).unwrap();
    }

    #[test]
    fn a_late_image_is_measured_and_past_the_limit_is_an_error() {
        // Três e seis quadros de atraso.
        for (late, accepted) in [(2 * SECOND / 60, true), (6 * SECOND / 60, false)] {
            let marks = measured(late);
            assert!(distances(&marks).unwrap().iter().all(|(_, distance)| (distance + late).abs() < SECOND / 1_000), "{late}");
            assert_eq!(report(&marks).is_ok(), accepted);
        }
    }

    #[test]
    fn a_screen_that_never_arrives_ends_with_an_error() {
        struct Nothing;
        impl VideoSource for Nothing {
            fn latest(&mut self, _until: Tick) -> Result<Option<Frame>, Error> {
                Ok(None)
            }
            fn size(&self) -> (u32, u32) {
                (64, 48)
            }
        }
        let clock = Arc::new(SimClock::default());
        assert!(measure(Box::new(Nothing), Box::new(clicks(clock.clone())), clock, 5).is_err());
    }

    #[test]
    fn a_missing_beep_or_flash_is_an_error() {
        let mut marks = measured(0);
        marks.beeps.remove(1);
        assert!(distances(&marks).unwrap_err().to_string().contains("1 de 4"));
        marks.flashes.clear();
        assert!(distances(&marks).is_err());
    }
}
