//! As janelas: a sobreposição, que é a principal e nasce escondida, os dois indicadores e o aviso.
//!
//! `logic` roda sempre, e é quem mostra e esconde. `ui` só desenha.

use std::{
    cell::Cell,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc::Receiver},
    time::{Duration, Instant},
};

use eframe::{
    Frame,
    egui::{
        self, Color32, Context, Event, Rect, TextureHandle, TextureOptions, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
        Visuals, pos2, vec2,
    },
};
use rewindeck_core::{
    contract::{Backdrop, Method, MethodChoice, Notice, Snapshot},
    hotkeys::{Action, Hotkeys},
};
use rewindeck_ui::{
    BADGE, Badge, Fps, FpsSource, NoticeLayout, Notices, Page, Screen, Section, Shell, TOAST, Toast, ToastClick, badges, combo, draw_badge,
    scene, theme,
};
use tray_icon::TrayIcon;

use crate::{
    bridge::{Bridge, Command, Update},
    change::Change,
    desk::{DeskWindow, FRAMES_BEFORE_SHOWING},
    film::Film,
    hotkeys::Registry,
    notice_demo::NoticeDemo,
    rescue::Rescue,
    shell::AppShell,
};

/// Não aparece em lugar nenhum: a sobreposição não tem barra nem botão na barra de tarefas.
/// O instalador acha o programa aberto por este título, e o fecha.
pub const TITLE: &str = "Rewindeck, sobreposição";
/// Os indicadores, o aviso e a notícia de driver novo, na ordem de `App::placed`.
const SMALL: [(&str, Vec2); 4] = [
    ("Rewindeck, estado", BADGE),
    ("Rewindeck, FPS", BADGE),
    ("Rewindeck, aviso", NoticeLayout::Small.window_size()),
    ("Rewindeck, driver", TOAST),
];
/// Entre a notícia de driver e a barra de tarefas.
const TOAST_MARGIN: f32 = 12.0;

/// Quadros do `--smoke`.
pub const SMOKE_FRAMES: u32 = 60;
const SMOKE_LIMIT: Duration = Duration::from_secs(20);

/// O que chega de fora da janela: atalho global e bandeja.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Act(Action),
    Open,
    Quit,
}

/// Quadros por segundo do programa da frente, quando o Windows conta.
pub type Counter = Box<dyn FnMut() -> Option<u32>>;

/// A versão de um driver que acabou de sair, uma vez só cada uma.
pub type News = Box<dyn FnMut() -> Option<String>>;

/// O que as janelas pequenas desenham. Elas pintam sozinhas, no ritmo delas, com a principal escondida.
#[derive(Default)]
struct View {
    snapshot: Snapshot,
    fps: Option<Fps>,
    notices: Notices,
    /// Há aviso na tela ou na fila.
    noticing: bool,
    /// Quadros que faltam pintar antes de cada janela pequena aparecer: sem isso ela pisca em branco.
    unseen: [u32; 4],
    toast: Toast,
    toast_click: Option<ToastClick>,
}

/// O que `main` monta.
pub struct Parts {
    pub bridge: Bridge,
    pub shell: AppShell,
    pub desk: DeskWindow,
    pub news: News,
    pub registry: Option<Registry>,
    /// Largado, o ícone some.
    pub _tray: Option<TrayIcon>,
    pub wishes: Receiver<Wish>,
    pub rescue: Rescue,
    pub counter: Option<Counter>,
    /// A demonstração desenha a cena, os indicadores e os avisos numa janela só, como se ela fosse o monitor.
    pub staged: bool,
    pub notice_demo: bool,
    /// Nada da tela de verdade é gravado, e não há atalho nem bandeja.
    pub demo: bool,
    /// O automático começa pelo NvFBC.
    pub nvidia: bool,
    pub film: Option<Film>,
    /// `--smoke`: quadros que faltam para sair.
    pub frames_left: Option<u32>,
    /// Por que o programa saiu, se não foi porque a pessoa quis.
    pub failure: Arc<Mutex<Option<String>>>,
}

