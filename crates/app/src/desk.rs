//! A janela do programa: galeria, editor, driver da NVIDIA e ajustes. Nasce escondida, e fechar só a esconde.
//!
//! Ela pinta no ritmo dela, com a sobreposição escondida. Por isso o que é dela mora aqui, e não em `App`: o `egui` chama o
//! desenho de fora, sempre na thread das janelas.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use eframe::egui::{Context, IconData, Rect, SystemTheme, TextureId, Ui, ViewportBuilder, ViewportCommand, ViewportId};
use rewindeck_core::{contract::Snapshot, hotkeys::Combo};
use rewindeck_ui::{
    Desk, DeskShell, Driver, DriverState, Export, Exporter, Folder, Fps, Journal, Library, Monitor, Outcome, Page, Player, Section, Shell,
    Startup,
};

use crate::{
    bridge::Command,
    change::Change,
    clips::ClipMaker,
    icon::AppIcon,
    journal::LogJournal,
    shell::AppShell,
    update::{Back, Updates},
};

/// A sobreposição tem outro título: as funções do Windows acham as janelas por ele.
pub const TITLE: &str = "Rewindeck";
/// A miniatura fica pronta pouco depois do aviso de vídeo salvo.
const THUMBNAIL_DELAY: Duration = Duration::from_secs(1);

/// O primeiro quadro só está na tela quando o segundo começa.
pub const FRAMES_BEFORE_SHOWING: u32 = 2;

thread_local! {
    static ROOM: RefCell<Option<Room>> = const { RefCell::new(None) };
}

pub fn icon() -> IconData {
    IconData { rgba: AppIcon::rgba(64), width: 64, height: 64 }
}

pub fn viewport() -> ViewportId {
    ViewportId::from_hash_of("janela do programa")
}

/// O que `main` monta para ela.
pub struct Parts {
    pub shell: AppShell,
    pub maker: ClipMaker,
    pub driver: Box<dyn Driver>,
    pub journal: LogJournal,
    pub startup: Box<dyn Startup>,
    pub updates: Updates,
    /// Como a janela estava antes de uma atualização.
    pub back: Option<Back>,
    pub commands: Sender<Command>,
}

/// O lado de `App`.
pub struct DeskWindow;

impl DeskWindow {
    pub fn new(parts: Parts) -> Self {
        let Parts { shell, maker, driver, journal, startup, updates, back, commands } = parts;
        let shell = ProgramShell { base: shell, maker, driver, journal, startup, updates };
        let room = Room {
            desk: Desk::default(),
            shell,
            commands,
            back,
            place: None,
            open: false,
            hidden_frames: 0,
            focused: false,
            exported: Export::Idle,
            reload_at: None,
            reported: (None, false),
        };
        ROOM.set(Some(room));
        Self
    }

    /// Com a janela do sistema de escolher pasta aberta, o quarto está ocupado, e o pedido se perde.
    fn with<T: Default>(&self, act: impl FnOnce(&mut Room) -> T) -> T {
        ROOM.with(|room| room.try_borrow_mut().ok().and_then(|mut room| room.as_mut().map(act))).unwrap_or_default()
    }

    /// Existe desde o começo, escondida, como as outras janelas. `read` dá o retrato da vez.
    pub fn declare(&self, ctx: &Context, read: impl Fn() -> (Snapshot, Option<Fps>) + Send + Sync + 'static) {
        let window = ViewportBuilder::default().with_title(TITLE).with_icon(icon()).with_visible(false);
        ctx.show_viewport_deferred(viewport(), window, move |ui, _| {
            let (snapshot, fps) = read();
            ROOM.with(|room| {
                if let Ok(mut room) = room.try_borrow_mut()
                    && let Some(room) = room.as_mut()
                {
                    room.draw(ui, &snapshot, fps);
                }
            });
        });
    }

    /// Tamanho e lugar, no meio do monitor, que vem em pontos.
    pub fn fit(&self, ctx: &Context, monitor: Rect) {
        let send = |command| ctx.send_viewport_cmd_to(viewport(), command);
        send(ViewportCommand::SetTheme(SystemTheme::Dark));
        send(ViewportCommand::MinInnerSize(Desk::SMALLEST));
        send(ViewportCommand::InnerSize(Desk::COMFORTABLE));
        send(ViewportCommand::OuterPosition(monitor.center() - Desk::COMFORTABLE / 2.0));
    }

