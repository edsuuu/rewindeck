//! O que substitui o Windows nos testes, nas imagens e na demonstração no Mac: galeria, tocador e retratos do motor.

pub mod stage;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Instant,
};

use egui::{ColorImage, TextureId};
use rewindeck_core::{
    black::{PROBE_SIZE, Verdict},
    contract::{CaptureStatus, Method, MonitorChoice, NvFbcState, Probe, SECOND, Snapshot, Tick},
};

use crate::{
    scene,
    shell::{
        Clip, DeskShell, Driver, DriverState, Entry, Export, Exporter, Folder, Fps, FpsSource, Installed, Journal, Library, Monitor,
        Outcome, Playback, Player, Release, STRIP_FRAMES, Severity, Shell, Startup, UpdateState, Updates, Video, VideoState,
    },
};

#[derive(Debug, Clone, PartialEq)]
pub enum DemoLibrary {
    Loading,
    Failed(String),
    Ready(Vec<Video>),
}

pub struct DemoShell {
    pub library: DemoLibrary,
    pub player: DemoPlayer,
    pub exporter: DemoExporter,
    pub driver: DemoDriver,
    pub journal: DemoJournal,
    pub startup: DemoStartup,
    pub updates: DemoUpdates,
    pub fps: Option<Fps>,
    pub backdrop: Option<TextureId>,
    /// O que a pessoa "escolhe" na janela do sistema.
    pub choice: Option<PathBuf>,
    pub monitors: Vec<Monitor>,
    /// Motivo com que excluir e abrir a pasta falham.
    pub failure: Option<String>,
    /// O que as telas pediram, em ordem.
    pub log: Vec<String>,
}

impl Default for DemoShell {
    fn default() -> Self {
        Self {
            library: DemoLibrary::Ready(videos()),
            player: DemoPlayer::default(),
            exporter: DemoExporter::default(),
            driver: DemoDriver::default(),
            journal: DemoJournal::default(),
            startup: DemoStartup(Some(true)),
            updates: DemoUpdates::default(),
            fps: Some(Fps { value: 144, source: FpsSource::Events }),
            backdrop: None,
            choice: Some(PathBuf::from("Jogos/Clipes")),
            monitors: vec![monitor("Mesa", (2560, 1440), true), monitor("Sala", (3840, 2160), false)],
            failure: None,
            log: Vec::new(),
        }
    }
}

pub fn monitor(name: &str, size: (u32, u32), primary: bool) -> Monitor {
    Monitor { choice: MonitorChoice { id: format!("aparelho {name}"), name: name.into() }, size, primary }
}

impl DemoShell {
    fn outcome(&self) -> Outcome {
        self.failure.clone().map_or(Ok(()), Err)
    }
}

impl Shell for DemoShell {
    fn library(&self) -> Library<'_> {
        match &self.library {
            DemoLibrary::Loading => Library::Loading,
            DemoLibrary::Failed(reason) => Library::Failed(reason),
            DemoLibrary::Ready(videos) => Library::Ready(videos),
        }
    }

    fn reload(&mut self) {
        self.log.push("reload".into());
    }

    fn open_videos_folder(&mut self) -> Outcome {
        self.log.push("open folder".into());
        self.outcome()
    }

    fn delete(&mut self, path: &Path) -> Outcome {
        self.log.push(format!("delete {}", path.display()));
        self.outcome()?;
        if let DemoLibrary::Ready(videos) = &mut self.library {
            videos.retain(|video| video.path != path);
        }
        Ok(())
    }

    fn folder(&self, folder: Folder) -> PathBuf {
        PathBuf::from(match folder {
            Folder::Temporary => "AppData/Local/Temp/Rewindeck",
            Folder::Videos => "Vídeos/Rewindeck",
        })
    }

    fn choose_folder(&mut self, folder: Folder) -> Option<PathBuf> {
        self.log.push(format!("choose {folder:?}"));
        self.choice.clone()
    }

    fn player(&mut self) -> &mut dyn Player {
        &mut self.player
    }

    fn fps(&self) -> Option<Fps> {
        self.fps
    }

    fn backdrop(&self) -> Option<TextureId> {
        self.backdrop
    }

    fn turn_on_nvfbc(&mut self) -> Outcome {
        self.log.push("nvfbc on".into());
        self.outcome()
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.monitors.clone()
    }
}