pub struct App {
    parts: Parts,
    screen: Screen,
    snapshot: Snapshot,
    view: Arc<Mutex<View>>,
    seen: Vec<Notice>,
    page: Page,
    watching: bool,
    /// O último estado pedido para a janela principal.
    shown: Option<bool>,
    placed: [Option<Rect>; 4],
    /// Pedido para mostrar a janela do programa, em alguma seção ou na que estava.
    wanted_desk: Option<Option<Section>>,
    /// Canto e tamanho do monitor em pixels, e pixels por ponto, com que as janelas foram postas no lugar.
    corner: (i32, i32),
    monitor: Vec2,
    scale: f32,
    /// A escala que o Windows dá ao monitor.
    native: f32,
    /// Quadros que faltam para recortar de novo a sobreposição, que mudou de tamanho aberta.
    recut: u8,
    counted_at: Instant,
    /// Quem pediu para sair foi o programa ou a pessoa, e não o instalador.
    leaving: Cell<bool>,
    started: Instant,
    game: Option<TextureHandle>,
    notice_demo: Option<NoticeDemo>,
    /// As janelas já estão sem borda.
    #[cfg(windows)]
    prepared: bool,
    /// O que foi pedido por último ao Windows: as janelas ficam fora da captura.
    #[cfg(windows)]
    excluded: bool,
}

