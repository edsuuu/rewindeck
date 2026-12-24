//! Peças que só a janela do programa usa.

use egui::{Align2, Color32, FontId, Frame, Id, Margin, Rect, Stroke, StrokeKind, TextEdit, WidgetInfo, accesskit::Role, pos2, vec2};

use crate::{
    icons,
    kit::{Kit, Weight},
    theme::{self, bold, regular},
};

/// Uma linha de texto que a pessoa escreve.
pub(super) struct Field<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub hint: &'a str,
    pub icon: Option<&'a str>,
    pub limit: usize,
}

impl Field<'_> {
    /// Verdadeiro quando a pessoa confirma com Enter.
    pub fn draw(&self, kit: &mut Kit, rect: Rect, text: &mut String) -> bool {
        kit.fill(rect, theme::FIELD);
        let mut inner = rect.shrink2(vec2(12.0, 0.0));
        if let Some(icon) = self.icon {
            kit.icon(pos2(rect.left() + 20.0, rect.center().y), icon, 18.0, theme::MUTED);
            inner.min.x += 24.0;
        }
        let id = Id::unique((kit.page, self.key));
        let hint = egui::RichText::new(self.hint).color(theme::MUTED);
        let edit = TextEdit::singleline(text)
            .id(id)
            .font(regular(16.0))
            .hint_text(hint)
            .char_limit(self.limit)
            .margin(Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .frame(Frame::NONE);
        let enabled = kit.enabled();
        let response = kit.ui.put(inner, edit);
        response.widget_info(|| WidgetInfo::labeled(Role::TextInput, enabled, self.name));
        if kit.focus.as_deref() == Some(self.key) {
            response.request_focus();
            *kit.focus = None;
        }
        if response.has_focus() {
            kit.ui.painter().rect_stroke(rect, 0.0, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
        }
        response.lost_focus() && kit.ui.input(|input| input.key_pressed(egui::Key::Enter))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Answer {
    Waiting,
    Keep,
    Confirm,
}

/// Pergunta por cima da janela. `body` desenha o meio dela.
pub(super) struct Question<'a> {
    pub title: &'a str,
    pub keep: &'a str,
    pub confirm: &'a str,
    pub color: Color32,
}

impl Question<'_> {
    pub fn draw(&self, kit: &mut Kit, body: impl FnOnce(&mut Kit, Rect) -> bool) -> Answer {
        let window = kit.ui.ctx().content_rect();
        kit.fill(window, theme::SCRIM);
        let card = Rect::from_center_size(window.center(), vec2(480.0, 250.0));
        kit.fill(card, theme::PANEL);
        kit.fill(Rect::from_min_size(card.min, vec2(card.width(), 6.0)), self.color);
        let line = Rect::from_min_size(card.min + vec2(30.0, 28.0), vec2(420.0, 26.0));
        kit.text(line, Align2::LEFT_CENTER, self.title, bold(18.0), theme::TEXT);
        let confirmed = body(kit, Rect::from_min_size(card.min + vec2(30.0, 70.0), vec2(420.0, 88.0)));
        let button = |x: f32| Rect::from_min_size(card.min + vec2(x, 170.0), vec2(200.0, 52.0));
        let keep = kit.button(button(30.0), "keep", self.keep, Weight::Common, 16.0).clicked();
        let confirm = kit.button(button(250.0), "confirm", self.confirm, Weight::Main, 16.0).clicked();
        match (keep, confirm || confirmed) {
            (true, _) => Answer::Keep,
            (_, true) => Answer::Confirm,
            _ => Answer::Waiting,
        }
    }
}

/// Barra de progresso, de 0 a 1. Quem chama escreve o andamento ao lado dela.
pub(super) fn progress(kit: &Kit, rect: Rect, part: f32) {
    kit.fill(rect, theme::FIELD);
    let mut lit = rect;
    lit.max.x = rect.left() + rect.width() * part.clamp(0.0, 1.0);
    kit.fill(lit, theme::ACCENT);
}

/// Botão com ícone e texto lado a lado.
pub(super) fn labelled(kit: &mut Kit, rect: Rect, key: &str, name: &str, icon: &str) -> egui::Response {
    let response = kit.control(key, name, rect, Role::Button, Default::default());
    let amount = crate::motion::hover(kit.ui, &response, "labelled-hover");
    kit.fill(rect, theme::BUTTON.lerp_to_gamma(Color32::WHITE, amount * 0.08));
    kit.icon(pos2(rect.left() + 22.0, rect.center().y), icon, 18.0, kit.ink());
    let label = Rect::from_min_max(rect.min + vec2(40.0, 0.0), rect.max - vec2(8.0, 0.0));
    kit.paint(label, Align2::LEFT_CENTER, name, regular(14.0), kit.ink());
    kit.ring(&response);
    response
}

pub(super) fn line(kit: &mut Kit, corner: egui::Pos2, width: f32, text: &str, font: FontId, color: Color32) {
    let height = font.size * 1.4;
    kit.text(Rect::from_min_size(corner, vec2(width, height)), Align2::LEFT_CENTER, text, font, color);
}

/// Recado com ícone: certo ou alerta.
pub(super) fn message(kit: &mut Kit, rect: Rect, good: bool, text: &str) {
    let (icon, color) = if good { (icons::CHECK, theme::ACCENT) } else { (icons::WARNING, theme::WARN) };
    kit.icon(pos2(rect.left() + 12.0, rect.top() + 12.0), icon, 22.0, color);
    let label = Rect::from_min_max(rect.min + vec2(32.0, 2.0), rect.max);
    kit.elided(label, Align2::LEFT_TOP, text, regular(14.0), theme::TEXT, (label.height() / 19.0).floor().max(1.0) as usize);
    kit.say(label, text);
}
