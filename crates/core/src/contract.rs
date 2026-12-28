//! Vocabulário comum entre o motor, as bordas do Windows e a interface.

use std::{collections::BTreeMap, io, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    black::Verdict,
    hotkeys::{self, Combo, Hotkeys},
    size::{Quality, Resolution},
    text::Language,
};

/// Intervalos de 100 ns desde o início da sessão.
pub type Tick = i64;

pub const SECOND: Tick = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Track {
    Video,
    System,
    Microphone,
}

/// O que sai de um codificador. Vídeo vem em fluxo elementar, com códigos de início.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub track: Track,
    pub pts: Tick,
    pub duration: Tick,
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Codec {
    #[default]
    H264,
    Hevc,
    Av1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    /// Windows Graphics Capture.
    Wgc,
    /// Desktop Duplication.
    Dda,
    /// NVIDIA Framebuffer Capture, com sessão privada para GeForce.
    NvFbc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MethodChoice {
    #[default]
    Auto,
    Fixed(Method),
}

/// Um monitor escolhido. O Windows troca o `DISPLAY1` de aparelho quando um sai e volta, e o caminho do aparelho fica.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MonitorChoice {
    pub id: String,
    /// Para a tela dizer qual é, mesmo desligado.
    pub name: String,
}

/// O que a pessoa escolheu. É o conteúdo do `config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub capture: CaptureConfig,
    /// Onde o Rewindeck aparece e o que ele grava. `None`: o principal do Windows. Ele também vale enquanto o escolhido está desligado.
    pub monitor: Option<MonitorChoice>,
    /// O Replay foi deixado ligado. Ao abrir, o programa o liga de novo.
    pub replay_on: bool,
    pub replay_seconds: u32,
    pub quality: Quality,
    pub resolution: Resolution,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub codec: Codec,
    pub audio: AudioConfig,
    pub folders: Folders,
    #[serde(deserialize_with = "hotkeys::known")]
    pub hotkeys: Hotkeys,
    pub indicators: Indicators,
    pub look: Look,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            capture: CaptureConfig::default(),
            monitor: None,
            replay_on: false,
            replay_seconds: 300,
            quality: Quality::default(),
            resolution: Resolution::default(),
            fps: 60,
            bitrate_mbps: 50,
            codec: Codec::default(),
            audio: AudioConfig::default(),
            folders: Folders::default(),
            hotkeys: hotkeys::defaults(),
            indicators: Indicators::default(),
            look: Look::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub choice: MethodChoice,
    /// Último método bom de cada monitor, pelo nome que o Windows dá à saída (`DISPLAY1`).
    pub last_good: BTreeMap<String, Method>,
}

/// Quanto do ruído de fundo sai da voz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Reduction {
    #[default]
    Off,
    Light,
    Balanced,
    Strong,
}

/// O filtro do microfone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceFilter {
    pub reduction: Reduction,
    /// Tira os graves que não são voz: ventilador, zumbido da tomada, batida na mesa.
    pub low_cut: bool,
    /// Silencia o microfone enquanto o som fica abaixo de `gate_db`.
    pub gate: bool,
    pub gate_db: f32,
}

impl Default for VoiceFilter {
    fn default() -> Self {
        Self { reduction: Reduction::Off, low_cut: false, gate: false, gate_db: -45.0 }
    }
}

impl VoiceFilter {
    pub fn is_on(&self) -> bool {
        self.reduction != Reduction::Off || self.low_cut || self.gate
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Sistema e microfone em trilhas separadas, em vez de misturados.
    pub separate_tracks: bool,
    pub system_volume: f32,
    pub microphone: bool,
    pub microphone_volume: f32,
    pub microphone_boost_db: f32,
    pub voice: VoiceFilter,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            separate_tracks: false,
            system_volume: 1.0,
            microphone: false,
            microphone_volume: 1.0,
            microphone_boost_db: 0.0,
            voice: VoiceFilter::default(),
        }
    }
}

/// Sem pasta escolhida vale a do Windows: temporários e Vídeos.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub temporary: Option<PathBuf>,
    pub videos: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// `None` esconde. O estado nasce ligado: ninguém grava sem saber.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Indicators {
    pub status: Option<Corner>,
    pub fps: Option<Corner>,
}