impl App {
    pub fn new(parts: Parts) -> Self {
        let snapshot = Snapshot { config: parts.shell.config.clone(), ..Default::default() };
        let mut screen = Screen::default();
        // Ela só abre quando chamada, e um aviso diz com que tecla. O `--smoke` a quer aberta.
        if parts.frames_left.is_none() {
            screen.close();
        }
        // Sem atalho nem bandeja, a demonstração não teria por onde abrir a janela. E quem se atualizou volta como estava.
        let wanted_desk = (parts.demo || parts.desk.comes_back()).then_some(None);
        let started = snapshot.config.hotkeys.get(&Action::Overlay).map(|combo| Notice::Started { combo: combo.clone() });
        let notice_demo = parts.notice_demo.then(NoticeDemo::default);
        let mut app = Self {
            parts,
            screen,
            snapshot,
            view: Arc::default(),
            seen: Vec::new(),
            page: Page::Menu,
            watching: false,
            shown: None,
            placed: [None; 4],
            wanted_desk,
            corner: (0, 0),
            monitor: Vec2::ZERO,
            recut: 0,
            scale: 0.0,
            native: 0.0,
            counted_at: Instant::now(),
            leaving: Cell::new(false),
            started: Instant::now(),
            game: None,
            notice_demo,
            #[cfg(windows)]
            prepared: false,
            #[cfg(windows)]
            excluded: false,
        };
        started.into_iter().for_each(|notice| app.notify(notice));
        app
    }

    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Overlay if self.screen.is_open() => self.screen.close(),
            Action::Overlay => self.screen.open(),
            action => self.parts.bridge.send(Command::Toggle(action)),
        }
    }

    fn notify(&mut self, notice: Notice) {
        crate::log::record(&notice);
        self.seen.push(notice.clone());
        let mut view = self.view();
        view.notices.push_flip(notice);
        view.noticing = true;
    }

    fn receive(&mut self, ctx: &Context) {
        let Update { snapshot, notices, backdrop, capture_fps } = self.parts.bridge.take();
        for notice in notices {
            if matches!(notice, Notice::RecordingSaved { .. } | Notice::ReplaySaved { .. }) {
                self.parts.desk.video_saved(ctx);
                if self.page == Page::Gallery {
                    self.parts.shell.reload();
                }
            }
            self.notify(notice);
        }
        self.parts.shell.show_backdrop(backdrop);
        self.parts.shell.refresh();
        self.parts.shell.config.clone_from(&snapshot.config);
        let counts = snapshot.config.indicators.fps.is_some() || self.shows(Page::Indicators);
        if counts && self.counted_at.elapsed() >= Duration::from_secs(1) {
            self.counted_at = Instant::now();
            let events = self.parts.counter.as_mut().and_then(|counter| counter()).map(|value| Fps { value, source: FpsSource::Events });
            self.parts.shell.fps = events.or(capture_fps.map(|value| Fps { value, source: FpsSource::Capture }));
        }
        if counts {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        self.snapshot = snapshot;
        let (snapshot, fps) = (self.snapshot.clone(), self.parts.shell.fps);
        let mut view = self.view();
        let changed = (&view.snapshot, view.fps) != (&snapshot, fps);
        (view.snapshot, view.fps) = (snapshot, fps);
        drop(view);
        if changed {
            self.parts.desk.refresh(ctx);
        }
    }

    /// Se esta página está aberta, na sobreposição ou na janela.
    fn shows(&self, page: Page) -> bool {
        self.screen.is_open() && self.page == page || self.parts.desk.page() == Some(page)
    }

    /// Driver novo vira notícia no canto, e clicar nela abre a aba dele.
    fn follow_news(&mut self) {
        if let Some(version) = (self.parts.news)() {
            self.view().toast.push(version);
        }
        let click = self.view().toast_click.take();
        if click == Some(ToastClick::Open) {
            self.wanted_desk = Some(Some(Section::Driver));
        }
    }

    /// Enquanto a tela de atalhos espera uma combinação, nenhum vale: o que a pessoa aperta é para ela.
    fn sync_hotkeys(&mut self) {
        let Some(registry) = &mut self.parts.registry else { return };
        let none = Hotkeys::new();
        let capturing = self.screen.is_capturing_hotkey() || self.parts.desk.is_capturing_hotkey();
        let refused = registry.sync(if capturing { &none } else { &self.snapshot.config.hotkeys });
        if refused.is_empty() {
            return;
        }
        for combo in refused {
            self.screen.hotkey_taken(combo.clone());
            self.parts.desk.hotkey_taken(combo.clone());
            self.notify(Notice::HotkeyTaken { combo });
        }
        #[cfg(windows)]
        if rewindeck_win::device::is_running(&["NVIDIA App.exe", "NVIDIA Overlay.exe", "NVIDIA Share.exe"]) {
            self.notify(Notice::NvidiaAppOpen);
        }
    }

    /// O NvFBC se recusa a capturar enquanto houver na tela uma janela fora da captura, mesmo que seja nossa.
    fn uses_nvfbc(&self) -> bool {
        match self.snapshot.config.capture.choice {
            MethodChoice::Fixed(method) => method == Method::NvFbc,
            // Também quando a reserva está no lugar dele: uma janela nossa fora da captura não o deixaria voltar.
            MethodChoice::Auto => self.parts.nvidia,
        }
    }

    /// Se a tela de verdade está sendo capturada agora, para gravar ou para mostrar na sobreposição.
    fn is_captured(&self) -> bool {
        !self.parts.demo && (self.watching || self.snapshot.replay.is_some() || self.snapshot.recording.is_some())
    }

    /// Mostra e esconde a principal, e leva os indicadores e o aviso ao lugar deles.
    fn arrange(&mut self, ctx: &Context) {
        let open = self.screen.is_visible();
        if self.shown != Some(open) {
            // Nascer escondida não é notícia.
            if open || self.shown.is_some() {
                tracing::info!("sobreposição {}", if open { "aberta" } else { "fechada" });
            }
            self.shown = Some(open);
            #[cfg(windows)]
            if open {
                rewindeck_win::window::keep_background_alive(TITLE);
            }
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(open));
            if open {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        if self.recut > 0 {
            self.recut -= 1;
            #[cfg(windows)]
            if self.recut == 0 && open {
                rewindeck_win::window::keep_background_alive(TITLE);
            }
            ctx.request_repaint();
        }
        if self.monitor == Vec2::ZERO {
            return;
        }
        #[cfg(windows)]
        {
            let titles = [TITLE, SMALL[0].0, SMALL[1].0, SMALL[2].0, SMALL[3].0];
            if !self.prepared {
                self.prepared = rewindeck_win::window::prepare(&titles) && rewindeck_win::window::limit_size(crate::desk::TITLE);
                if !self.prepared {
                    ctx.request_repaint();
                    return;
                }
                // Escondida e sem nunca ter pintado, uma janela ainda pode deixar um retângulo branco na tela: basta mudar a
                // captura dela. Por isso escondida é também fora da vista.
                (0..SMALL.len()).for_each(|index| cloak_small(index, true));
            }
            // Só enquanto entrariam no vídeo: fora da captura, elas também somem do print que a pessoa tira.
            let excluded = self.is_captured() && !self.uses_nvfbc();
            if self.excluded != excluded {
                self.excluded = excluded;
                rewindeck_win::window::exclude_from_capture(&titles, excluded);
            }
        }
        if let Some(section) = self.wanted_desk.take() {
            // A sobreposição ficaria por cima dela.
            self.screen.close();
            self.parts.desk.open(ctx, section);
        }
        let screen = Rect::from_min_size(pos2(0.0, 0.0), self.monitor / self.scale);
        let shown = badges(screen, &self.snapshot);
        let badge = |wanted: Badge| shown.iter().find(|(badge, _)| *badge == wanted).map(|(_, rect)| *rect);
        let (notice, toast) = {
            let view = self.view();
            (view.noticing.then(|| view.notices.layout().viewport(screen)), view.toast.is_active())
        };
        // Ela já no lugar fica onde está: a pergunta ao Windows é uma por notícia.
        let toast = toast.then(|| {
            self.placed[3].filter(|place| *place != Rect::NOTHING).unwrap_or_else(|| toast_place(screen, self.corner, self.scale))
        });
        let wanted = [badge(Badge::Status), badge(Badge::Fps), notice, toast];
        for (index, place) in wanted.into_iter().enumerate() {
            if place.is_some() {
                ctx.request_repaint_of(small_id(index));
            }
            if self.placed[index] != place {
                if self.placed[index].is_none() || place.is_none() {
                    self.view().unseen[index] = if place.is_some() { FRAMES_BEFORE_SHOWING } else { 0 };
                    cloak_small(index, true);
                }
                place_small(ctx, index, place, self.corner);
            }
            self.placed[index] = place;
        }
    }

    /// A janela principal cobre o monitor menos uma linha: do tamanho exato, o Windows a trataria como tela cheia e
    /// tiraria o jogo do caminho rápido.
    fn cover_monitor(&mut self, ctx: &Context) {
        // No meio de uma troca pode não haver monitor nenhum.
        let Some((corner, monitor)) = self.parts.shell.monitor().filter(|(_, monitor)| monitor.min_elem() > 1.0) else { return };
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        // O principal pode passar a ser outro do mesmo tamanho: canto e medida não mudam, e a janela fica no antigo.
        if (corner, monitor, native) == (self.corner, self.monitor, self.native) && !self.parts.shell.is_away_from(corner) {
            return;
        }
        let window = monitor - vec2(0.0, 1.0);
        let scale = theme::scale(window);
        if (ctx.pixels_per_point() / scale - 1.0).abs() > 0.001 {
            // Ela só vale no quadro que vem, e as medidas de agora sairiam na escala velha.
            ctx.set_zoom_factor(scale / native);
            return ctx.request_repaint();
        }
        if monitor != self.monitor {
            #[cfg(windows)]
            rewindeck_win::window::cover((monitor.x as u32, monitor.y as u32));
            self.recut = 3;
        }
        (self.corner, self.monitor, self.scale, self.native) = (corner, monitor, scale, native);
        // O pedido volta a pixels pela escala em uso, que pode diferir desta em um milésimo: longe do zero, dois pixels.
        let points = ctx.pixels_per_point();
        let origin = pos2(corner.0 as f32, corner.1 as f32) / points;
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::OuterPosition(origin));
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::InnerSize(window / scale));
        for (index, (_, size)) in SMALL.iter().enumerate() {
            ctx.send_viewport_cmd_to(small_id(index), ViewportCommand::InnerSize(*size));
        }
        self.parts.desk.fit(ctx, Rect::from_min_size(origin, monitor / points));
        // Quem está na tela volta para o lugar, que é outro na medida nova.
        self.placed = self.placed.map(|place| place.map(|_| Rect::NOTHING));
    }

    /// Elas existem desde o começo, escondidas: criar uma janela no meio do jogo pode tirar o foco dele.
    fn declare_small_windows(&self, ctx: &Context) {
        for (index, (title, size)) in SMALL.into_iter().enumerate() {
            let window = ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(size)
                .with_visible(false)
                .with_active(false)
                .with_decorations(false)
                // O aviso e a notícia deslizam sobre uma área vazia; só eles precisam de transparência.
                .with_transparent(index >= 2)
                .with_resizable(false)
                .with_taskbar(false)
                .with_always_on_top()
                // A notícia é para clicar.
                .with_mouse_passthrough(index != 3);
            let view = self.view.clone();
            ctx.show_viewport_deferred(small_id(index), window, move |ui, _| {
                let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                draw_small(ui, index, Rect::from_min_size(pos2(0.0, 0.0), size), &mut view);
            });
        }
        let view = self.view.clone();
        self.parts.desk.declare(ctx, move || {
            let view = view.lock().unwrap_or_else(PoisonError::into_inner);
            (view.snapshot.clone(), view.fps)
        });
    }

    /// O jogo da demonstração, com os indicadores e o aviso por cima.
    fn draw_stage(&mut self, ui: &mut Ui) {
        let image = scene::draw([640, 360], self.started.elapsed().as_secs_f64());
        let game = self.game.get_or_insert_with(|| ui.ctx().load_texture("game", image.clone(), TextureOptions::LINEAR));
        game.set(image, TextureOptions::LINEAR);
        let window = ui.ctx().content_rect();
        ui.painter().image(game.id(), window, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let mut view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
        for (badge, rect) in badges(window, &self.snapshot) {
            draw_small(ui, usize::from(badge == Badge::Fps), rect, &mut view);
        }
        if !self.parts.notice_demo {
            let look = view.snapshot.config.look.clone();
            view.notices.prepare(ui, &look);
            let notice = view.notices.layout().viewport(window);
            draw_small(ui, 2, notice, &mut view);
        }
    }

    /// Sem atalho global, a janela da demonstração atende as mesmas combinações.
    fn stage_hotkeys(&mut self, ui: &Ui) {
        if self.screen.is_capturing_hotkey() {
            return;
        }
        let pressed: Vec<_> = ui.input(|input| {
            let keys = input.events.iter().filter_map(|event| match event {
                Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } => {
                    combo(physical_key.unwrap_or(*key), *modifiers)
                }
                _ => None,
            });
            keys.collect()
        });
        let hotkeys = &self.snapshot.config.hotkeys;
        let actions: Vec<_> =
            pressed.iter().filter_map(|combo| hotkeys.iter().find(|(_, used)| *used == combo)).map(|(action, _)| *action).collect();
        actions.into_iter().for_each(|action| self.act(action));
    }

    fn stop(&self, ctx: &Context, failure: Option<String>) {
        self.leaving.set(true);
        *self.parts.failure.lock().unwrap_or_else(PoisonError::into_inner) = failure;
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    }

    /// Sai depois dos quadros pedidos e de todas as janelas terem aparecido.
    fn smoke(&mut self, ctx: &Context) {
        let Some(left) = &mut self.parts.frames_left else { return };
        *left = left.saturating_sub(1);
        let done = *left == 0;
        // Metade com a sobreposição aberta, e metade só com as pequenas, que é como o programa passa o dia.
        if *left == SMOKE_FRAMES / 2 {
            self.screen.close();
        }
        let places: [_; 3] = std::array::from_fn(|index| ctx.input_for(small_id(index), |input| input.viewport().inner_rect));
        let near = |(place, wanted): (&Option<Rect>, &Option<Rect>)| {
            // O macOS empurra para baixo da barra de menus a janela que ficaria atrás dela.
            let gap = |(place, wanted): (&Rect, &Rect)| {
                let pushed = if cfg!(windows) { 0.0 } else { (place.min.y - wanted.min.y).max(0.0) };
                (place.min - wanted.min - vec2(0.0, pushed)).length().max((place.max - wanted.max - vec2(0.0, pushed)).length())
            };
            place.as_ref().zip(wanted.as_ref()).is_some_and(|pair| gap(pair) < 2.0)
        };
        // A notícia de driver não faz parte: ela vai embora sozinha.
        #[cfg(windows)]
        let hidden = SMALL.iter().zip(&self.placed).all(|((title, _), place)| place.is_some() || rewindeck_win::window::is_cloaked(title));
        #[cfg(not(windows))]
        let hidden = true;
        if done && hidden && places.iter().zip(&self.placed).all(near) {
            println!("janelas no lugar: {places:?}");
            self.stop(ctx, None);
        } else if self.started.elapsed() > SMOKE_LIMIT {
            let reason = format!(
                "as janelas pequenas estão em {places:?}, e não em {:?}. As escondidas fora da vista: {hidden}. Avisos: {:?}",
                self.placed, self.seen
            );
            self.stop(ctx, Some(reason));
        }
        ctx.request_repaint();
    }

    fn roll_film(&mut self, ctx: &Context) {
        let Some(film) = &mut self.parts.film else { return };
        let page = self.screen.is_open().then_some(self.page);
        match film.advance(ctx, &self.snapshot, page, &self.seen) {
            Ok(false) => ctx.request_repaint(),
            Ok(true) => self.stop(ctx, None),
            Err(reason) => self.stop(ctx, Some(reason)),
        }
    }
}

