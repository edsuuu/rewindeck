//! Peças das telas. Todas têm nome acessível, contorno de foco e estado desligado visível.

use egui::{
    Align, Align2, Color32, CursorIcon, EventFilter, FontId, Id, Key, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo,
    accesskit::{Action, Role},
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use rewindeck_core::text::Language;

use crate::{
    icons, text,
    theme::{self, bold, regular},
};

const FOCUS: f32 = 3.0;

pub(crate) struct Kit<'a> {
    pub ui: &'a mut Ui,
    pub language: Language,
    /// Separa os controles de telas diferentes que têm a mesma chave.
    pub page: &'static str,
    /// Chave do controle que recebe o foco assim que for desenhado.
    pub focus: &'a mut Option<String>,
}

/// O que um controle conta para quem não vê a tela, além do nome.
#[derive(Default)]
pub(crate) struct State<'a> {
    pub selected: Option<bool>,
    pub value: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Weight {
    Main,
    Common,
}

/// Número que se muda arrastando ou pelas setas.
#[derive(Clone, Copy)]
pub(crate) struct Range<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub min: u32,
    pub max: u32,
    pub step: u32,
    /// Quanto uma seta anda. Page Up e Page Down andam dez vezes isto.
    pub stride: u32,
    /// O valor por extenso.
    pub caption: &'a str,
}

impl Range<'_> {
    pub fn place(&self, rail: Rect, value: u32) -> f32 {
        let along = value.saturating_sub(self.min) as f32 / (self.max - self.min).max(1) as f32;
        rail.left() + rail.width() * along.min(1.0)
    }
}

