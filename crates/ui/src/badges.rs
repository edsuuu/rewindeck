//! Indicadores fixos sobre o jogo: estado e FPS. Cada um é uma janela de 20 × 20 no aplicativo.

use egui::{Align2, Rect, Sense, Ui, Vec2, WidgetInfo, accesskit::Role, pos2, vec2};
use rewindeck_core::contract::{Corner, Snapshot};

use crate::{
    icons,
    shell::Fps,
    text::pick,
    theme::{self, bold},
};

pub const BADGE: Vec2 = Vec2::splat(20.0);
const MARGIN: f32 = 5.0;
const OPACITY: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    Status,
    Fps,
}

/// Os que aparecem agora e onde. O de estado só existe com o Replay ou a gravação rodando.
pub fn badges(screen: Rect, snapshot: &Snapshot) -> Vec<(Badge, Rect)> {
    let running = snapshot.replay.is_some() || snapshot.recording.is_some();
    let indicators = &snapshot.config.indicators;
    let status = indicators.status.filter(|_| running);
    let mut shown = Vec::new();
    if let Some(corner) = status {
        shown.push((Badge::Status, place(screen, corner, 0.0)));
    }
    if let Some(corner) = indicators.fps {
        // No mesmo canto, o FPS fica ao lado do estado.
        let slot = if status == Some(corner) { 1.0 } else { 0.0 };
        shown.push((Badge::Fps, place(screen, corner, slot)));
    }
    shown
}

fn place(screen: Rect, corner: Corner, slot: f32) -> Rect {
    let inward = MARGIN + slot * (BADGE.x + MARGIN);
    let (left, right) = (screen.left() + inward, screen.right() - inward - BADGE.x);
    let (top, bottom) = (screen.top() + MARGIN, screen.bottom() - MARGIN - BADGE.y);
    let min = match corner {
        Corner::TopLeft => pos2(left, top),
        Corner::TopRight => pos2(right, top),
        Corner::BottomLeft => pos2(left, bottom),
        Corner::BottomRight => pos2(right, bottom),
    };
    Rect::from_min_size(min, BADGE)
}

pub fn draw_badge(ui: &mut Ui, rect: Rect, badge: Badge, snapshot: &Snapshot, fps: Option<Fps>) {
    let look = &snapshot.config.look;
    let accent = theme::ACCENT;
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(OPACITY);
    painter.rect_filled(rect, 0.0, theme::SELECTED);
    let name = match badge {
        Badge::Status => {
            let drawing = rect.expand(1.0);
            let recording = snapshot.recording.is_some();
            if snapshot.replay.is_some() {
                icons::replay(&painter, drawing, accent, recording);
            } else {
                icons::record(&painter, drawing, accent, true);
            }
            match (snapshot.replay.is_some(), recording) {
                (true, true) => pick(look.language, "Replay ligado e gravando", "Replay on and recording"),
                (true, false) => pick(look.language, "Replay ligado", "Replay on"),
                _ => pick(look.language, "Gravando", "Recording"),
            }
            .to_owned()
        }
        Badge::Fps => {
            let value = fps.map_or("--".to_owned(), |fps| fps.value.min(999).to_string());
            painter.text(rect.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, &value, bold(10.0), accent);
            format!("{value} FPS")
        }
    };
    let response = ui.allocate_rect(rect, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Status, true, &name));
}
