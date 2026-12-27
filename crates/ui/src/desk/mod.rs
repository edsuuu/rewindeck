//! A janela do programa: menu ao lado, galeria com editor, driver da NVIDIA e ajustes.

mod driver;
mod editor;
mod gallery;
mod logs;
mod pieces;
mod settings;
mod sheet;

use std::path::{Path, PathBuf};

use egui::{Align2, Id, Rect, Ui, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    contract::{Request, Snapshot},
    hotkeys::Combo,
};

use crate::{
    icons,
    kit::{Kit, State},
    screen::Page,
    shell::{DeskShell, DriverState, Export, UpdateState},
    theme::{self, bold, regular},
};
use driver::DriverPage;
use gallery::Gallery;
use logs::LogsPage;
use settings::Settings;

const SIDEBAR: f32 = 220.0;
const MARGIN: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Gallery,
    Driver,
    /// O assunto de uma das páginas de ajuste.
    Settings(Page),
    Logs,
}

impl Section {
    const SETTINGS: [Page; 8] =
        [Page::Monitor, Page::Recording, Page::Audio, Page::Hotkeys, Page::Indicators, Page::Folders, Page::Preferences, Page::Diagnostics];

    /// Para guardar em arquivo e achar de novo com [`Self::named`].
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    pub fn named(name: &str) -> Option<Self> {
        let mut all = [Self::Gallery, Self::Driver, Self::Logs].into_iter().chain(Self::SETTINGS.map(Self::Settings));
        all.find(|section| section.name() == name)
    }
}

#[derive(Debug, Default)]
pub struct Desk {
    section: Section,
    gallery: Gallery,
    driver: DriverPage,
    settings: Settings,
    logs: LogsPage,
    focus: Option<String>,
    /// O controle que ganhou o foco por estar embaixo do mouse. O contorno sai com ele.
    touched: Option<Id>,
}

impl Desk {
    /// Menor janela em que tudo cabe.
    pub const SMALLEST: egui::Vec2 = vec2(1240.0, 830.0);
    pub const COMFORTABLE: egui::Vec2 = vec2(1400.0, 860.0);

    pub fn section(&self) -> Section {
        self.section
    }

    /// Troca de seção. O vídeo aberto é solto no próximo `draw`.
    pub fn show(&mut self, section: Section) {
        if self.section != section {
            self.settings.leave();
            self.section = section;
        }
    }

    /// O vídeo aberto no editor.
    pub fn video(&self) -> Option<&Path> {
        self.gallery.video()
    }

    /// Abre este vídeo no editor assim que a pasta terminar de ser lida.
    pub fn show_video(&mut self, video: PathBuf) {
        self.show(Section::Gallery);
        self.gallery.show(video);
    }

    /// Solta o que estiver aberto: arquivo preso no tocador não pode ser apagado, e atalho esperando tecla desliga os outros.
    pub fn leave(&mut self, shell: &mut dyn DeskShell) {
        self.settings.leave();
        self.gallery.leave(shell);
    }

    pub fn is_capturing_hotkey(&self) -> bool {
        self.settings.is_capturing_hotkey()
    }

    /// Desiste do atalho que esperava uma tecla.
    pub fn stop_capturing(&mut self) {
        self.settings.leave();
    }

    pub fn hotkey_taken(&mut self, combo: Combo) {
        self.settings.hotkey_taken(combo);
    }

    /// Desenha a janela inteira e devolve o que o motor precisa fazer.
    pub fn draw(&mut self, ui: &mut Ui, snapshot: &Snapshot, shell: &mut dyn DeskShell) -> Vec<Request> {
        crate::motion::set_reduced(ui.ctx(), snapshot.config.look.reduce_motion);
        let window = ui.ctx().content_rect();
        ui.painter().rect_filled(window, 0.0, theme::WINDOW);
        let language = snapshot.config.look.language;
        let mut focus = self.focus.take();
        // Com uma pergunta aberta, o menu ao lado espera a resposta.
        let asking = match self.section {
            Section::Gallery => self.gallery.is_asking(),
            Section::Settings(_) => self.settings.is_asking(),
            _ => false,
        };
        let driver = shell.driver().state();
        let mut kit = Kit { ui, language, page: "desk", focus: &mut focus };
        kit.locked(asking, |kit| self.sidebar(kit, window, &driver, snapshot, shell));

        let content = Rect::from_min_max(pos2(window.left() + SIDEBAR + MARGIN, window.top() + MARGIN), window.max - vec2(MARGIN, MARGIN));
        let mut requests = Vec::new();
        match self.section {
            Section::Gallery => self.gallery.draw(&mut kit, content, shell),
            Section::Driver => self.driver.draw(&mut kit, content, snapshot, shell.driver()),
            Section::Logs => self.logs.draw(&mut kit, content, shell.journal()),
            Section::Settings(page) => requests = self.settings.draw(&mut kit, content, page, snapshot, shell),
        }
        self.focus = focus;
        if self.section != Section::Gallery {
            self.gallery.leave(shell);
        }
        self.follow_mouse(ui.ctx());
        requests
    }