/// No canto de baixo à direita, acima da barra de tarefas.
#[cfg_attr(not(windows), allow(unused_variables))]
fn toast_place(screen: Rect, monitor: (i32, i32), scale: f32) -> Rect {
    #[cfg(windows)]
    let area = rewindeck_win::window::work_area(monitor).map(|[left, top, right, bottom]| {
        let corner = |x: i32, y: i32| pos2(x as f32 / scale, y as f32 / scale);
        Rect::from_min_max(corner(left, top), corner(right, bottom))
    });
    #[cfg(not(windows))]
    let area = (scale == 0.0).then_some(screen);
    Rect::from_min_size(area.unwrap_or(screen).max - TOAST - Vec2::splat(TOAST_MARGIN), TOAST)
}

fn small_id(index: usize) -> ViewportId {
    ViewportId::from_hash_of(SMALL[index].0)
}

/// `place` é a partir do canto do monitor, que vem em pixels.
#[cfg(windows)]
fn place_small(ctx: &Context, index: usize, place: Option<Rect>, monitor: (i32, i32)) {
    let scale = ctx.pixels_per_point();
    let corner = place.map(|rect| (monitor.0 + (rect.min.x * scale).round() as i32, monitor.1 + (rect.min.y * scale).round() as i32));
    rewindeck_win::window::place(SMALL[index].0, corner);
    if corner.is_some() {
        rewindeck_win::window::clear(SMALL[index].0);
    }
}