impl DeskShell for DemoShell {
    fn rename(&mut self, file: &Path, name: &str) -> Result<PathBuf, String> {
        self.log.push(format!("rename {} {name}", file.display()));
        self.outcome()?;
        let renamed = file.with_file_name(format!("{name}.{}", file.extension().unwrap_or_default().to_string_lossy()));
        let videos = if let DemoLibrary::Ready(videos) = &mut self.library { videos.as_mut_slice() } else { &mut [] };
        for listed in videos.iter_mut().filter(|listed| listed.path == file) {
            listed.path.clone_from(&renamed);
        }
        Ok(renamed)
    }

    fn exporter(&mut self) -> &mut dyn Exporter {
        &mut self.exporter
    }

    fn driver(&mut self) -> &mut dyn Driver {
        &mut self.driver
    }

    fn journal(&mut self) -> &mut dyn Journal {
        &mut self.journal
    }

    fn startup(&mut self) -> &mut dyn Startup {
        &mut self.startup
    }

    fn updates(&mut self) -> &mut dyn Updates {
        &mut self.updates
    }
}

#[derive(Debug, Default)]
pub struct DemoUpdates {
    pub state: UpdateState,
    pub failed: bool,
    /// Quantas vezes a pessoa mandou atualizar.
    pub applied: u32,
}

impl Updates for DemoUpdates {
    fn state(&self) -> UpdateState {
        self.state.clone()
    }

    fn has_failed(&self) -> bool {
        self.failed
    }

    fn apply(&mut self) {
        self.applied += 1;
    }
}

/// Se o programa abre com o Windows de mentira.
#[derive(Debug)]
pub struct DemoStartup(pub Option<bool>);

impl Startup for DemoStartup {
    fn is_on(&self) -> Option<bool> {
        self.0
    }

    fn set(&mut self, on: bool) -> Outcome {
        self.0 = Some(on);
        Ok(())
    }
}

pub struct DemoJournal {
    pub entries: Vec<Entry>,
    /// Quantas vezes a pasta foi aberta.
    pub opened: u32,
}

impl Default for DemoJournal {
    fn default() -> Self {
        let long = "a janela não abriu com Wgpu: a placa de vídeo recusou a superfície da janela depois de três tentativas seguidas, e o \
                    desenho passou para o OpenGL, que é mais lento mas funciona em qualquer computador\nsegunda linha do mesmo recado";
        let lines = [
            (Severity::Info, "rewindeck::log", "Rewindeck aberto"),
            (Severity::Error, "rewindeck", long),
            (Severity::Info, "rewindeck::log", "Replay ligado"),
            (Severity::Warning, "rewindeck_win::fps", "a sessão de FPS não encerrou: erro 5"),
            (Severity::Info, "rewindeck::overlay", "sobreposição aberta"),
            (Severity::Info, "rewindeck::log", "Gravação salva: Vídeos/Rewindeck/Rewindeck 2026-12-24 18.12.40.mp4"),
        ];
        let entry = |(index, (severity, source, text)): (usize, (Severity, &str, &str))| Entry {
            at: format!("2026-12-24 18:{:02}:{:02}.129", index * 2, index * 7),
            severity,
            source: source.into(),
            text: text.into(),
        };
        Self { entries: lines.into_iter().enumerate().map(entry).collect(), opened: 0 }
    }
}

impl Journal for DemoJournal {
    fn follow(&mut self) -> &[Entry] {
        &self.entries
    }

    fn folder(&self) -> PathBuf {
        PathBuf::from("AppData/Roaming/Rewindeck/logs")
    }

    fn open_folder(&mut self) -> Outcome {
        self.opened += 1;
        Ok(())
    }
}

/// Guarda os clipes pedidos. O andamento é o que o teste puser.
#[derive(Default)]
pub struct DemoExporter {
    pub state: Export,
    pub clips: Vec<Clip>,
}

impl Exporter for DemoExporter {
    fn start(&mut self, clip: Clip) {
        self.clips.push(clip);
        self.state = Export::Working(0.4);
    }

    fn cancel(&mut self) {
        self.state = Export::Idle;
    }

    fn state(&self) -> Export {
        self.state.clone()
    }
}

/// Anda um passo por pedido, sem rede nem instalador.
#[derive(Default)]
pub struct DemoDriver {
    pub state: DriverState,
    pub log: Vec<&'static str>,
}

impl Driver for DemoDriver {
    fn state(&self) -> DriverState {
        self.state.clone()
    }