    /// Quem recebeu o foco do mouse o perde quando o mouse sai: senão sobra um contorno verde num item que não é o escolhido.
    /// O foco do teclado, o de um texto e o do atalho que espera uma tecla ficam.
    fn follow_mouse(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|memory| memory.focused()).filter(|_| !ctx.text_edit_focused() && !self.is_capturing_hotkey());
        // `read_response` não serve: no quadro de um clique ele tira o foco de quem não está embaixo do mouse.
        let under = |id: Id| ctx.interaction_snapshot(|now| now.hovered.contains(&id) || now.dragged == Some(id));
        match focused {
            Some(id) if under(id) => self.touched = focused,
            Some(id) if self.touched == focused && ctx.input(|input| input.pointer.is_moving() || !input.pointer.has_pointer()) => {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
                self.touched = None;
                ctx.request_repaint();
            }
            _ => {}
        }
    }

    fn sidebar(&mut self, kit: &mut Kit, window: Rect, driver: &DriverState, snapshot: &Snapshot, shell: &mut dyn DeskShell) {
        let bar = Rect::from_min_size(window.min, vec2(SIDEBAR, window.height()));
        kit.fill(bar, theme::SIDEBAR);
        let symbol = Rect::from_min_size(bar.min + vec2(18.0, 18.0), vec2(36.0, 36.0));
        icons::symbol(kit.ui.painter(), symbol, theme::BUTTON, theme::ACCENT);
        let title = Rect::from_min_size(bar.min + vec2(64.0, 18.0), vec2(148.0, 36.0));
        kit.text(title, Align2::LEFT_CENTER, "Rewindeck", bold(20.0), theme::TEXT);

        self.item(kit, bar, 78.0, Section::Gallery, icons::VIDEO, kit.t("Galeria", "Gallery"), false);
        let news = matches!(driver, DriverState::Available { .. } | DriverState::Ready { .. });
        self.item(kit, bar, 120.0, Section::Driver, icons::CARD, kit.t("Driver NVIDIA", "NVIDIA driver"), news);
        let heading = Rect::from_min_size(bar.min + vec2(18.0, 178.0), vec2(180.0, 24.0));
        kit.text(heading, Align2::LEFT_CENTER, kit.t("Ajustes", "Settings"), regular(12.0), theme::MUTED);
        for (slot, page) in Section::SETTINGS.into_iter().enumerate() {
            let (icon, name) = match page {
                Page::Monitor => (icons::MONITOR, kit.t("Monitor", "Monitor")),
                Page::Audio => (icons::WAVE, kit.t("Áudio", "Audio")),
                Page::Hotkeys => (icons::KEYBOARD, kit.t("Atalhos", "Shortcuts")),
                Page::Indicators => (icons::LAYOUT, kit.t("Indicadores", "Indicators")),
                Page::Folders => (icons::DISK, kit.t("Pastas", "Folders")),
                Page::Preferences => (icons::SLIDERS, kit.t("Preferências", "Preferences")),
                Page::Diagnostics => (icons::WRENCH, kit.t("Diagnóstico", "Diagnostics")),
                _ => (icons::GAUGE, kit.t("Captura de vídeo", "Video capture")),
            };
            self.item(kit, bar, 206.0 + 42.0 * slot as f32, Section::Settings(page), icon, name, false);
        }
        let below = 206.0 + 42.0 * Section::SETTINGS.len() as f32;
        self.item(kit, bar, below, Section::Logs, icons::LIST, kit.t("Logs", "Logs"), false);
        let version = Rect::from_min_size(bar.left_bottom() + vec2(18.0, -40.0), vec2(180.0, 24.0));
        kit.text(version, Align2::LEFT_CENTER, concat!("v", env!("CARGO_PKG_VERSION")), regular(13.0), theme::MUTED);
        update(kit, bar, snapshot, shell);
    }

    #[allow(clippy::too_many_arguments)]
    fn item(&mut self, kit: &mut Kit, bar: Rect, y: f32, section: Section, icon: &str, name: &str, news: bool) {
        let rect = Rect::from_min_size(bar.min + vec2(0.0, y), vec2(SIDEBAR, 42.0));
        let selected = self.section == section;
        let state = State { selected: Some(selected), ..Default::default() };
        let response = kit.control(&format!("section {section:?}"), name, rect, Role::ListBoxOption, state);
        if selected {
            kit.fill(rect, theme::BUTTON);
            kit.fill(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), theme::ACCENT);
        } else {
            let amount = crate::motion::hover(kit.ui, &response, "section-hover");
            kit.fill(rect, theme::BUTTON.gamma_multiply(amount * 0.6));
        }
        kit.icon(rect.min + vec2(34.0, 21.0), icon, 22.0, if selected { theme::ACCENT } else { kit.ink() });
        let label = Rect::from_min_max(rect.min + vec2(58.0, 0.0), rect.max - vec2(22.0, 0.0));
        kit.paint(label, Align2::LEFT_CENTER, name, if selected { bold(16.0) } else { regular(16.0) }, kit.ink());
        if news {
            kit.ui.painter().circle_filled(pos2(rect.right() - 14.0, rect.center().y), 4.0, theme::ACCENT);
        }
        kit.ring(&response);
        if response.clicked() {
            self.show(section);
            kit.ui.ctx().request_repaint();
        }
    }
}

