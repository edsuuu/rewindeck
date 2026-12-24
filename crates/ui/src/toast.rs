//! O aviso de driver novo: um cartão que sobe no canto de baixo, como o da Steam quando um amigo abre um jogo.
//! Os outros avisos passam cliques. Este se clica.

use egui::{Align2, CursorIcon, Rect, Sense, Ui, Vec2, accesskit::Role, pos2, vec2};
use rewindeck_core::{contract::Look, text::Language};

use crate::{
    icons,
    text::pick,
    theme::{self, bold, regular},
};

pub const TOAST: Vec2 = vec2(330.0, 96.0);
const SHOWN: f64 = 9.0;
const SLIDE: f64 = 0.35;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastClick {
    /// Abrir a aba do driver.
    Open,
    Close,
}

#[derive(Debug, Default)]
pub struct Toast {
    version: Option<String>,
    since: Option<f64>,
}

impl Toast {
    pub fn push(&mut self, version: String) {
        *self = Self { version: Some(version), since: None };
    }

    pub fn is_active(&self) -> bool {
        self.version.is_some()
    }

    /// `rect` é o lugar final do cartão. Quem chama recorta a janela ali.
    pub fn draw(&mut self, ui: &mut Ui, rect: Rect, look: &Look) -> Option<ToastClick> {
        let version = self.version.clone()?;
        let now = ui.input(|input| input.time);
        let mut since = *self.since.get_or_insert(now);
        let response = ui.interact(rect, ui.scope_id().with("toast"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        // Com o mouse em cima, a pessoa está lendo.
        if response.hovered() && now - since > SLIDE {
            since = now - SLIDE;
            self.since = Some(since);
        }
        let age = now - since;
        if age >= SHOWN {
            *self = Self::default();
            return Some(ToastClick::Close);
        }
        let hidden = if look.reduce_motion {
            0.0
        } else {
            let entering = 1.0 - crate::motion::ease((age / SLIDE) as f32);
            entering.max(crate::motion::ease(((age - (SHOWN - SLIDE)) / SLIDE) as f32))
        };
        let card = rect.translate(vec2(0.0, rect.height() * hidden));
        let painter = ui.painter_at(rect);
        painter.rect_filled(card, 0.0, theme::SIDEBAR);
        painter.rect_filled(Rect::from_min_size(card.min, vec2(4.0, card.height())), 0.0, theme::ACCENT);
        let plate = Rect::from_min_size(card.min + vec2(18.0, 18.0), Vec2::splat(60.0));
        painter.rect_filled(plate, 0.0, theme::BUTTON);
        icons::paint(&painter, plate.center(), icons::CARD, 40.0, theme::ACCENT);
        let t = |portuguese, english| pick(look.language, portuguese, english);
        let title = match look.language {
            Language::Portuguese => format!("Driver {version} disponível"),
            Language::English => format!("Driver {version} available"),
        };
        let help = t("Clique para baixar e instalar", "Click to download and install");
        painter.text(card.min + vec2(94.0, 20.0), Align2::LEFT_TOP, "NVIDIA", regular(12.0), theme::MUTED);
        painter.text(card.min + vec2(94.0, 36.0), Align2::LEFT_TOP, &title, bold(16.0), theme::TEXT);
        painter.text(card.min + vec2(94.0, 60.0), Align2::LEFT_TOP, help, regular(12.0), theme::ACCENT);

        let cross = Rect::from_min_size(pos2(card.right() - 32.0, card.top() + 4.0), Vec2::splat(28.0));
        let close = ui.interact(cross, ui.scope_id().with("toast close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let ink = if close.hovered() { theme::TEXT } else { theme::MUTED };
        icons::cross(&painter, cross.center(), 5.0, ink);
        close.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, t("Fechar", "Close")));
        response.widget_info(|| egui::WidgetInfo::labeled(Role::Alert, true, format!("{title}. {help}")));

        let moving = !look.reduce_motion && !(SLIDE..SHOWN - SLIDE).contains(&age);
        ui.ctx().request_repaint_after_secs(if moving { 0.0 } else { (SHOWN - SLIDE - age).max(0.0) as f32 });
        if look.reduce_motion {
            ui.ctx().request_repaint_after_secs((SHOWN - age) as f32);
        }
        let click = match (close.clicked(), response.clicked()) {
            (true, _) => Some(ToastClick::Close),
            (_, true) => Some(ToastClick::Open),
            _ => None,
        };
        if click.is_some() {
            *self = Self::default();
        }
        click
    }
}