    /// Se a janela tem de voltar sozinha, porque estava aberta quando o programa fechou para se atualizar.
    pub fn comes_back(&self) -> bool {
        self.with(|room| room.back.is_some())
    }

    /// Mostra e traz para a frente, nesta seção ou na que estava.
    pub fn open(&self, ctx: &Context, section: Option<Section>) {
        let back = self.with(|room| {
            let back = room.back.take();
            if let Some(back) = &back {
                room.desk.show(back.section);
                back.video.iter().for_each(|video| room.desk.show_video(video.clone()));
            }
            if let Some(section) = section {
                room.desk.show(section);
            }
            if !room.open {
                room.open = true;
                room.hidden_frames = FRAMES_BEFORE_SHOWING;
                #[cfg(windows)]
                rewindeck_win::window::cloak(TITLE, true);
                room.shell.reload();
            }
            back
        });
        if let Some(back) = back {
            let send = |command| ctx.send_viewport_cmd_to(viewport(), command);
            match back.place {
                Some(place) => {
                    send(ViewportCommand::InnerSize(place.size()));
                    send(ViewportCommand::OuterPosition(place.min));
                }
                None => send(ViewportCommand::Maximized(true)),
            }
        }
        for command in [ViewportCommand::Visible(true), ViewportCommand::Minimized(false), ViewportCommand::Focus] {
            ctx.send_viewport_cmd_to(viewport(), command);
        }
        ctx.request_repaint_of(viewport());
    }

    /// O estado do motor mudou.
    pub fn refresh(&self, ctx: &Context) {
        if self.with(|room| room.open) {
            ctx.request_repaint_of(viewport());
        }
    }

    /// Um vídeo novo entrou na pasta.
    pub fn video_saved(&self, ctx: &Context) {
        self.with(|room| room.reload_at = room.open.then(|| Instant::now() + THUMBNAIL_DELAY));
        ctx.request_repaint_after_for(THUMBNAIL_DELAY, viewport());
    }

    /// A página de ajustes que está na tela.
    pub fn page(&self) -> Option<Page> {
        self.with(|room| room.page())
    }

    pub fn is_capturing_hotkey(&self) -> bool {
        self.with(|room| room.open && room.desk.is_capturing_hotkey())
    }

    pub fn hotkey_taken(&self, combo: Combo) {
        self.with(|room| room.desk.hotkey_taken(combo));
    }

    /// Guarda como a janela está, se está aberta: quem fechou o programa de fora foi o instalador, que o abre de novo.
    pub fn remember(&self) {
        self.with(|room| {
            if room.open {
                room.shell.updates.remember(&room.now());
            }
        });
    }

    /// Solta o vídeo aberto e desiste do clipe pela metade.
    pub fn finish(&self) {
        drop(ROOM.take());
    }
}

struct Room {
    desk: Desk,
    shell: ProgramShell,
    commands: Sender<Command>,
    back: Option<Back>,
    /// Onde a janela está. `None`: maximizada.
    place: Option<Rect>,
    open: bool,
    /// Quadros que faltam pintar antes de a janela aparecer.
    hidden_frames: u32,
    focused: bool,
    exported: Export,
    reload_at: Option<Instant>,
    /// O que `App` já sabe: a página e se um atalho está sendo escolhido.
    reported: (Option<Page>, bool),
}

impl Room {
    fn page(&self) -> Option<Page> {
        match self.desk.section() {
            Section::Settings(page) if self.open => Some(page),
            _ => None,
        }
    }