/// O aviso de versão nova, em cima do número da versão. Clicar nele atualiza.
fn update(kit: &mut Kit, bar: Rect, snapshot: &Snapshot, shell: &mut dyn DeskShell) {
    let busy = snapshot.recording.is_some();
    let exporting = matches!(shell.exporter().state(), Export::Working(_));
    let updates = shell.updates();
    let failed = updates.has_failed();
    let (version, help, ready) = match updates.state() {
        UpdateState::Nothing => return,
        UpdateState::Found(version) => (version, kit.t("Clique para baixar", "Click to download"), true),
        UpdateState::Downloading(version) => (version, kit.t("Baixando…", "Downloading…"), false),
        UpdateState::Installing(version) => (version, kit.t("Atualizando…", "Updating…"), false),
        UpdateState::Ready(version) if busy => (version, kit.t("Pare a gravação para atualizar", "Stop recording to update"), false),
        UpdateState::Ready(version) if exporting => (version, kit.t("Espere o clipe ficar pronto", "Wait for the clip to finish"), false),
        UpdateState::Ready(version) if failed => (version, kit.t("Não deu certo. Tentar de novo", "It didn't work. Try again"), true),
        UpdateState::Ready(version) => (version, kit.t("Clique para atualizar", "Click to update"), true),
    };
    let name = format!("{} v{version}", kit.t("Atualização nova", "New update"));
    let rect = Rect::from_min_size(bar.left_bottom() - vec2(0.0, 108.0), vec2(SIDEBAR, 60.0));
    kit.locked(!ready, |kit| {
        let response = kit.control("update", &name, rect, Role::Button, State::default());
        let amount = crate::motion::hover(kit.ui, &response, "update-hover");
        kit.fill(rect, theme::BUTTON.gamma_multiply(0.6 + amount * 0.4));
        kit.fill(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), theme::ACCENT);
        let line = |top: f32| Rect::from_min_size(rect.min + vec2(18.0, top), vec2(SIDEBAR - 26.0, 22.0));
        kit.paint(line(9.0), Align2::LEFT_CENTER, &name, bold(14.0), theme::TEXT);
        kit.text(line(30.0), Align2::LEFT_CENTER, help, regular(12.0), if ready { theme::ACCENT } else { theme::MUTED });
        kit.ring(&response);
        if response.clicked() {
            shell.updates().apply();
            kit.ui.ctx().request_repaint();
        }
    });
}
