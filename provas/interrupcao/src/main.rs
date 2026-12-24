//! O que acontece com o arquivo quando a captura falha ou se cala no meio da gravação.
//! Fonte e relógio simulados: não toca na placa nem na tela.

use std::{path::PathBuf, sync::Arc};

use rewindeck_core::contract::{Config, Error, Event, Notice, Request, SECOND, Tick};
use rewindeck_engine::{
    mp4,
    session::{Engine, Parts},
    sim::{NumberedSource, SimClock, TestEncoder},
    sources::{Frame, VideoSource},
};

const SIZE: (u32, u32) = (320, 192);
const FAILS_AT: Tick = 5 * SECOND + SECOND / 2;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Error,
    Silence,
}

struct Faulty {
    inner: NumberedSource,
    fault: Fault,
}

impl VideoSource for Faulty {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        match self.fault {
            Fault::Error if until >= FAILS_AT => Err(Error::Capture("falha simulada".into())),
            Fault::Silence if until >= FAILS_AT => Ok(None),
            _ => self.inner.latest(until),
        }
    }

    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
}

/// O mesmo laço de `crates/cli/src/record.rs`: o primeiro erro sai sem `StopRecording`.
fn record(engine: &mut Engine) -> Result<(), Error> {
    engine.handle(Request::StartRecording)?;
    while engine.snapshot().recording < Some(10 * SECOND) {
        for event in engine.step()? {
            if let Event::Notice(notice @ (Notice::CaptureFailed { .. } | Notice::CaptureRecovered)) = event {
                println!("  aviso em {:.2} s: {notice:?}", engine.snapshot().recording.unwrap_or(0) as f64 / SECOND as f64);
            }
        }
    }
    engine.handle(Request::StopRecording)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("uso: prova-interrupcao <pasta fora do repositório>")?);
    std::fs::create_dir_all(&folder)?;
    for (name, fault) in [("normal", Fault::None), ("erro", Fault::Error), ("silencio", Fault::Silence)] {
        let path = folder.join(format!("{name}.mp4"));
        let output = path.clone();
        let config = Config::default();
        let mut engine = Engine::new(Parts {
            source: Box::new(Faulty { inner: NumberedSource::new(SIZE, config.fps), fault }),
            encoder: Box::new(TestEncoder::new(SIZE, config.fps)),
            clock: Arc::new(SimClock::default()),
            config,
            new_path: Box::new(move || output.clone()),
        });
        let result = record(&mut engine);
        let frames = engine.snapshot().frames;
        drop(engine);
        let summary = mp4::inspect(&path)?;
        let boxes: Vec<_> = summary.boxes.iter().map(|(name, _)| name.as_str()).collect();
        println!("{name}: laço {result:?}; codificados {}, repetidos {}; no arquivo {}", frames.encoded, frames.repeated, summary.frames);
        println!("  caixas: {}", boxes.join(" "));
    }
    Ok(())
}
