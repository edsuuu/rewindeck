//! O que as telas pedem ao aplicativo e o motor não faz: disco, tocador e janelas do sistema.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use egui::{ColorImage, TextureId};
use rewindeck_core::contract::{MonitorChoice, Tick};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoState {
    Ready,
    /// Outro processo ou este ainda grava. No Windows ninguém mais consegue abrir.
    Recording,
    Broken,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub path: PathBuf,
    /// A pasta do jogo. `None`: o arquivo está solto na pasta de vídeos.
    pub game: Option<String>,
    pub length: Option<Tick>,
    pub bytes: u64,
    pub state: VideoState,
    /// 320 × 180, ou 160 × 90 nos vídeos antigos. Sem ela a galeria mostra um ícone.
    pub thumbnail: Option<Arc<ColorImage>>,
}

impl Video {
    pub fn name(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// O nome sem o do jogo, que já está escrito por perto.
    pub fn title(&self) -> String {
        let name = self.name();
        let rest = self.game.as_ref().and_then(|game| name.strip_prefix(game.as_str())?.strip_prefix(' '));
        rest.map_or(name.clone(), str::to_owned)
    }
}

pub enum Library<'a> {
    Loading,
    Failed(&'a str),
    /// Do mais novo para o mais velho.
    Ready(&'a [Video]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Temporary,
    Videos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpsSource {
    /// Eventos do Windows: os quadros que o jogo apresentou.
    Events,
    /// Quadros novos que a captura recebeu, até a taxa do monitor.
    Capture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fps {
    pub value: u32,
    pub source: FpsSource,
}

/// Um monitor ligado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub choice: MonitorChoice,
    pub size: (u32, u32),
    /// É o principal do Windows.
    pub primary: bool,
}

/// Erro já escrito para a pessoa ler.
pub type Outcome = Result<(), String>;

pub trait Shell {
    fn library(&self) -> Library<'_>;
    fn reload(&mut self);
    fn open_videos_folder(&mut self) -> Outcome;
    /// Manda para a lixeira. A tela já fechou o vídeo no tocador.
    fn delete(&mut self, video: &Path) -> Outcome;
    /// A pasta que vale agora, escolhida ou do Windows.
    fn folder(&self, folder: Folder) -> PathBuf;
    /// Abre a janela do sistema. `None`: a pessoa desistiu.
    fn choose_folder(&mut self, folder: Folder) -> Option<PathBuf>;
    fn player(&mut self) -> &mut dyn Player;
    /// `None`: nenhuma leitura ainda.
    fn fps(&self) -> Option<Fps>;
    /// Último quadro capturado, para `Backdrop::Frame`.
    fn backdrop(&self) -> Option<TextureId>;
    /// Liga o NvFBC no driver. A placa de vídeo reinicia, e o programa fecha e abre de novo. A pessoa já foi avisada.
    fn turn_on_nvfbc(&mut self) -> Outcome;
    /// Os ligados agora, com o principal na frente.
    fn monitors(&mut self) -> Vec<Monitor>;
}

/// O que só a janela do programa pede.
pub trait DeskShell: Shell {
    /// Troca o nome, sem a extensão, e devolve o caminho novo. A tela já fechou o vídeo no tocador.
    fn rename(&mut self, file: &Path, name: &str) -> Result<PathBuf, String>;
    fn exporter(&mut self) -> &mut dyn Exporter;
    fn driver(&mut self) -> &mut dyn Driver;
    fn journal(&mut self) -> &mut dyn Journal;
    fn startup(&mut self) -> &mut dyn Startup;
    fn updates(&mut self) -> &mut dyn Updates;
}

/// Uma versão nova do Rewindeck, pelo número dela.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Nothing,
    /// Esta cópia não se atualiza sozinha.
    Found(String),
    Downloading(String),
    Ready(String),
    /// O programa está fechando.
    Installing(String),
}

pub trait Updates {
    fn state(&self) -> UpdateState;
    /// A última tentativa de instalar não deu certo.
    fn has_failed(&self) -> bool;
    /// Pronta, fecha o programa, instala e abre de novo como estava. Só encontrada, abre a página dela.
    fn apply(&mut self);
}

/// Abrir com o Windows, já como administrador.
pub trait Startup {
    /// `None`: esta cópia não veio do instalador, e não há o que ligar.
    fn is_on(&self) -> Option<bool>;
    fn set(&mut self, on: bool) -> Outcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Um recado do registro.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `2026-12-24 18:07:58.129`.
    pub at: String,
    pub severity: Severity,
    /// A parte do programa que escreveu.
    pub source: String,
    pub text: String,
}

pub trait Journal {
    /// Do mais velho para o mais novo, com o que chegou até agora.
    fn follow(&mut self) -> &[Entry];
    fn folder(&self) -> PathBuf;
    fn open_folder(&mut self) -> Outcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Original,
    /// 9:16, na altura inteira da imagem.
    Vertical,
}

/// Um trecho que vira arquivo novo. O original fica como está.
#[derive(Clone, PartialEq)]
pub struct Clip {
    pub source: PathBuf,
    pub from: Tick,
    pub to: Tick,
    pub sound: bool,
    pub shape: Shape,
    /// Que pedaço da imagem fica no vertical: 0 é a esquerda, 1 é a direita.
    pub focus: f32,
    /// O quadro que está na tela, para a miniatura.
    pub cover: Option<Arc<ColorImage>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Export {
    #[default]
    Idle,
    /// De 0 a 1.
    Working(f32),
    Done(PathBuf),
    Failed(String),
}

/// Um trecho por vez.
pub trait Exporter {
    fn start(&mut self, clip: Clip);
    fn cancel(&mut self);
    fn state(&self) -> Export;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Installed {
    pub card: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub bytes: Option<u64>,
    /// Só texto.
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum DriverState {
    #[default]
    Idle,
    Checking,
    /// Não há placa NVIDIA.
    Unsupported,
    UpToDate {
        installed: Installed,
        release: Release,
    },
    Available {
        installed: Installed,
        release: Release,
    },
    Downloading {
        release: Release,
        received: u64,
        total: u64,
    },
    Verifying {
        release: Release,
    },
    /// No disco, com a assinatura da NVIDIA conferida.
    Ready {
        release: Release,
    },
    /// O instalador da NVIDIA está aberto.
    Installing {
        release: Release,
    },
    Failed(String),
}

pub trait Driver {
    fn state(&self) -> DriverState;
    fn check(&mut self);
    fn download(&mut self);
    fn cancel(&mut self);
    fn install(&mut self);
    /// A página do driver no site da NVIDIA.
    fn open_page(&mut self) -> Outcome;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    pub position: Tick,
    pub length: Tick,
    pub playing: bool,
    pub volume: f32,
}

/// Quantos quadros a faixa de corte tem.
pub const STRIP_FRAMES: usize = 24;

/// Tocador da galeria, um vídeo por vez. No Windows é o do sistema; nos testes, o de `demo`.
pub trait Player {
    /// Abre parado no primeiro quadro.
    fn open(&mut self, video: &Path) -> Outcome;
    /// Solta o arquivo.
    fn close(&mut self);
    fn play(&mut self, playing: bool);
    fn seek(&mut self, position: Tick);
    fn set_volume(&mut self, volume: f32);
    /// `None`: nada aberto.
    fn playback(&self) -> Option<Playback>;
    /// O quadro da vez. O mesmo `Arc` enquanto a imagem não muda.
    fn frame(&mut self) -> Option<Arc<ColorImage>>;
    /// `STRIP_FRAMES` quadros pequenos, espalhados por igual pelo vídeo aberto, com os que já ficaram prontos. O primeiro pedido
    /// começa o trabalho.
    fn strip(&mut self) -> Vec<Option<Arc<ColorImage>>>;
}
