//! A sobreposição: qual tela está aberta, o foco e a passagem de cliques a pedidos.

mod gallery;
mod menu;
mod options;
mod settings;
mod textures;

use egui::{Align2, Key, Rect, Ui, UiBuilder, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    contract::{Backdrop, Config, Request, Snapshot},
    hotkeys::Combo,
};

use crate::{
    badges::Badge,
    draft::Draft,
    hotkey_entry::{self, HotkeyEntry},
    icons,
    kit::{Kit, State, Weight},
    nvfbc_entry::NvFbcEntry,
    shell::Shell,
    theme::{self, bold},
};
use gallery::Gallery;
pub(crate) use gallery::explain;
pub(crate) use options::{LINES, PERCENT, fps_source, lock_reason, preset, resolution_key, resolution_name};
pub(crate) use settings::verdict;
pub(crate) use textures::Textures;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Menu,
    Settings,
    Monitor,
    Indicators,
    Hotkeys,
    Recording,
    Audio,
    Folders,
    Diagnostics,
    Preferences,
    Gallery,
}

impl Page {
    pub const ALL: [Self; 11] = [
        Self::Menu,
        Self::Settings,
        Self::Monitor,
        Self::Indicators,
        Self::Hotkeys,
        Self::Recording,
        Self::Audio,
        Self::Folders,
        Self::Diagnostics,
        Self::Preferences,
        Self::Gallery,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Settings => "settings",
            Self::Monitor => "monitor",
            Self::Indicators => "indicators",
            Self::Hotkeys => "hotkeys",
            Self::Recording => "recording",
            Self::Audio => "audio",
            Self::Folders => "folders",
            Self::Diagnostics => "diagnostics",
            Self::Preferences => "preferences",
            Self::Gallery => "gallery",
        }
    }

    /// Controle que recebe o foco quando a tela abre.
    fn first(self) -> &'static str {
        match self {
            Self::Menu => "replay",
            Self::Settings => Self::Indicators.key(),
            Self::Diagnostics => "swap",
            _ => "back",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Submenu {
    Replay,
    Record,
}

#[derive(Debug)]
pub struct Screen {
    open: bool,
    visibility: crate::motion::Transition,
    drawn_page: Option<Page>,
    page_since: Option<f64>,
    page: Page,
    /// De onde a tela atual foi aberta, para voltar com o foco no lugar.
    trail: Vec<(Page, &'static str)>,
    focus: Option<String>,
    submenu: Option<Submenu>,
    picking_resolution: bool,
    placing: Badge,
    hotkeys: HotkeyEntry,
    nvfbc: NvFbcEntry,
    gallery: Gallery,
    draft: Draft,
    textures: Textures,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            open: true,
            visibility: crate::motion::Transition::default(),
            drawn_page: None,
            page_since: None,
            page: Page::Menu,
            trail: Vec::new(),
            focus: Some(Page::Menu.first().into()),
            submenu: None,
            picking_resolution: false,
            placing: Badge::Status,
            hotkeys: HotkeyEntry::default(),
            nvfbc: NvFbcEntry::default(),
            gallery: Gallery::default(),
            draft: Draft::default(),
            textures: Textures::default(),
        }
    }
}

/// O que uma tela lê e escreve enquanto se desenha.
struct Turn<'a> {
    snapshot: &'a Snapshot,
    /// Ajustes em vigor. Mudar aqui vira pedido no fim do quadro.
    config: Config,
    requests: Vec<Request>,
    shell: &'a mut dyn Shell,
}

impl Turn<'_> {
    fn running(&self) -> bool {
        self.snapshot.replay.is_some() || self.snapshot.recording.is_some()
    }
}

impl Screen {
    /// Abre no menu, esteja onde estiver, preservando a transição em andamento.
    pub fn open(&mut self) {
        // Desiste do atalho que esperava, mas guarda os que o Windows recusou.
        self.hotkeys.cancel();
        let (hotkeys, textures) = (std::mem::take(&mut self.hotkeys), std::mem::take(&mut self.textures));
        let (visibility, draft) = (std::mem::take(&mut self.visibility), std::mem::take(&mut self.draft));
        *self = Self { hotkeys, textures, visibility, draft, ..Self::default() };
    }