    fn draw(&mut self, ui: &mut Ui, snapshot: &Snapshot, fps: Option<Fps>) {
        let ctx = ui.ctx().clone();
        let (closing, focused) = ui.input(|input| (input.viewport().close_requested(), input.viewport().focused.unwrap_or(true)));
        if closing {
            self.open = false;
            self.desk.leave(&mut self.shell);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        if self.open {
            self.place = ui.input(|input| {
                let window = input.viewport();
                let place = window.outer_rect.zip(window.inner_rect).map(|(outer, inner)| Rect::from_min_size(outer.min, inner.size()));
                place.filter(|_| window.maximized != Some(true))
            });
            self.shell.base.config.clone_from(&snapshot.config);
            self.shell.base.fps = fps;
            self.focus(focused);
            self.follow_files();
            // A busca automática espera um pouco depois da abertura. Quem abriu a aba não precisa esperar.
            if self.desk.section() == Section::Driver && self.shell.driver.state() == DriverState::Idle {
                self.shell.driver.check();
            }
            for request in self.desk.draw(ui, snapshot, &mut self.shell) {
                // A thread do motor vive mais que esta janela.
                let _ = self.commands.send(Change::command(&snapshot.config, request));
            }
            if self.shell.updates.take_asked() {
                self.shell.updates.install(&self.now());
            }
        }
        if self.hidden_frames > 0 {
            self.hidden_frames -= 1;
            #[cfg(windows)]
            if self.hidden_frames == 0 {
                rewindeck_win::window::cloak(TITLE, false);
            }
            ctx.request_repaint();
        }
        let now = (self.page(), self.open && self.desk.is_capturing_hotkey());
        if now != self.reported {
            self.reported = now;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// Como a janela está agora.
    fn now(&self) -> Back {
        Back { section: self.desk.section(), video: self.desk.video().map(Path::to_path_buf), place: self.place }
    }

    fn focus(&mut self, focused: bool) {
        if focused && !self.focused {
            // A pasta pode ter mudado enquanto a pessoa estava em outro programa, e o instalador da NVIDIA pode ter acabado.
            self.shell.reload();
            if matches!(self.shell.driver.state(), DriverState::Installing { .. }) {
                self.shell.driver.check();
            }
        }
        if !focused {
            // Enquanto ela espera uma tecla nenhum atalho vale, e a pessoa foi para outro programa.
            self.desk.stop_capturing();
        }
        self.focused = focused;
    }

    fn follow_files(&mut self) {
        let exported = self.shell.maker.state();
        let made = matches!(exported, Export::Done(_)) && exported != self.exported;
        self.exported = exported;
        if made || self.reload_at.is_some_and(|at| at <= Instant::now()) {
            self.reload_at = None;
            self.shell.reload();
        }
        self.shell.base.refresh();
    }
}

/// O que a sobreposição também pede, mais o que só esta janela tem.
struct ProgramShell {
    base: AppShell,
    maker: ClipMaker,
    driver: Box<dyn Driver>,
    journal: LogJournal,
    startup: Box<dyn Startup>,
    updates: Updates,
}

impl Shell for ProgramShell {
    fn library(&self) -> Library<'_> {
        self.base.library()
    }

    fn reload(&mut self) {
        self.base.reload();
    }

    fn open_videos_folder(&mut self) -> Outcome {
        self.base.open_videos_folder()
    }

    fn delete(&mut self, video: &Path) -> Outcome {
        self.base.delete(video)
    }

    fn folder(&self, folder: Folder) -> PathBuf {
        self.base.folder(folder)
    }

    fn choose_folder(&mut self, folder: Folder) -> Option<PathBuf> {
        self.base.choose_folder(folder)
    }

    fn player(&mut self) -> &mut dyn Player {
        self.base.player()
    }

    fn fps(&self) -> Option<Fps> {
        self.base.fps()
    }

    fn turn_on_nvfbc(&mut self) -> Outcome {
        self.base.turn_on_nvfbc()
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.base.monitors()
    }

    fn backdrop(&self) -> Option<TextureId> {
        self.base.backdrop()
    }
}

impl DeskShell for ProgramShell {
    fn rename(&mut self, file: &Path, name: &str) -> Result<PathBuf, String> {
        self.base.rename(file, name)
    }

    fn exporter(&mut self) -> &mut dyn Exporter {
        &mut self.maker
    }

    fn driver(&mut self) -> &mut dyn Driver {
        self.driver.as_mut()
    }

    fn journal(&mut self) -> &mut dyn Journal {
        &mut self.journal
    }

    fn startup(&mut self) -> &mut dyn Startup {
        self.startup.as_mut()
    }

    fn updates(&mut self) -> &mut dyn rewindeck_ui::Updates {
        &mut self.updates
    }
}