    fn check(&mut self) {
        self.log.push("check");
        self.state = DriverState::Checking;
    }

    fn download(&mut self) {
        self.log.push("download");
        self.state = DriverState::Downloading { release: release(), received: 0, total: 1_040_000_000 };
    }

    fn cancel(&mut self) {
        self.log.push("cancel");
        self.state = DriverState::Available { installed: installed(), release: release() };
    }

    fn install(&mut self) {
        self.log.push("install");
        self.state = DriverState::Installing { release: release() };
    }

    fn open_page(&mut self) -> Outcome {
        self.log.push("page");
        Ok(())
    }
}

pub fn installed() -> Installed {
    Installed { card: "GeForce RTX 5070 Ti".into(), version: "621.47".into() }
}

/// Uma versão inventada, com notas de vários parágrafos.
pub fn release() -> Release {
    let line = "Corrige travamentos em jogos com tela cheia e melhora o desempenho em títulos recentes.\n\n";
    Release { version: "625.10".into(), date: "12 de janeiro de 2027".into(), bytes: Some(1_040_000_000), notes: line.repeat(14) }
}

/// Toca a cena de demonstração no lugar do arquivo.
#[derive(Default)]
pub struct DemoPlayer {
    /// Motivo com que abrir falha.
    pub failure: Option<String>,
    /// Como saber a duração do arquivo. Sem isto, todo vídeo tem um minuto e meio.
    pub measure: Option<fn(&Path) -> Option<Tick>>,
    opened: Option<Playback>,
    since: Option<Instant>,
    frame: Option<(Tick, Arc<ColorImage>)>,
    strip: Vec<Option<Arc<ColorImage>>>,
}

impl DemoPlayer {
    fn position(&self) -> Tick {
        let Some(playback) = self.opened else { return 0 };
        let played = self.since.map_or(0, |since| (since.elapsed().as_nanos() / 100) as Tick);
        (playback.position + played).min(playback.length)
    }
}

impl Player for DemoPlayer {
    fn open(&mut self, video: &Path) -> Outcome {
        if let Some(reason) = &self.failure {
            return Err(reason.clone());
        }
        let length = self.measure.and_then(|measure| measure(video)).unwrap_or(95 * SECOND);
        self.opened = Some(Playback { position: 0, length, playing: false, volume: 0.8 });
        self.since = None;
        self.strip.clear();
        Ok(())
    }

    fn close(&mut self) {
        self.opened = None;
        self.since = None;
        self.frame = None;
        self.strip.clear();
    }

    fn play(&mut self, playing: bool) {
        let position = self.position();
        let Some(playback) = &mut self.opened else { return };
        playback.position = position;
        playback.playing = playing;
        self.since = playing.then(Instant::now);
    }

    fn seek(&mut self, position: Tick) {
        let Some(playback) = &mut self.opened else { return };
        playback.position = position.clamp(0, playback.length);
        self.since = playback.playing.then(Instant::now);
    }

    fn set_volume(&mut self, volume: f32) {
        if let Some(playback) = &mut self.opened {
            playback.volume = volume;
        }
    }

    fn playback(&self) -> Option<Playback> {
        let playback = self.opened?;
        let position = self.position();
        Some(Playback { position, playing: playback.playing && position < playback.length, ..playback })
    }

    fn frame(&mut self) -> Option<Arc<ColorImage>> {
        self.opened?;
        let tick = self.position() * 30 / SECOND;
        if self.frame.as_ref().is_none_or(|(shown, _)| *shown != tick) {
            self.frame = Some((tick, Arc::new(scene::draw([640, 360], tick as f64 / 30.0))));
        }
        self.frame.as_ref().map(|(_, image)| image.clone())
    }

    fn strip(&mut self) -> Vec<Option<Arc<ColorImage>>> {
        let Some(playback) = self.opened else { return Vec::new() };
        if self.strip.is_empty() {
            let moment = |index: usize| playback.length as f64 / SECOND as f64 * (index as f64 + 0.5) / STRIP_FRAMES as f64;
            self.strip = (0..STRIP_FRAMES).map(|index| Some(Arc::new(scene::draw([96, 54], moment(index))))).collect();
        }
        self.strip.clone()
    }
}

/// Desenhadas uma vez só: os testes montam centenas de galerias.
static THUMBNAILS: LazyLock<[Arc<ColorImage>; 6]> =
    LazyLock::new(|| [4.0, 11.0, 19.0, 26.0, 33.0, 41.0].map(|moment| Arc::new(scene::draw([160, 90], moment))));