#[cfg(not(windows))]
fn place_small(ctx: &Context, index: usize, place: Option<Rect>, _: (i32, i32)) {
    if let Some(rect) = place {
        ctx.send_viewport_cmd_to(small_id(index), ViewportCommand::OuterPosition(rect.min));
    }
    ctx.send_viewport_cmd_to(small_id(index), ViewportCommand::Visible(place.is_some()));
}

fn cloak_small(index: usize, cloaked: bool) {
    #[cfg(windows)]
    rewindeck_win::window::cloak(SMALL[index].0, cloaked);
    #[cfg(not(windows))]
    let _ = (index, cloaked);
}

fn draw_small(ui: &mut Ui, index: usize, rect: Rect, view: &mut View) {
    if view.unseen[index] > 0 {
        view.unseen[index] -= 1;
        if view.unseen[index] == 0 {
            cloak_small(index, false);
        }
        ui.ctx().request_repaint();
    }
    match index {
        0 => draw_badge(ui, rect, Badge::Status, &view.snapshot, view.fps),
        1 => draw_badge(ui, rect, Badge::Fps, &view.snapshot, view.fps),
        3 => {
            if let Some(click) = view.toast.draw(ui, rect, &view.snapshot.config.look) {
                // Quem esconde a janela, e abre a outra, é a principal.
                view.toast_click = Some(click);
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }
        _ => {
            let showing = view.notices.draw(ui, rect, &view.snapshot.config.look);
            if view.noticing && !showing {
                // Quem esconde a janela é a principal.
                view.noticing = false;
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut egui::RawInput) {
        if let Some(film) = &mut self.parts.film {
            film.type_into(input);
        }
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut Frame) {
        self.receive(ctx);
        while let Ok(wish) = self.parts.wishes.try_recv() {
            match wish {
                Wish::Act(action) => self.act(action),
                Wish::Open => self.wanted_desk = Some(None),
                Wish::Quit => self.stop(ctx, None),
            }
        }
        self.follow_news();
        self.sync_hotkeys();
        // Com o NvFBC o quadro teria a própria sobreposição, e ela se repetiria dentro dela mesma.
        let frame = self.snapshot.config.look.backdrop == Backdrop::Frame && !self.uses_nvfbc();
        let watch = self.screen.is_open() && frame || self.shows(Page::Diagnostics);
        if watch != self.watching {
            self.watching = watch;
            self.parts.bridge.send(Command::Watch(watch));
        }
        if self.parts.rescue.is_lost() {
            return self.stop(ctx, None);
        }
        if !self.parts.staged {
            // Também escondida: os avisos aparecem num monitor novo antes de a sobreposição abrir.
            self.cover_monitor(ctx);
            self.arrange(ctx);
        }
        self.smoke(ctx);
        self.roll_film(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        let ctx = ui.ctx().clone();
        if self.parts.staged {
            theme::fit(&ctx);
            self.draw_stage(ui);
            self.stage_hotkeys(ui);
            ctx.request_repaint();
        } else {
            self.declare_small_windows(&ctx);
        }
        for request in self.screen.draw(ui, &self.snapshot, &mut self.parts.shell) {
            self.parts.bridge.send(Change::command(&self.snapshot.config, request));
        }
        if let Some(demo) = &mut self.notice_demo
            && demo.draw(ui, self.screen.is_open())
        {
            if self.screen.is_open() {
                self.screen.close();
            } else {
                self.screen.open();
            }
        }
        let page = if self.screen.is_open() { self.screen.page() } else { Page::Menu };
        if page != self.page {
            self.page = page;
            if page == Page::Gallery {
                self.parts.shell.reload();
            }
            ctx.request_repaint();
        }
        if self.shown.is_some_and(|shown| shown != self.screen.is_visible()) {
            ctx.request_repaint();
        }
    }

    /// Só sai depois de a gravação estar inteira no disco.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.parts.demo && !self.leaving.get() {
            tracing::info!("fechado de fora");
            self.parts.desk.remember();
        }
        self.parts.desk.finish();
        self.parts.bridge.finish();
    }
}
