use std::{path::PathBuf, sync::Arc};

use clap::{ArgAction, Args, ValueEnum, value_parser};
use rewindeck_core::{
    black::Limits,
    contract::{self, AudioConfig, Config, Error, Event, Notice, Request, RestartReason, SECOND, Tick, Track},
};
use rewindeck_engine::{
    partial::free_names,
    session::{Engine, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, TestEncoder},
    sources::{AudioEncoder, Clock, Encoder, VideoSource},
};

use crate::capture::{CaptureOptions, method_name};

type Capture = (Box<dyn VideoSource>, EncoderKind, Arc<dyn Clock>);

/// O relógio que os carimbos da tela e do som usam.
#[cfg(windows)]
type RealClock = rewindeck_win::clock::SystemClock;
#[cfg(not(windows))]
type RealClock = rewindeck_engine::sim::WallClock;

/// Lado par e múltiplo de 16: cabe em qualquer codificador e não precisa de corte.
const SIM_SIZE: (u32, u32) = (320, 192);
const FIRST_FRAME_LIMIT: Tick = 5 * SECOND;

#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    input: Input,
    #[arg(long, default_value_t = 10, value_parser = value_parser!(u32).range(1..=86_400))]
    seconds: u32,
    /// Arquivo de saída. Não pode existir
    #[arg(long, default_value = "rewindeck.mp4")]
    out: PathBuf,
    /// Usa o relógio de verdade com a fonte simulada
    #[arg(long, action = ArgAction::SetTrue)]
    realtime: bool,
}

