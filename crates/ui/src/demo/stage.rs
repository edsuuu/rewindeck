//! Cada tela em cada estado que ela tem. Os testes percorrem a lista, e o `showcase` tira as imagens dela.

use std::sync::{Arc, LazyLock};

use egui::{Color32, ColorImage, Key, Modifiers, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use rewindeck_core::{
    black::Verdict,
    contract::{
        Config, Corner, Method, MethodChoice, Notice, NvFbcState, Reduction, Request, RestartReason, SECOND, Snapshot, VoiceFilter,
    },
    hotkeys::{Action, Combo},
    text::Language,
};

use super::{DemoLibrary, DemoShell, idle, installed, many_videos, monitor, on_nvidia, release, running, videos};
use crate::{Desk, DriverState, Export, Notices, Page, Screen, Section, Shell, UpdateState, VideoState, badges, draw_badge, scene};

static SCENE: LazyLock<Arc<ColorImage>> = LazyLock::new(|| Arc::new(scene::draw([960, 540], 4.0)));

/// Altura do aviso na tela.
pub const NOTICE_TOP: f32 = 105.0;

pub enum Show {
    Screen(Page),
    /// A janela do programa.
    Desk(Section),
    /// Só o jogo, com os indicadores e um aviso.
    Game(Option<Notice>),
    /// Todos os avisos numa folha.
    Notices,
}

pub struct Stage {
    pub name: &'static str,
    pub show: Show,
    pub snapshot: Snapshot,
    pub shell: DemoShell,
    /// Teclas apertadas, uma por vez, para chegar ao estado.
    pub keys: Vec<(Modifiers, Key)>,
    pub taken: Option<Combo>,
}

impl Stage {
    fn new(name: &'static str, show: Show, snapshot: Snapshot) -> Self {
        Self { name, show, snapshot, shell: DemoShell::default(), keys: Vec::new(), taken: None }
    }

    pub fn screen(name: &'static str, page: Page, snapshot: Snapshot) -> Self {
        Self::new(name, Show::Screen(page), snapshot)
    }

    fn gallery(name: &'static str, library: DemoLibrary) -> Self {
        let mut stage = Self::new(name, Show::Screen(Page::Gallery), idle());
        stage.shell.library = library;
        stage
    }

    pub fn desk(name: &'static str, section: Section, snapshot: Snapshot) -> Self {
        Self::new(name, Show::Desk(section), snapshot)
    }

    /// A janela com o primeiro vídeo pronto aberto no editor.
    fn editor(name: &'static str, export: Export) -> Self {
        let mut stage = Self::desk(name, Section::Gallery, idle());
        stage.shell.exporter.state = export;
        stage.press(Modifiers::NONE, Key::Tab, 14).press(Modifiers::NONE, Key::Enter, 1)
    }

    fn driver(name: &'static str, state: DriverState) -> Self {
        let mut stage = Self::desk(name, Section::Driver, idle());
        stage.shell.driver.state = state;
        stage
    }

    fn update(name: &'static str, state: UpdateState, failed: bool, snapshot: Snapshot) -> Self {
        let mut stage = Self::desk(name, Section::Settings(Page::Recording), snapshot);
        (stage.shell.updates.state, stage.shell.updates.failed) = (state, failed);
        stage
    }

    fn press(mut self, modifiers: Modifiers, key: Key, times: usize) -> Self {
        self.keys.extend(std::iter::repeat_n((modifiers, key), times));
        self
    }

    fn listing(mut self, library: DemoLibrary) -> Self {
        self.shell.library = library;
        self
    }

    fn configured(mut self, change: impl FnOnce(&mut Config)) -> Self {
        change(&mut self.snapshot.config);
        self
    }
}

pub fn stages() -> Vec<Stage> {
    use Verdict::{AllBlack, Hole, NotChecked, Protected, Same};
    let screen = Stage::screen;
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let only = |state| DemoLibrary::Ready(videos().into_iter().filter(|video| video.state == state).collect());

    let mut repeated = screen("atalhos-repetido", Page::Hotkeys, idle()).press(shift, Key::Tab, 1).press(none, Key::Enter, 1);
    repeated = repeated.press(Modifiers::ALT, Key::F9, 1);
    let taken = Combo { alt: true, control: false, shift: false, key: "KeyZ".into() };
    let mut player_failed = Stage::gallery("galeria-tocador-falhou", DemoLibrary::Ready(videos()));
    player_failed.shell.player.failure = Some("O Windows não tem o codec deste vídeo.".into());
    let mut delete_refused = Stage::gallery("galeria-exclusao-recusada", DemoLibrary::Ready(videos()));
    delete_refused.shell.failure = Some("O Windows não conseguiu mandar o arquivo para a lixeira.".into());
    delete_refused = delete_refused.press(none, Key::Tab, 2).press(none, Key::Enter, 1).press(none, Key::Tab, 1).press(none, Key::Enter, 1);
    let mut fps_from_capture = screen("indicadores-dois", Page::Indicators, idle());
    fps_from_capture.shell.fps = Some(crate::Fps { value: 60, source: crate::FpsSource::Capture });
    let english = |config: &mut Config| config.look.language = Language::English;
    let replay_only = Snapshot { recording: None, ..running(Same) };

    vec![
        screen("menu", Page::Menu, idle()),
        screen("menu-replay", Page::Menu, idle()).press(none, Key::Enter, 1),
        screen("menu-replay-ligado", Page::Menu, replay_only.clone()).press(none, Key::Enter, 1),
        screen("menu-gravando", Page::Menu, running(Same)).press(none, Key::Tab, 1).press(none, Key::Enter, 1).configured(|config| {
            config.audio.microphone = true;
            config.indicators.fps = Some(Corner::TopRight);
        }),
        screen("configuracoes", Page::Settings, idle()),
        screen("monitor", Page::Monitor, idle()),
        screen("monitor-desligado", Page::Monitor, idle())
            .configured(|config| config.monitor = Some(monitor("Projetor", (1920, 1080), false).choice)),
        screen("indicadores", Page::Indicators, idle()),
        fps_from_capture.configured(|config| config.indicators.fps = Some(Corner::TopRight)),
        screen("indicadores-desligado", Page::Indicators, idle()).configured(|config| config.indicators.status = None),
        screen("atalhos", Page::Hotkeys, idle()),
        repeated,
        Stage { taken: Some(taken), ..screen("atalhos-em-uso", Page::Hotkeys, idle()) }.configured(|config| {
            config.hotkeys.remove(&Action::Microphone);
        }),
        screen("captura", Page::Recording, idle()),
        screen("captura-resolucao", Page::Recording, idle()).press(shift, Key::Tab, 5).press(none, Key::Enter, 1),
        screen("captura-bloqueada", Page::Recording, running(Same)),
        screen("audio", Page::Audio, idle()),
        screen("audio-microfone", Page::Audio, idle()).configured(|config| config.audio.microphone = true),
        screen("audio-gravando", Page::Audio, replay_only),
        screen("pastas", Page::Folders, idle()).configured(|config| {
            config.folders.videos = Some("Jogos/Clipes da turma/Temporada de inverno/Melhores momentos/2026/Dezembro/Rewindeck".into());
        }),
        screen("pastas-bloqueadas", Page::Folders, running(Same)),
        screen("diagnostico-parado", Page::Diagnostics, idle()),
        screen("diagnostico-comparando", Page::Diagnostics, running(NotChecked)),
        screen("diagnostico-igual", Page::Diagnostics, running(Same)),
        screen("diagnostico-buraco", Page::Diagnostics, running(Hole)),
        screen("diagnostico-preto", Page::Diagnostics, running(AllBlack))
            .configured(|config| config.capture.choice = MethodChoice::Fixed(Method::Wgc)),
        screen("diagnostico-protegido", Page::Diagnostics, running(Protected)),
        screen("diagnostico-nvfbc", Page::Diagnostics, on_nvidia(NvFbcState::Ready)),
        screen("diagnostico-nvfbc-desligado", Page::Diagnostics, on_nvidia(NvFbcState::Off)),
        screen("diagnostico-nvfbc-impedido", Page::Diagnostics, on_nvidia(NvFbcState::Blocked)),
        screen("preferencias", Page::Preferences, idle()),
        Stage::gallery("galeria", DemoLibrary::Ready(videos())),
        Stage::gallery("galeria-corte", DemoLibrary::Ready(videos()))
            .press(shift, Key::Tab, 3)
            .press(none, Key::Enter, 1)
            .press(none, Key::Tab, 3)
            .press(none, Key::PageUp, 2)
            .press(none, Key::Tab, 1)
            .press(none, Key::PageDown, 3),
        Stage::gallery("galeria-excluir", DemoLibrary::Ready(videos())).press(none, Key::Tab, 2).press(none, Key::Enter, 1),
        Stage::gallery("galeria-gravando", only(VideoState::Recording)),
        Stage::gallery("galeria-quebrado", only(VideoState::Broken)),
        player_failed,
        delete_refused,
        Stage::gallery("galeria-nome-longo", DemoLibrary::Ready(videos().into_iter().skip(2).collect())),
        Stage::gallery("galeria-500", DemoLibrary::Ready(many_videos(500))),
        Stage::gallery("galeria-vazia", DemoLibrary::Ready(Vec::new())),
        Stage::gallery("galeria-carregando", DemoLibrary::Loading),
        Stage::gallery("galeria-erro", DemoLibrary::Failed("A pasta não existe mais ou o disco foi desconectado.".into())),
        Stage::desk("janela-galeria", Section::Gallery, idle()),
        Stage::desk("janela-galeria-vazia", Section::Gallery, idle()).listing(DemoLibrary::Ready(Vec::new())),
        Stage::desk("janela-galeria-carregando", Section::Gallery, idle()).listing(DemoLibrary::Loading),
        Stage::desk("janela-galeria-erro", Section::Gallery, idle())
            .listing(DemoLibrary::Failed("A pasta não existe mais ou o disco foi desconectado.".into())),
        Stage::editor("janela-editor", Export::Idle),
        Stage::editor("janela-editor-salvando", Export::Working(0.4)),
        Stage::editor("janela-editor-pronto", Export::Done(videos().swap_remove(3).path)),
        Stage::editor("janela-editor-falhou", Export::Failed("Não há espaço no disco para o clipe.".into())),
        Stage::driver("janela-driver-parado", DriverState::Idle),
        Stage::driver("janela-driver-procurando", DriverState::Checking),
        Stage::driver("janela-driver-em-dia", DriverState::UpToDate { installed: installed(), release: release() }),
        Stage::driver("janela-driver-novo", DriverState::Available { installed: installed(), release: release() }),
        Stage::driver(
            "janela-driver-baixando",
            DriverState::Downloading { release: release(), received: 412_000_000, total: 1_040_000_000 },
        ),
        Stage::driver("janela-driver-conferindo", DriverState::Verifying { release: release() }),
        Stage::driver("janela-driver-pronto", DriverState::Ready { release: release() }),
        Stage::driver("janela-driver-instalando", DriverState::Installing { release: release() }),
        Stage::driver("janela-driver-falhou", DriverState::Failed("Sem resposta da NVIDIA. Confira a internet.".into())),
        Stage::driver("janela-driver-sem-placa", DriverState::Unsupported),
        Stage::driver("janela-driver-ingles", DriverState::Available { installed: installed(), release: release() }).configured(english),
        Stage::desk("janela-monitor", Section::Settings(Page::Monitor), idle()),
        Stage::desk("janela-captura", Section::Settings(Page::Recording), idle()),
        Stage::desk("janela-captura-bloqueada", Section::Settings(Page::Recording), running(Same)),
        Stage::desk("janela-audio", Section::Settings(Page::Audio), idle()),
        Stage::desk("janela-audio-filtro", Section::Settings(Page::Audio), idle()).configured(|config| {
            config.audio.microphone = true;
            config.audio.voice = VoiceFilter { reduction: Reduction::Strong, low_cut: true, gate: true, gate_db: -45.0 };
        }),
        Stage::desk("janela-atalhos", Section::Settings(Page::Hotkeys), idle()),
        Stage::desk("janela-indicadores", Section::Settings(Page::Indicators), idle()),
        Stage::desk("janela-pastas", Section::Settings(Page::Folders), idle()),
        Stage::desk("janela-preferencias", Section::Settings(Page::Preferences), idle()),
        Stage::desk("janela-diagnostico", Section::Settings(Page::Diagnostics), running(Same)),
        Stage::desk("janela-diagnostico-nvfbc", Section::Settings(Page::Diagnostics), on_nvidia(NvFbcState::Ready)),
        Stage::desk("janela-diagnostico-desligado", Section::Settings(Page::Diagnostics), on_nvidia(NvFbcState::Off)),
        Stage::desk("janela-diagnostico-impedido", Section::Settings(Page::Diagnostics), on_nvidia(NvFbcState::Blocked)),
        Stage::desk("janela-logs", Section::Logs, idle()),
        // Dez no menu ao lado, seis nos botões e filtros, e o erro é o quinto da lista.
        Stage::desk("janela-logs-recado", Section::Logs, idle()).press(none, Key::Tab, 21).press(none, Key::Enter, 1),
        Stage::desk("janela-logs-ingles", Section::Logs, idle()).configured(english),
        Stage::desk("janela-ingles", Section::Gallery, idle()).configured(english),
        Stage::update("janela-atualizacao", UpdateState::Ready("0.10.12".into()), false, idle()),
        Stage::update("janela-atualizacao-ingles", UpdateState::Ready("0.10.12".into()), false, idle()).configured(english),
        Stage::update("janela-atualizacao-gravando", UpdateState::Ready("0.10.12".into()), false, running(Same)),
        Stage::update("janela-atualizacao-falhou", UpdateState::Ready("0.10.12".into()), true, idle()),
        Stage::update("janela-atualizacao-baixando", UpdateState::Downloading("0.10.12".into()), false, idle()),
        Stage::update("janela-atualizacao-sem-instalador", UpdateState::Found("0.10.12".into()), false, idle()),
        Stage::new("jogo-replay-salvo", Show::Game(Some(notices().swap_remove(2))), running(Same)),
        Stage::new("jogo-indicadores", Show::Game(None), Snapshot { replay: None, ..running(Same) })
            .configured(|config| config.indicators.fps = Some(Corner::TopRight)),
        Stage::new("avisos", Show::Notices, idle()),
        Stage::new("avisos-ingles", Show::Notices, idle()).configured(english),
        screen("menu-ingles", Page::Menu, running(Same)).press(none, Key::Enter, 1).configured(english),
        screen("captura-ingles", Page::Recording, idle()).configured(english),
        screen("diagnostico-ingles", Page::Diagnostics, running(Hole)).configured(english),
    ]
}

pub fn notices() -> Vec<Notice> {
    let path = || "Vídeos/Rewindeck/Replay.mp4".into();
    vec![
        Notice::ReplayOn,
        Notice::ReplayOff,
        Notice::ReplaySaving,
        Notice::ReplaySaved { path: path(), length: 301 * SECOND },
        Notice::RecordingStarted,
        Notice::RecordingSaved { path: path() },
        Notice::NoSpace { needed: 1_875_000_000, free: 412_000_000 },
        Notice::HotkeyTaken { combo: Combo { alt: true, control: false, shift: true, key: "F10".into() } },
        Notice::CaptureFailed { reason: "timeout".into() },
        Notice::CaptureRecovered,
        Notice::ProtectedContent { window: "Episódio 4 de uma série com um nome bem comprido - Navegador".into() },
        Notice::NvFbcOff,
        Notice::MethodSwitched { monitor: "1".into(), from: Method::Wgc, to: Method::Dda },
        Notice::Restarted { reason: RestartReason::SizeChanged },
        Notice::Restarted { reason: RestartReason::ClockJumped },
        Notice::Restarted { reason: RestartReason::EncoderStalled },
        Notice::Restarted { reason: RestartReason::DeviceLost },
        Notice::EncoderFallback { wanted: "NVENC H.264".into(), used: "Media Foundation H.264".into() },
        Notice::FramesDropped { count: 128 },
        Notice::Microphone { on: true },
        Notice::Failed { reason: "codificador: nenhum quadro saiu do codificador, e nada foi gravado".into() },
        Notice::SettingsReset,
        Notice::VideosFolderUnavailable,
        Notice::NvidiaAppOpen,
    ]
}

/// Desenha um [`Stage`] sobre a cena, como a sobreposição fica sobre o jogo.
pub struct Stand {
    pub stage: Stage,
    pub screen: Screen,
    pub desk: Desk,
    notices: Vec<Notices>,
    scene: Option<TextureHandle>,
}

impl Stand {
    pub fn new(stage: Stage) -> Self {
        let mut screen = Screen::default();
        if let Show::Screen(page) = stage.show {
            screen.show(page);
        }
        if let Some(combo) = &stage.taken {
            screen.hotkey_taken(combo.clone());
        }
        let shown = match &stage.show {
            Show::Screen(_) | Show::Desk(_) => Vec::new(),
            Show::Game(notice) => notice.iter().cloned().collect(),
            Show::Notices => notices(),
        };
        let mut desk = Desk::default();
        if let Show::Desk(section) = stage.show {
            desk.show(section);
        }
        let queue = |notice| {
            let mut notices = Notices::default();
            notices.push(notice);
            notices
        };
        Self { stage, screen, desk, notices: shown.into_iter().map(queue).collect(), scene: None }
    }

    pub fn draw(&mut self, ui: &mut Ui) -> Vec<Request> {
        let window = ui.ctx().content_rect();
        let scene = self.scene.get_or_insert_with(|| ui.ctx().load_texture("scene", SCENE.clone(), TextureOptions::LINEAR));
        ui.painter().image(scene.id(), window, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let (snapshot, look) = (&self.stage.snapshot, &self.stage.snapshot.config.look);
        match self.stage.show {
            Show::Screen(_) => return self.screen.draw(ui, snapshot, &mut self.stage.shell),
            Show::Desk(_) => return self.desk.draw(ui, snapshot, &mut self.stage.shell),
            Show::Game(_) => {
                for (badge, rect) in badges(window, snapshot) {
                    draw_badge(ui, rect, badge, snapshot, self.stage.shell.fps());
                }
                for notices in &mut self.notices {
                    notices.prepare(ui, look);
                    notices.draw(ui, notices.layout().viewport(window), look);
                }
            }
            Show::Notices => {
                for (slot, notices) in self.notices.iter_mut().enumerate() {
                    let (column, line) = ((slot % 4) as f32, (slot / 4) as f32);
                    let corner = window.min + vec2(180.0 + 420.0 * column, 180.0 + 150.0 * line);
                    notices.prepare(ui, look);
                    let layout = notices.layout();
                    let viewport = layout.viewport_at(corner + vec2(layout.size().x, 0.0));
                    notices.draw(ui, viewport, look);
                }
            }
        }
        Vec::new()
    }
}