fn video(name: &str, length: Option<Tick>, bytes: u64, state: VideoState, thumbnail: Option<usize>) -> Video {
    Video {
        path: PathBuf::from("Vídeos/Rewindeck").join(format!("{name}.mp4")),
        game: None,
        length,
        bytes,
        state,
        thumbnail: thumbnail.map(|index| THUMBNAILS[index % THUMBNAILS.len()].clone()),
    }
}

impl Video {
    /// Na pasta deste jogo.
    fn of(mut self, game: &str) -> Self {
        self.path = PathBuf::from("Vídeos/Rewindeck").join(game).join(self.path.file_name().unwrap_or_default());
        self.game = Some(game.into());
        self
    }
}

/// Um de cada caso: gravando, comum, nome longo, pasta de jogo e arquivo que não abre.
pub fn videos() -> Vec<Video> {
    vec![
        video("Estrada Infinita 2026-12-23 21.40.12", None, 412_000_000, VideoState::Recording, None).of("Estrada Infinita"),
        video("Estrada Infinita 2026-12-23 21.32.05", Some(95 * SECOND), 593_000_000, VideoState::Ready, Some(0)).of("Estrada Infinita"),
        video(
            "Última volta da estrada do amanhecer com a turma toda, sem bater nenhuma vez e com o som separado 2026-12-22",
            Some(3725 * SECOND),
            23_281_000_000,
            VideoState::Ready,
            Some(1),
        )
        .of("Estrada Infinita"),
        video("Área de trabalho 2026-12-21 19.03.44", Some(300 * SECOND), 1_875_000_000, VideoState::Ready, Some(2)).of("Área de trabalho"),
        video("Gravação 2026-12-20 23-59-01", None, 18_000_000, VideoState::Broken, None),
        video("Replay 2026-12-19 20-15-30", Some(15 * SECOND), 94_000_000, VideoState::Ready, Some(3)),
        video("Gravação 2026-12-18 18-22-10", Some(1260 * SECOND), 7_875_000_000, VideoState::Ready, Some(4)),
    ]
}

/// Galeria cheia.
pub fn many_videos(count: usize) -> Vec<Video> {
    let length = |index: usize| Some((20 + index as Tick) * SECOND);
    (0..count)
        .map(|index| video(&format!("Replay {:03}", count - index), length(index), 94_000_000, VideoState::Ready, Some(index)))
        .collect()
}

/// Parado, com os ajustes de fábrica.
pub fn idle() -> Snapshot {
    Snapshot::default()
}

/// Replay e gravação rodando, com o resultado da sonda.
pub fn running(verdict: Verdict) -> Snapshot {
    let capture = CaptureStatus { method: Some(Method::Wgc), verdict, probes: probes(verdict), ..Default::default() };
    Snapshot { replay: Some(247 * SECOND), recording: Some(754 * SECOND), capture, ..idle() }
}

/// O mesmo, numa placa NVIDIA. Pronto, é o NvFBC que grava; impedido, a captura está com o Windows.
pub fn on_nvidia(nvfbc: NvFbcState) -> Snapshot {
    let mut snapshot = running(Verdict::Same);
    snapshot.capture.nvfbc = nvfbc;
    if nvfbc == NvFbcState::Ready {
        (snapshot.capture.method, snapshot.capture.verdict, snapshot.capture.probes) = (Some(Method::NvFbc), Verdict::NotChecked, None);
    }
    snapshot
}

/// As duas imagens que levariam a `verdict`, com o WGC em uso.
pub fn probes(verdict: Verdict) -> Option<Arc<[Probe; 2]>> {
    let (width, _) = PROBE_SIZE;
    let good = scene::bgra(&THUMBNAILS[0]);
    let covered = |x: usize, y: usize| match verdict {
        Verdict::NotChecked | Verdict::Same => false,
        Verdict::AllBlack => true,
        Verdict::Hole | Verdict::Protected => (40..124).contains(&x) && (18..66).contains(&y),
    };
    let mut black = good.clone();
    for (index, pixel) in black.chunks_exact_mut(4).enumerate() {
        if covered(index % width, index / width) {
            pixel.copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    let protected = verdict == Verdict::Protected;
    let other = if protected { black.clone() } else { good };
    (verdict != Verdict::NotChecked).then(|| Arc::new([Probe { bgra: black, protected }, Probe { bgra: other, protected }]))
}