impl Default for Indicators {
    fn default() -> Self {
        Self { status: Some(Corner::TopRight), fps: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Renderer {
    Glow,
    /// Padrão: com o OpenGL a janela transparente não apareceu na tela do PC de teste.
    #[default]
    Wgpu,
}

/// Como a sobreposição mostra o que está por baixo dela.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Backdrop {
    #[default]
    Transparent,
    /// Último quadro capturado, escurecido. Não depende de janela transparente.
    Frame,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub language: Language,
    pub reduce_motion: bool,
    pub renderer: Renderer,
    pub backdrop: Backdrop,
}

/// O que a interface e a linha de comando pedem ao motor.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    ReplayOn,
    ReplayOff,
    SaveReplay,
    StartRecording,
    StopRecording,
    Mic(bool),
    Apply(Box<Config>),
    SwitchMethod(MethodChoice),
    Trim { source: PathBuf, from: Tick, to: Tick },
    Quit,
}

/// O que o motor conta de volta.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Snapshot(Box<Snapshot>),
    Notice(Notice),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// O programa abriu e espera na bandeja.
    Started {
        combo: Combo,
    },
    ReplayOn,
    ReplayOff,
    /// O pedido chegou, e o arquivo ainda vai ser copiado.
    ReplaySaving,
    ReplaySaved {
        path: PathBuf,
        length: Tick,
    },
    RecordingStarted,
    RecordingSaved {
        path: PathBuf,
    },
    NoSpace {
        needed: u64,
        free: u64,
    },
    HotkeyTaken {
        combo: Combo,
    },
    /// A gravação continua com a última imagem, e a captura é tentada de novo a cada quadro.
    CaptureFailed {
        reason: String,
    },
    CaptureRecovered,
    /// Uma janela à vista pede para não ser capturada. Com o título dela.
    ProtectedContent {
        window: String,
    },
    /// O driver da NVIDIA está com o NvFBC desligado, e a captura ficou com o Windows.
    NvFbcOff,
    MethodSwitched {
        monitor: String,
        from: Method,
        to: Method,
    },
    Restarted {
        reason: RestartReason,
    },
    EncoderFallback {
        wanted: String,
        used: String,
    },
    FramesDropped {
        count: u64,
    },
    /// Só pelo atalho: na tela, o próprio botão já mostra.
    Microphone {
        on: bool,
    },
    /// O pedido, a gravação ou os ajustes não deram certo. Com o motivo escrito para a pessoa.
    Failed {
        reason: String,
    },
    /// O `config.json` não abriu. Os padrões valem, e o arquivo ficou guardado ao lado.
    SettingsReset,
    /// A pasta escolhida sumiu ou não aceita escrita. Os vídeos vão para a do Windows.
    VideosFolderUnavailable,
    /// Um atalho foi recusado com o NVIDIA App aberto, e os dois usam as mesmas teclas.
    NvidiaAppOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartReason {
    SizeChanged,
    ClockJumped,
    EncoderStalled,
    DeviceLost,
}

/// Imagem reduzida de um método, no tamanho de `black::PROBE_SIZE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub bgra: Vec<u8>,
    pub protected: bool,
}

/// O que impede ou não o NvFBC nesta tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NvFbcState {
    /// O monitor não está numa placa NVIDIA, ou ninguém perguntou ainda.
    #[default]
    Unavailable,
    Ready,
    /// Uma janela à vista pede para não ser capturada, e o driver recusa a tela inteira.
    Blocked,
    /// Desligado no driver. Trocar de driver costuma fazer isso.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CaptureStatus {
    pub method: Option<Method>,
    pub nvfbc: NvFbcState,
    pub choice: MethodChoice,
    pub verdict: Verdict,
    /// Imagens da última sonda: a do WGC e a do Desktop Duplication, nesta ordem.
    pub probes: Option<Arc<[Probe; 2]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameCount {
    pub encoded: u64,
    /// Tela parada ou captura em falha: o quadro anterior foi codificado de novo.
    pub repeated: u64,
    /// Tiques pulados. O quadro anterior fica mais tempo na tela.
    pub skipped: u64,
}

/// Retrato do motor num instante. É tudo que a interface precisa para se desenhar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    /// Quanto já dá para salvar, a contar do último que foi salvo. `None`: replay desligado.
    pub replay: Option<Tick>,
    /// Há quanto tempo grava. `None`: gravação parada.
    pub recording: Option<Tick>,
    pub size: (u32, u32),
    pub frames: FrameCount,
    pub capture: CaptureStatus,
    pub config: Config,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("captura: {0}")]
    Capture(String),
    #[error("captura: o NvFBC está desligado no driver da NVIDIA")]
    NvFbcOff,
    #[error("codificador: {0}")]
    Encoder(String),
    #[error("tocador: {0}")]
    Player(String),
    #[error("arquivo inválido: {0}")]
    InvalidFile(String),
    #[error("em uso: outro processo ainda grava este arquivo")]
    InUse,
    #[error("falta o Media Foundation neste Windows ({0}). No Windows N, instale o Media Feature Pack")]
    MissingMediaFoundation(&'static str),
    #[error("Windows {0} não é suportado: o mínimo é o Windows 10 versão 2004 (build 19041)")]
    OldWindows(u32),
    #[error("ainda não implementado: {0}")]
    NotImplemented(&'static str),
    /// Quem pediu desistiu no meio. Não é falha, e nada ficou para trás.
    #[error("cancelado")]
    Cancelled,
}