/// O que é gravado e como. Vale para a gravação e para o replay.
#[derive(Args)]
pub struct Input {
    /// De onde vem a imagem
    #[arg(long, value_enum, default_value_t = Source::Screen)]
    source: Source,
    /// Método de captura da tela
    #[arg(long, value_enum, default_value_t = Method::Auto)]
    method: Method,
    /// Quem codifica o vídeo. `auto` é a NVIDIA e, sem ela, o Media Foundation. Sem a opção: `test` com a fonte simulada, `auto` com a tela
    #[arg(long, value_enum)]
    encoder: Option<EncoderKind>,
    #[arg(long, value_enum, default_value_t = Codec::H264)]
    codec: Codec,
    /// Taxa de bits, em Mbps
    #[arg(long, default_value_t = 50, value_parser = value_parser!(u32).range(1..=130))]
    bitrate: u32,
    #[arg(long, default_value_t = 60, value_parser = value_parser!(u32).range(1..=240))]
    fps: u32,
    #[command(flatten)]
    capture: CaptureOptions,
    /// Intervalo entre comparações dos dois métodos, em milissegundos. Zero desliga
    #[arg(long, default_value_t = 1000, value_parser = value_parser!(u32).range(..=60_000))]
    probe_ms: u32,
    /// Som gravado junto
    #[arg(long, value_enum)]
    audio: Option<Audio>,
    /// Trilhas de som: 1 mistura, 2 separa sistema e microfone
    #[arg(long, default_value_t = 1, value_parser = value_parser!(u8).range(1..=2))]
    tracks: u8,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Source {
    Sim,
    Screen,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Method {
    Auto,
    Wgc,
    Dda,
    Nvfbc,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum EncoderKind {
    Auto,
    Nvenc,
    Mf,
    Test,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Codec {
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Audio {
    None,
    Sim,
    System,
    #[value(name = "system+mic")]
    SystemAndMicrophone,
}

pub fn run(options: Options) -> Result<(), Error> {
    let out = options.out.clone();
    let mut started = false;
    // Um reinício no meio continua num segundo arquivo.
    let new_path = move || match std::mem::replace(&mut started, true) {
        false => out.clone(),
        true => free_names(&out).next().unwrap_or_default(),
    };
    let (mut engine, clock) = options.input.engine(options.realtime, Config::default(), Box::new(new_path))?;
    engine.handle(Request::StartRecording)?;
    let length = Tick::from(options.seconds) * SECOND;
    let (mut finished, mut current) = (0, 0);
    while finished + current < length {
        for event in engine.step()? {
            let Event::Notice(notice) = event else { continue };
            if matches!(notice, Notice::RecordingStarted | Notice::RecordingSaved { .. }) {
                continue;
            }
            if matches!(notice, Notice::Restarted { .. }) {
                finished += current;
            }
            if let Some(text) = describe(&notice) {
                eprintln!("aviso em {:.2} s: {text}", (finished + current) as f64 / SECOND as f64);
            }
        }
        current = engine.snapshot().recording.unwrap_or(0);
        if engine.snapshot().frames.encoded == 0 && clock.now() > FIRST_FRAME_LIMIT {
            return Err(Error::Capture("nenhum quadro chegou em 5 segundos".into()));
        }
    }
    engine.handle(Request::Quit)?;
    println!("{}: {}", options.out.display(), count(&engine));
    Ok(())
}

pub fn count(engine: &Engine) -> String {
    let frames = engine.snapshot().frames;
    format!("{} quadros, {} repetidos, {} pulados", frames.encoded, frames.repeated, frames.skipped)
}

pub fn describe(notice: &Notice) -> Option<String> {
    let megabytes = |bytes: &u64| bytes.div_ceil(1_000_000);
    Some(match notice {
        Notice::ReplayOn => "replay ligado".into(),
        Notice::ReplayOff => "replay desligado".into(),
        Notice::ReplaySaving => "salvando o replay".into(),
        Notice::ReplaySaved { path, length } => {
            format!("replay de {} s salvo em {}", format!("{:.1}", *length as f64 / SECOND as f64).replace('.', ","), path.display())
        }
        Notice::RecordingStarted => "gravando".into(),
        Notice::RecordingSaved { path } => format!("gravação salva em {}", path.display()),
        Notice::NoSpace { needed, free } => format!("falta espaço: são {} MB, e há {} MB livres", megabytes(needed), megabytes(free)),
        Notice::Restarted { reason } => {
            let reason = match reason {
                RestartReason::ClockJumped => "o computador ficou suspenso",
                RestartReason::EncoderStalled => "o codificador parou de responder",
                RestartReason::DeviceLost => "a placa de vídeo foi reiniciada",
                RestartReason::SizeChanged => "a tela mudou de tamanho",
            };
            format!("{reason}, e tudo recomeçou em arquivos novos")
        }
        Notice::CaptureFailed { reason } => format!("{reason}. A gravação continua, tentando de novo"),
        Notice::CaptureRecovered => "a captura voltou".into(),
        Notice::FramesDropped { count } => format!("o disco não acompanhou e {count} quadros foram pulados"),
        Notice::MethodSwitched { monitor, from, to } => {
            format!("{monitor} passou de {} para {}", method_name(*from), method_name(*to))
        }
        Notice::ProtectedContent { window: title } => format!("a janela \"{title}\" pede para não ser capturada e sai preta"),
        Notice::NvFbcOff => "o NvFBC está desligado no driver da NVIDIA, e a captura ficou com o Windows".into(),
        Notice::EncoderFallback { wanted, used } => format!("{wanted} não está disponível, e entrou {used}"),
        _ => return None,
    })
}

/// Um estalo por segundo, junto com o primeiro quadro daquele segundo.
pub fn clicks(clock: Arc<dyn Clock>) -> SimAudio {
    SimAudio::new(clock, AudioScript::new(Signal::Clicks { every: SECOND }))
}

impl Input {
    /// Monta o motor. `config` traz o que não está nestas opções.
    pub fn engine(
        &self,
        realtime: bool,
        config: Config,
        new_path: Box<dyn FnMut() -> PathBuf + Send>,
    ) -> Result<(Engine, Arc<dyn Clock>), Error> {
        self.refuse_what_does_not_match(realtime)?;
        let limits = self.capture.limits(Tick::from(self.probe_ms) * SECOND / 1000)?;
        let real = Arc::new(RealClock::start());
        let (source, default_encoder, clock) = match self.source {
            Source::Sim => self.sim(realtime, real.clone()),
            Source::Screen => self.screen(limits, real.clone())?,
        };
        let video = Video {
            kind: self.encoder.unwrap_or(default_encoder),
            codec: self.codec,
            size: source.size(),
            fps: self.fps,
            bitrate_mbps: self.bitrate,
        };
        let new_encoder = move || video.encoder();
        let audio = AudioConfig { separate_tracks: self.tracks == 2, ..config.audio };
        let config = Config { fps: self.fps, bitrate_mbps: self.bitrate, codec: self.codec.into(), audio, ..config };
        let parts = Parts { source, encoder: new_encoder()?, clock: clock.clone(), config, new_path };
        let mut engine = Engine::new(parts).with_new_encoder(Box::new(new_encoder));
        if let Some(sound) = self.sound(&clock, real)? {
            engine = engine.with_sound(sound);
        }
        Ok((engine, clock))
    }

    fn refuse_what_does_not_match(&self, realtime: bool) -> Result<(), Error> {
        let real_sound = matches!(self.audio, Some(Audio::System | Audio::SystemAndMicrophone));
        if self.tracks == 2 && self.audio != Some(Audio::SystemAndMicrophone) {
            return Err(Error::Capture("--tracks 2 só vale com --audio system+mic".into()));
        }
        if real_sound && self.source == Source::Sim && !realtime {
            return Err(Error::Capture("o som do computador é em tempo real: com --source sim, use --realtime".into()));
        }
        Ok(())
    }

    fn sim(&self, realtime: bool, real: Arc<RealClock>) -> Capture {
        let clock: Arc<dyn Clock> = if realtime { real } else { Arc::new(SimClock::default()) };
        (Box::new(NumberedSource::new(SIM_SIZE, self.fps)), EncoderKind::Test, clock)
    }

    #[cfg(windows)]
    fn screen(&self, limits: Limits, clock: Arc<RealClock>) -> Result<Capture, Error> {
        use rewindeck_core::{
            contract::{CaptureConfig, Method::*, MethodChoice},
            size::Resolution,
        };

        let choice = match self.method {
            Method::Auto => MethodChoice::Auto,
            Method::Wgc => MethodChoice::Fixed(Wgc),
            Method::Dda => MethodChoice::Fixed(Dda),
            Method::Nvfbc => MethodChoice::Fixed(NvFbc),
        };
        let config = CaptureConfig { choice, ..Default::default() };
        let source = rewindeck_win::assemble::screen(clock.clone(), self.capture.monitor.as_deref(), config, Resolution::Native, limits)?;
        Ok((source, EncoderKind::Auto, clock))
    }

    #[cfg(not(windows))]
    fn screen(&self, _limits: Limits, _clock: Arc<RealClock>) -> Result<Capture, Error> {
        Err(Error::Capture("a tela só pode ser gravada no Windows. Aqui, use --source sim".into()))
    }

    fn sound(&self, clock: &Arc<dyn Clock>, real: Arc<RealClock>) -> Result<Option<Sound>, Error> {
        match self.audio {
            None | Some(Audio::None) => Ok(None),
            Some(Audio::Sim) => {
                Ok(Some(Sound { system: Box::new(clicks(clock.clone())), microphone: None, new_encoder: Box::new(sound_encoder) }))
            }
            Some(audio) => computer_sound(real, audio == Audio::SystemAndMicrophone).map(Some),
        }
    }
}

#[cfg(windows)]
fn computer_sound(clock: Arc<RealClock>, microphone: bool) -> Result<Sound, Error> {
    use rewindeck_win::audio::DefaultDevice;

    let microphone = microphone.then(|| Box::new(DefaultDevice::microphone(clock.clone())) as _);
    Ok(Sound { system: Box::new(DefaultDevice::system(clock)), microphone, new_encoder: Box::new(sound_encoder) })
}

#[cfg(not(windows))]
fn computer_sound(_clock: Arc<RealClock>, _microphone: bool) -> Result<Sound, Error> {
    Err(Error::Capture("o som do computador só pode ser gravado no Windows. Aqui, use --audio sim".into()))
}

/// Os scripts do Mac conferem o estalo amostra por amostra, e para isso o PCM serve.
#[cfg(not(windows))]
fn sound_encoder(track: Track) -> Result<Box<dyn AudioEncoder>, Error> {
    Ok(Box::new(rewindeck_engine::sources::PcmEncoder::new(track)))
}

#[cfg(windows)]
fn sound_encoder(track: Track) -> Result<Box<dyn AudioEncoder>, Error> {
    let (encoder, fell) = rewindeck_win::assemble::sound_encoder(track);
    warn(fell);
    Ok(encoder)
}

#[cfg(windows)]
fn warn(notice: Option<Notice>) {
    if let Some(text) = notice.as_ref().and_then(describe) {
        eprintln!("aviso: {text}");
    }
}

#[derive(Clone, Copy)]
struct Video {
    kind: EncoderKind,
    codec: Codec,
    size: (u32, u32),
    fps: u32,
    #[cfg_attr(not(windows), expect(dead_code, reason = "o codificador de teste não tem taxa"))]
    bitrate_mbps: u32,
}

impl Video {
    fn encoder(&self) -> Result<Box<dyn Encoder>, Error> {
        match self.kind {
            EncoderKind::Test if self.codec == Codec::H264 => Ok(Box::new(TestEncoder::new(self.size, self.fps))),
            EncoderKind::Test => Err(Error::Encoder("o codificador de teste só grava H.264".into())),
            _ => self.system_encoder(),
        }
    }

    #[cfg(windows)]
    fn system_encoder(&self) -> Result<Box<dyn Encoder>, Error> {
        use rewindeck_win::{assemble, assemble::EncoderChoice, encode::Settings};

        let choice = match self.kind {
            EncoderKind::Nvenc => EncoderChoice::Nvenc,
            EncoderKind::Mf => EncoderChoice::MediaFoundation,
            _ => EncoderChoice::Auto,
        };
        let settings = Settings { codec: self.codec.into(), size: self.size, fps: self.fps, bitrate_mbps: self.bitrate_mbps };
        let (encoder, fell) = assemble::encoder(choice, settings)?;
        warn(fell);
        Ok(encoder)
    }

    #[cfg(not(windows))]
    fn system_encoder(&self) -> Result<Box<dyn Encoder>, Error> {
        Err(Error::Encoder("NVENC e Media Foundation só existem no Windows. Aqui, use --encoder test".into()))
    }
}

impl From<Codec> for contract::Codec {
    fn from(codec: Codec) -> Self {
        match codec {
            Codec::H264 => Self::H264,
            Codec::Hevc => Self::Hevc,
            Codec::Av1 => Self::Av1,
        }
    }
}