impl<'a> Kit<'a> {
    pub fn t(&self, portuguese: &'static str, english: &'static str) -> &'static str {
        text::pick(self.language, portuguese, english)
    }

    /// As mesmas peças sobre outro pedaço da tela.
    pub fn over<'b>(&'b mut self, ui: &'b mut Ui) -> Kit<'b> {
        Kit { ui, language: self.language, page: self.page, focus: self.focus }
    }

    /// Medidas do desenho viram lugar na tela. Fora de 16:9 o miolo fica no centro.
    pub fn rect(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        let window = self.ui.ctx().content_rect();
        let left = ((window.width() - theme::DESIGN.x) / 2.0).round();
        Rect::from_min_size(window.min + vec2(left + x, y), vec2(width, height))
    }

    /// Desenha `content` sem deixar mexer quando `locked`.
    pub fn locked(&mut self, locked: bool, content: impl FnOnce(&mut Kit)) {
        let mut ui = self.ui.new_child(UiBuilder::new());
        if locked {
            ui.disable();
        }
        content(&mut self.over(&mut ui));
    }

    pub fn enabled(&self) -> bool {
        self.ui.is_enabled()
    }

    /// Cor do texto comum neste estado.
    pub fn ink(&self) -> Color32 {
        if self.enabled() { theme::TEXT } else { theme::DISABLED }
    }

    pub fn fill(&self, rect: Rect, color: Color32) {
        self.ui.painter().rect_filled(rect, 0.0, color);
    }

    pub fn icon(&self, center: Pos2, icon: &str, size: f32, color: Color32) {
        icons::paint(self.ui.painter(), center, icon, size, color);
    }

    /// Texto que faz parte de um controle: quem diz o nome dele é o controle.
    pub fn paint(&self, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32) {
        let mut job = LayoutJob::simple(text.to_owned(), font, color, rect.width());
        job.halign = align.x();
        let galley = self.ui.painter().layout_job(job);
        if galley.size().y > rect.height() + 1.0 || galley.size().x > rect.width() + 1.0 {
            note_clipped(self.ui, text);
        }
        self.galley(rect, align, galley, color);
    }

    /// Texto que a pessoa escolheu, de qualquer tamanho: corta com reticências.
    pub fn elided(&self, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32, rows: usize) {
        let mut job = LayoutJob::simple(text.to_owned(), font, color, rect.width());
        job.wrap = TextWrapping { max_width: rect.width(), max_rows: rows, break_anywhere: rows == 1, ..Default::default() };
        job.halign = align.x();
        self.galley(rect, align, self.ui.painter().layout_job(job), color);
    }

    fn galley(&self, rect: Rect, align: Align2, galley: std::sync::Arc<egui::Galley>, color: Color32) {
        let x = align.x().to_factor() * rect.width() + rect.left();
        let y = align.y().to_factor() * (rect.height() - galley.size().y) + rect.top();
        self.ui.painter().galley(pos2(x, y.round()), galley, color);
    }

    /// Texto solto, que o leitor de tela também lê.
    pub fn text(&mut self, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32) {
        self.paint(rect, align, text, font, color);
        self.say(rect, text);
    }

    /// Só o que o leitor de tela lê.
    pub fn say(&mut self, rect: Rect, text: &str) {
        let response = self.ui.allocate_rect(rect, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    }

    fn id(&self, key: &str) -> Id {
        Id::unique((self.page, key))
    }

    pub fn control(&mut self, key: &str, name: &str, rect: Rect, role: Role, state: State) -> Response {
        let response = self.ui.interact(rect, self.id(key), Sense::click());
        let enabled = self.enabled();
        response.widget_info(|| match state.selected {
            Some(selected) => WidgetInfo::selected(role, enabled, selected, name),
            None => WidgetInfo::labeled(role, enabled, name),
        });
        if let Some(value) = state.value {
            self.ui.ctx().accesskit_node_builder(response.id, |node| node.set_value(value));
        }
        self.take_focus(key, &response);
        response.on_hover_cursor(CursorIcon::PointingHand)
    }

    fn take_focus(&mut self, key: &str, response: &Response) {
        if self.focus.as_deref() == Some(key) && self.enabled() {
            response.request_focus();
            *self.focus = None;
        }
        // Passar o mouse dá o foco: o contorno é um só, e segue o mouse ou o teclado. Parado, o mouse não o segura.
        if response.hovered() && !response.has_focus() && self.ui.input(|input| input.pointer.is_moving()) {
            response.request_focus();
            self.ui.ctx().request_repaint();
        }
        if response.gained_focus() && !response.hovered() {
            response.scroll_to_me(None);
        }
    }

    pub fn ring(&self, response: &Response) {
        if response.has_focus() {
            let stroke = Stroke::new(FOCUS, theme::ACCENT);
            self.ui.painter().rect_stroke(response.rect, 0.0, stroke, StrokeKind::Inside);
        }
    }

    pub fn outline(&self, rect: Rect) {
        self.ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, theme::OUTLINE), StrokeKind::Inside);
    }

    /// Bloco do menu: preto a 85%, que fecha em preto com o foco ou o mouse em cima.
    pub fn tile(&mut self, key: &str, name: &str, rect: Rect, state: State) -> Response {
        let role = if state.selected.is_some() { Role::Switch } else { Role::Button };
        let response = self.control(key, name, rect, role, state);
        let amount = crate::motion::hover(self.ui, &response, "tile-hover");
        self.fill(rect, theme::TILE.lerp_to_gamma(theme::SELECTED, amount));
        response
    }

    /// Botão da coluna da direita.
    pub fn side_button(&mut self, slot: u8, key: &str, name: &str, weight: Weight) -> Response {
        let rect = self.rect(1340.0, 160.0 + 100.0 * f32::from(slot), 240.0, 80.0);
        self.button(rect, key, name, weight, 20.0)
    }

    pub fn button(&mut self, rect: Rect, key: &str, name: &str, weight: Weight, size: f32) -> Response {
        let response = self.control(key, name, rect, Role::Button, State::default());
        let main = weight == Weight::Main && self.enabled();
        let (back, ink) = if main { (theme::ACCENT, theme::ON_ACCENT) } else { (theme::BUTTON, self.ink()) };
        let hover = crate::motion::hover(self.ui, &response, "button-hover");
        let back = back.lerp_to_gamma(Color32::WHITE, hover * 0.08);
        self.fill(rect, back);
        let font = if main { bold(size) } else { regular(size) };
        self.paint(rect.shrink2(vec2(12.0, 0.0)), Align2::CENTER_CENTER, name, font, ink);
        if response.has_focus() {
            // Sobre o destaque, o contorno do destaque sumiria.
            let color = if main { theme::TEXT } else { theme::ACCENT };
            self.ui.painter().rect_stroke(rect, 0.0, Stroke::new(FOCUS, color), StrokeKind::Inside);
        }
        response
    }

    /// Botão quadrado só com ícone.
    pub fn icon_button(&mut self, rect: Rect, key: &str, name: &str, icon: &str) -> Response {
        let response = self.control(key, name, rect, Role::Button, State::default());
        self.icon(rect.center(), icon, rect.height().min(rect.width()) * 0.55, self.ink());
        self.ring(&response);
        response.on_hover_text(name)
    }

    /// Opção de um grupo em que só uma vale.
    pub fn choice(&mut self, rect: Rect, key: &str, name: &str, icon: Option<&str>, selected: bool) -> bool {
        let state = State { selected: Some(selected), ..Default::default() };
        let response = self.control(key, name, rect, Role::RadioButton, state);
        let back = match (selected, self.enabled()) {
            (true, true) => theme::ACCENT,
            (true, false) => theme::OFF,
            _ => theme::FIELD,
        };
        let ink = if selected { theme::ON_ACCENT } else { self.ink() };
        self.fill(rect, back);
        let mut label = rect.shrink2(vec2(6.0, 0.0));
        if let Some(icon) = icon {
            self.icon(pos2(rect.center().x, rect.top() + 27.0), icon, 32.0, ink);
            label.min.y = rect.bottom() - 30.0;
            label.max.y = rect.bottom() - 6.0;
        }
        self.paint(label, Align2::CENTER_CENTER, name, regular(16.0), ink);
        if response.has_focus() {
            let color = if selected { theme::ON_ACCENT } else { theme::ACCENT };
            self.ui.painter().rect_stroke(rect, 0.0, Stroke::new(FOCUS, color), StrokeKind::Inside);
        }
        response.clicked() && !selected
    }

    /// Interruptor na ponta direita, com o texto à esquerda.
    pub fn toggle(&mut self, rect: Rect, key: &str, name: &str, value: &mut bool) -> bool {
        let label = Rect::from_min_max(pos2(rect.left() + 10.0, rect.top()), pos2(rect.right() - 59.0, rect.bottom()));
        self.paint(label, Align2::LEFT_CENTER, name, regular(16.0), self.ink());
        self.switch(rect, key, name, value)
    }

    /// Só o interruptor. `rect` inteiro recebe o clique, e quem chama escreve o texto.
    pub fn switch(&mut self, rect: Rect, key: &str, name: &str, value: &mut bool) -> bool {
        let state = State { selected: Some(*value), ..Default::default() };
        let response = self.control(key, name, rect, Role::CheckBox, state);
        if response.clicked() {
            *value = !*value;
        }
        let bar = Rect::from_center_size(pos2(rect.right() - 30.0, rect.center().y), vec2(34.0, 14.0));
        let amount = if crate::motion::reduced(self.ui.ctx()) {
            if *value { 1.0 } else { 0.0 }
        } else {
            self.ui.ctx().animate_bool_with_time_and_easing(
                response.id.with("toggle-thumb"),
                *value,
                crate::motion::HOVER,
                crate::motion::ease,
            )
        };
        let color_amount = if self.enabled() { amount } else { 0.0 };
        let back = theme::OFF.lerp_to_gamma(theme::ACCENT.gamma_multiply(0.5), color_amount);
        let thumb = theme::RAIL.lerp_to_gamma(theme::ACCENT, color_amount);
        let x = egui::lerp((bar.left() + 8.0)..=(bar.right() - 8.0), amount);
        let painter = self.ui.painter();
        painter.rect_filled(bar, 7.0, back);
        painter.circle_filled(pos2(x, bar.center().y), 10.0, if self.enabled() { thumb } else { theme::DISABLED });
        self.ring(&response);
        response.clicked()
    }

    /// A parte de um controle numérico que não se vê. `area` é onde ele pega o mouse; `rail`, o que o valor percorre.
    pub fn range(&mut self, area: Rect, rail: Rect, range: &Range, value: &mut u32) -> Response {
        let Range { key, name, min, max, step, stride, caption } = *range;
        let id = self.id(key);
        let response = self.ui.interact(area, id, Sense::click_and_drag()).on_hover_and_drag_cursor(CursorIcon::PointingHand);
        self.take_focus(key, &response);
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
            let along = ((pointer.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
            let steps = (along * (max - min) as f32 / step as f32).round() as u32;
            *value = (min + steps * step).min(max);
        }
        let mut strides = 0;
        if response.has_focus() {
            let filter = EventFilter { horizontal_arrows: true, ..Default::default() };
            self.ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
            let count = |key: Key| self.ui.input(|input| input.num_presses(key)) as i64;
            strides += count(Key::ArrowRight) - count(Key::ArrowLeft) + 10 * (count(Key::PageUp) - count(Key::PageDown));
            if count(Key::Home) > 0 {
                *value = min;
            }
            if count(Key::End) > 0 {
                *value = max;
            }
        }
        let asked = |action| self.ui.input(|input| input.num_accesskit_action_requests(id, action)) as i64;
        strides += asked(Action::Increment) - asked(Action::Decrement);
        *value = (i64::from(*value) + strides * i64::from(stride)).clamp(min.into(), max.into()) as u32;

        let enabled = self.enabled();
        response.widget_info(|| WidgetInfo::slider(enabled, f64::from(*value), name));
        self.ui.ctx().accesskit_node_builder(id, |node| {
            node.set_min_numeric_value(min.into());
            node.set_max_numeric_value(max.into());
            node.set_numeric_value_step(stride.into());
            node.set_value(caption);
            if enabled {
                node.add_action(Action::Increment);
                node.add_action(Action::Decrement);
            }
        });
        response
    }

    /// Trilho de 2 px com marcas e o valor por extenso embaixo.
    pub fn slider(&mut self, rail: Rect, range: &Range, marks: &[(u32, &str)], value: &mut u32) -> bool {
        let before = *value;
        let area = Rect::from_center_size(rail.center(), vec2(rail.width() + 12.0, 28.0));
        let response = self.range(area, rail, range, value);
        let ink = if self.enabled() { theme::RAIL } else { theme::DISABLED };
        let painter = self.ui.painter();
        let y = rail.center().y;
        painter.rect_filled(Rect::from_center_size(rail.center(), vec2(rail.width(), 2.0)), 0.0, ink);
        for &(mark, label) in marks {
            let (x, align) = match mark {
                mark if mark == range.min => (rail.left() + 0.5, Align::Min),
                mark if mark == range.max => (rail.right() - 0.5, Align::Max),
                _ => (range.place(rail, mark), Align::Center),
            };
            painter.line_segment([pos2(x, y), pos2(x, y + 9.0)], Stroke::new(1.0, ink));
            painter.text(pos2(x, y + 12.0), Align2([align, Align::Min]), label, regular(12.0), ink);
        }
        let caption = Rect::from_min_size(pos2(rail.left(), y + 30.0), vec2(rail.width(), 17.0));
        self.paint(caption, Align2::CENTER_CENTER, range.caption, regular(12.0), self.ink());
        self.knob(pos2(range.place(rail, *value), y), &response);
        *value != before
    }

    /// Onde o marcador está agora, no caminho até `x`.
    pub fn knob_x(&self, x: f32, response: &Response) -> f32 {
        let duration = if response.dragged() || crate::motion::reduced(self.ui.ctx()) { 0.0 } else { crate::motion::HOVER };
        self.ui.ctx().animate_value_with_time(response.id.with("slider-knob"), x, duration)
    }

    /// Marcador de 10 × 14, na cor de destaque com foco ou com o mouse em cima.
    pub fn knob(&self, center: Pos2, response: &Response) {
        let center = pos2(self.knob_x(center.x, response), center.y);
        let knob = Rect::from_center_size(center, vec2(10.0, 14.0));
        let touched = response.has_focus() || response.hovered() || response.dragged();
        let color = match self.enabled() {
            true if touched => theme::ACCENT,
            true => theme::RAIL,
            false => theme::DISABLED,
        };
        let painter = self.ui.painter();
        painter.rect(knob, 0.0, color, Stroke::new(1.0, Color32::BLACK), StrokeKind::Outside);
        if response.has_focus() {
            painter.rect_stroke(knob.expand(3.0), 0.0, Stroke::new(FOCUS, theme::ACCENT), StrokeKind::Outside);
        }
    }

    /// Triângulo de alerta com o motivo ao lado.
    pub fn warning(&mut self, rect: Rect, text: &str) {
        self.icon(pos2(rect.left() + 16.0, rect.center().y), icons::WARNING, 28.0, theme::WARN);
        let label = Rect::from_min_max(pos2(rect.left() + 46.0, rect.top()), rect.max);
        self.text(label, Align2::LEFT_CENTER, text, regular(16.0), theme::TEXT);
    }
}

fn clipped_id() -> Id {
    Id::unique("rewindeck clipped texts")
}

fn note_clipped(ui: &Ui, text: &str) {
    if cfg!(debug_assertions) {
        ui.data_mut(|data| data.get_temp_mut_or_default::<Vec<String>>(clipped_id()).push(text.to_owned()));
    }
}

/// Textos nossos que não couberam no lugar deles desde a última leitura. Só em depuração.
pub fn take_clipped(ctx: &egui::Context) -> Vec<String> {
    ctx.data_mut(|data| data.remove_temp(clipped_id())).unwrap_or_default()
}
