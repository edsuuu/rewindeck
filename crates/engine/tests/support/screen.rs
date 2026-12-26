//! Dois métodos de captura de mentira, cada um com um roteiro do que acontece em cada instante.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use rewindeck_core::{
    black::{Limits, PROBE_SIZE},
    contract::{CaptureConfig, Error, Method, NvFbcState, Probe, Tick},
    pacing,
};
use rewindeck_engine::{
    capture::{CaptureMethod, Open, Setup},
    sim::NumberedSource,
    sources::{Frame, Image, VideoSource},
};

use crate::support;

pub const SIZE: (u32, u32) = (64, 48);
pub const FPS: u32 = 60;
/// Os quadros do Desktop Duplication são numerados a partir daqui: o arquivo gravado conta de onde veio cada um.
pub const DDA_NUMBERS: u32 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Moment {
    pub hole: bool,
    pub black: bool,
    pub protected: bool,
    /// A captura não entrega nada novo.
    pub silent: bool,
    pub fails: bool,
    /// O driver responde que o NvFBC está desligado.
    pub off: bool,
    /// Recebe a imagem, mas não consegue entregar.
    pub broken: bool,
    /// A tela não muda.
    pub still: bool,
    /// Resolução do monitor, quando não é a do começo. Quem já estava aberto falha quando ela muda.
    pub size: Option<(u32, u32)>,
}

pub type Script = fn(Tick) -> Moment;

#[derive(Debug, Clone, Default)]
pub struct Log {
    pub opened: Vec<Method>,
    pub probes: Vec<(Method, Tick)>,
}

struct SimMethod {
    method: Method,
    script: Script,
    log: Arc<Mutex<Log>>,
    now: Tick,
    size: Option<Option<(u32, u32)>>,
    /// O que está na imagem e quando ela chegou.
    image: Option<(u64, Moment)>,
}

impl CaptureMethod for SimMethod {
    fn poll(&mut self, until: Tick) -> Result<bool, Error> {
        self.now = until;
        let moment = (self.script)(until);
        if moment.off {
            return Err(Error::NvFbcOff);
        }
        if moment.fails {
            return Err(Error::Capture("falha simulada".into()));
        }
        if *self.size.get_or_insert(moment.size) != moment.size {
            return Err(Error::Capture("a resolução simulada mudou".into()));
        }
        let content = if moment.still { 0 } else { pacing::index_at(until, FPS) };
        if moment.silent || self.image == Some((content, moment)) {
            return Ok(false);
        }
        self.image = Some((content, moment));
        Ok(true)
    }

    fn frame(&mut self) -> Result<Option<Frame>, Error> {
        let Some((content, moment)) = self.image else { return Ok(None) };
        if moment.broken {
            return Err(Error::Capture("conversão simulada".into()));
        }
        let number = content + if self.method == Method::Dda { u64::from(DDA_NUMBERS) } else { 0 };
        NumberedSource::new(moment.size.unwrap_or(SIZE), FPS).latest(pacing::tick_of(number, FPS))
    }

    fn probe(&mut self) -> Result<Option<Probe>, Error> {
        let Some((content, moment)) = self.image else { return Ok(None) };
        self.log.lock().unwrap().probes.push((self.method, self.now));
        let bar = content as usize % 16 * 10;
        let pixels = (0..PROBE_SIZE.0 * PROBE_SIZE.1).flat_map(|index| {
            let (x, y) = (index % PROBE_SIZE.0, index / PROBE_SIZE.0);
            let luma = match () {
                () if moment.black || moment.hole && (50..90).contains(&x) && (30..60).contains(&y) => 0,
                () if (bar..bar + 10).contains(&x) => 200,
                () => 90,
            };
            [luma, luma, luma, 255]
        });
        Ok(Some(Probe { bgra: pixels.collect(), protected: moment.protected }))
    }
}

pub fn open(method: Method, script: Script, log: &Arc<Mutex<Log>>) -> Open {
    let log = log.clone();
    Box::new(move || {
        log.lock().unwrap().opened.push(method);
        Ok(Box::new(SimMethod { method, script, log: log.clone(), now: 0, size: None, image: None }))
    })
}

pub fn setup(wgc: Script, dda: Script) -> (Setup, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let setup = Setup {
        monitor: "DISPLAY1".into(),
        size: SIZE,
        config: CaptureConfig::default(),
        limits: Limits::default(),
        wgc: open(Method::Wgc, wgc, &log),
        dda: open(Method::Dda, dda, &log),
        nvfbc: None,
        nvfbc_state: Box::new(|| NvFbcState::Ready),
        protected_windows: Box::new(Vec::new),
    };
    (setup, log)
}

pub fn good(_: Tick) -> Moment {
    Moment::default()
}

pub fn number(frame: &Frame) -> u32 {
    let Image::Nv12(bytes) = &frame.image else { panic!("a fonte simulada entrega NV12") };
    let corner: Vec<u8> = bytes.chunks_exact(frame.width as usize).take(16).flat_map(|line| &line[..32]).copied().collect();
    support::number(&corner)
}