    /// Continue chamando `draw` pelo menos uma vez: é ali que o tocador solta o arquivo.
    pub fn close(&mut self) {
        self.open = false;
        // A janela nativa pode começar escondida, antes de seu primeiro `draw`.
        self.visibility.initialize(0.0);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// A janela continua visível durante a animação de fechamento.
    pub fn is_visible(&self) -> bool {
        self.open || self.visibility.value() > 0.0
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// Vai direto a uma tela, como o menu faria.
    pub fn show(&mut self, page: Page) {
        self.open();
        if page != Page::Menu {
            self.go(page, page.key());
        }
    }

    /// Verdadeiro enquanto a tela de atalhos espera uma combinação: os atalhos globais precisam ficar desligados.
    pub fn is_capturing_hotkey(&self) -> bool {
        self.open && self.hotkeys.is_waiting()
    }

    /// Atalho que o sistema recusou. A tela de atalhos marca a linha dele.
    pub fn hotkey_taken(&mut self, combo: Combo) {
        self.hotkeys.reject(combo);
    }

    /// Desenha a tela aberta e devolve o que o motor precisa fazer.
    ///
    /// `SwitchMethod` e `Mic` também mudam o `Config`: quem guarda os ajustes em disco grava nos três casos, com `Apply`.
    pub fn draw(&mut self, ui: &mut Ui, snapshot: &Snapshot, shell: &mut dyn Shell) -> Vec<Request> {
        let now = ui.input(|input| input.time);
        let reduced = snapshot.config.look.reduce_motion;
        crate::motion::set_reduced(ui.ctx(), reduced);
        let target = if self.open { 1.0 } else { 0.0 };
        let opacity = self.visibility.sample(target, now, crate::motion::FADE, reduced);
        if opacity != target {
            ui.ctx().request_repaint();
        }
        if !self.open && opacity <= 0.0 {
            self.leave_gallery(shell);
            return Vec::new();
        }
        let config = self.draft.current(snapshot);
        if self.open && ui.input(|input| input.key_pressed(Key::Escape)) {
            self.escape();
        }

        let page = self.page;
        if self.drawn_page != Some(page) {
            if self.drawn_page.is_some() {
                self.page_since = Some(now);
            }
            self.drawn_page = Some(page);
        }
        let page_opacity = if reduced {
            1.0
        } else {
            self.page_since.map_or(1.0, |since| crate::motion::ease_in_out(((now - since) as f32 / crate::motion::FADE).clamp(0.0, 1.0)))
        };
        if page_opacity < 1.0 {
            ui.ctx().request_repaint();
        }
        let mut overlay_ui = ui.new_child(UiBuilder::new());
        overlay_ui.multiply_opacity(opacity);
        if !self.open {
            overlay_ui.disable();
        }
        let mut focus = self.focus.take();
        let mut turn = Turn { snapshot, config: config.clone(), requests: Vec::new(), shell };
        let mut kit = Kit { ui: &mut overlay_ui, language: config.look.language, page: page.key(), focus: &mut focus };
        backdrop(&kit, &config, turn.shell);
        self.bar(&mut kit);
        let mut page_ui = kit.ui.new_child(UiBuilder::new());
        page_ui.multiply_opacity(page_opacity);
        let mut kit = kit.over(&mut page_ui);
        match page {
            Page::Menu => self.menu(&mut kit, &mut turn),
            Page::Settings => self.settings(&mut kit),
            Page::Monitor => self.monitor_choice(&mut kit, &mut turn),
            Page::Indicators => self.indicators(&mut kit, &mut turn),
            Page::Hotkeys => self.hotkeys(&mut kit, &mut turn),
            Page::Recording => self.recording(&mut kit, &mut turn),
            Page::Audio => self.audio(&mut kit, &mut turn),
            Page::Folders => self.folders(&mut kit, &mut turn),
            Page::Diagnostics => self.diagnostics(&mut kit, &mut turn),
            Page::Preferences => self.preferences(&mut kit, &mut turn),
            Page::Gallery => self.gallery(&mut kit, &mut turn),
        }

        let Turn { config: wanted, mut requests, shell, .. } = turn;
        requests.extend(self.draft.settle(snapshot, &config, wanted));
        if self.page != Page::Gallery {
            self.leave_gallery(shell);
        }
        if self.page != page || !requests.is_empty() || self.focus.is_some() || !self.open {
            ui.ctx().request_repaint();
        }
        requests
    }

    /// `opener` é o controle que volta a ter o foco no retorno.
    fn go(&mut self, page: Page, opener: &'static str) {
        self.trail.push((self.page, opener));
        self.page = page;
        self.focus = Some(page.first().into());
        self.submenu = None;
    }

    fn back(&mut self) {
        let Some((page, opener)) = self.trail.pop() else { return self.open = false };
        self.page = page;
        self.focus = Some(opener.into());
        self.hotkeys.forget_problem();
    }

    /// Esc fecha o que está mais por cima.
    fn escape(&mut self) {
        if let Some(action) = self.hotkeys.cancel() {
            self.focus = Some(hotkey_entry::key_of(action).into());
        } else if self.picking_resolution {
            self.picking_resolution = false;
            self.focus = Some("resolution".into());
        } else if self.nvfbc.cancel() {
            self.focus = Some("nvfbc on".into());
        } else if self.gallery.cancel() {
            self.focus = Some("delete".into());
        } else if let Some(submenu) = self.submenu.take() {
            self.focus = Some(menu::opener(submenu).into());
        } else {
            self.back();
        }
    }

    fn bar(&mut self, kit: &mut Kit) {
        let window = kit.ui.ctx().content_rect();
        kit.fill(Rect::from_min_size(window.min, vec2(window.width(), 80.0)), theme::BAR);
        let symbol = Rect::from_min_size(window.min + vec2(8.0, 8.0), vec2(64.0, 64.0));
        icons::symbol(kit.ui.painter(), symbol, theme::BUTTON, theme::ACCENT);
        kit.text(kit.rect(760.0, 16.0, 400.0, 48.0), Align2::CENTER_CENTER, "Rewindeck", bold(32.0), theme::TEXT);
        // Com um diálogo por cima, o fechar da barra não pode furar a fila.
        let covered = self.gallery.is_asking();
        let (page, name) = (kit.page, kit.t("Fechar", "Close"));
        let rect = Rect::from_center_size(pos2(window.right() - 40.0, window.top() + 40.0), vec2(38.0, 38.0));
        kit.page = "bar";
        kit.locked(covered, |kit| {
            let response = kit.control("close", name, rect, Role::Button, State::default());
            let color = if response.hovered() { theme::ACCENT } else { theme::TEXT };
            icons::cross(kit.ui.painter(), rect.center(), 10.0, color);
            kit.ring(&response);
            if response.clicked() {
                self.open = false;
            }
        });
        kit.page = page;
    }

    /// Voltar na coluna da direita, na posição `slot`.
    fn back_button(&mut self, kit: &mut Kit, slot: u8) {
        if kit.side_button(slot, "back", kit.t("Voltar", "Back"), Weight::Common).clicked() {
            self.back();
        }
    }
}

fn backdrop(kit: &Kit, config: &Config, shell: &dyn Shell) {
    let window = kit.ui.ctx().content_rect();
    if config.look.backdrop == Backdrop::Frame {
        // Sem quadro nenhum ainda, o fundo é preto: transparente é justamente o que falhou neste computador.
        kit.fill(window, theme::SELECTED);
        if let Some(texture) = shell.backdrop() {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            kit.ui.painter().image(texture, window, whole, egui::Color32::WHITE);
        }
    }
    kit.fill(window, theme::SCRIM);
}
