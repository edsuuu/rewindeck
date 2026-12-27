//! Ícones da Phosphor Fill e os desenhos próprios: símbolo, Replay, Gravar, engrenagem e medidores.

use std::f32::consts::PI;

use crate::theme;

use egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

pub const BACK: &str = "\u{E138}";
pub const CARD: &str = "\u{E612}";
pub const CHECK: &str = "\u{E182}";
pub const NEXT: &str = "\u{E13A}";
pub const OUTSIDE: &str = "\u{E5DE}";
pub const PENCIL: &str = "\u{E3B4}";
pub const SEARCH: &str = "\u{E30C}";
pub const TRASH: &str = "\u{E4A6}";
pub const DOWN: &str = "\u{E136}";
pub const FOLDER: &str = "\u{E256}";
pub const GAUGE: &str = "\u{E628}";
pub const SLIDERS: &str = "\u{E434}";
pub const DISK: &str = "\u{E2A0}";
pub const KEYBOARD: &str = "\u{E2D8}";
pub const LIST: &str = "\u{E2F2}";
pub const COPY: &str = "\u{E1CA}";
pub const LAYOUT: &str = "\u{E464}";
pub const MIC: &str = "\u{E326}";
pub const MIC_OFF: &str = "\u{E328}";
pub const MONITOR: &str = "\u{E32E}";
pub const PAUSE: &str = "\u{E39E}";
pub const PLAY: &str = "\u{E3D0}";
pub const SAVE: &str = "\u{E248}";
pub const SCISSORS: &str = "\u{EAE0}";
pub const SLATE: &str = "\u{E8C2}";
pub const SPEAKER: &str = "\u{E44A}";
pub const SPEED: &str = "\u{EE74}";
pub const STOP: &str = "\u{E46C}";
pub const SWAP: &str = "\u{E83C}";
pub const UNDO: &str = "\u{E038}";
pub const VIDEO: &str = "\u{E4DA}";
pub const WARNING: &str = "\u{E4E0}";
pub const WAVE: &str = "\u{E802}";
pub const WRENCH: &str = "\u{E5D4}";

// Os nossos têm nome no lugar da letra da fonte.
pub const GEAR: &str = "gear";
pub const LOW: &str = "low";
pub const MEDIUM: &str = "medium";
pub const HIGH: &str = "high";

/// Põe um ícone no lugar, seja da fonte ou nosso.
pub(crate) fn paint(painter: &Painter, center: Pos2, icon: &str, size: f32, color: Color32) {
    match icon {
        GEAR => gear(painter, center, size, color),
        LOW => gauge(painter, center, size, color, -0.6),
        MEDIUM => gauge(painter, center, size, color, 0.0),
        HIGH => gauge(painter, center, size, color, 0.6),
        _ => drop(painter.text(center, Align2::CENTER_CENTER, icon, theme::icon(size), color)),
    }
}

/// Engrenagem de seis dentes. O traço do anel cresce para fora e deixa o furo no meio.
fn gear(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    painter.circle_stroke(center, 0.15 * size, Stroke::new(0.18 * size, color));
    for tooth in 0..6u8 {
        let out = Vec2::angled(PI / 6.0 + PI / 3.0 * f32::from(tooth));
        let at = |along: f32, side: f32| center + (out * along + out.rot90() * side) * size;
        let points = vec![at(0.26, -0.13), at(0.45, -0.09), at(0.45, 0.09), at(0.26, 0.13)];
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

/// Medidor com a metade de baixo cheia. `lean` é a inclinação do ponteiro, em radianos.
fn gauge(painter: &Painter, center: Pos2, size: f32, color: Color32, lean: f32) {
    let radius = 0.42 * size;
    painter.circle_stroke(center, radius, Stroke::new(0.05 * size, color));
    let half = (0..=24u8).map(|step| center + vec2(0.0, 0.04 * size) + Vec2::angled(PI * f32::from(step) / 24.0) * radius * 0.96);
    painter.add(Shape::convex_polygon(half.collect(), color, Stroke::NONE));
    let out = Vec2::angled(lean - PI / 2.0);
    let side = out.rot90() * 0.07 * size;
    painter.add(Shape::convex_polygon(vec![center + out * radius * 0.85, center + side, center - side], color, Stroke::NONE));
}

/// Símbolo do Rewindeck: dois triângulos voltando, num quadrado de canto cortado.
pub fn symbol(painter: &Painter, rect: Rect, plate: Color32, arrows: Color32) {
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * rect.width() / 64.0;
    painter.add(Shape::convex_polygon(
        vec![at(6.0, 6.0), at(44.0, 6.0), at(58.0, 20.0), at(58.0, 58.0), at(6.0, 58.0)],
        plate,
        Stroke::NONE,
    ));
    for x in [13.0, 31.0] {
        painter.add(Shape::convex_polygon(vec![at(x, 32.0), at(x + 18.0, 19.0), at(x + 18.0, 45.0)], arrows, Stroke::NONE));
    }
}

/// Dois arcos que se perseguem, com um ponto no meio. Com `dot`, também está gravando e o ponto cresce.
pub fn replay(painter: &Painter, rect: Rect, color: Color32, dot: bool) {
    let (center, unit) = (rect.center(), rect.width() / 120.0);
    let radius = 39.0 * unit;
    for start in [-PI / 2.0, PI / 2.0] {
        arc(painter, center, radius, start, start + PI * 0.86, Stroke::new(9.0 * unit, color));
        head(painter, center, radius, start + PI * 0.86, unit, color);
    }
    painter.circle_filled(center, if dot { 22.0 } else { 14.0 } * unit, color);
}

/// Anel aberto que sai de uma bolinha e termina em seta. Gravando, o ponto do meio cresce.
pub fn record(painter: &Painter, rect: Rect, color: Color32, running: bool) {
    let (center, unit) = (rect.center(), rect.width() / 120.0);
    let radius = 39.0 * unit;
    arc(painter, center, radius, PI / 2.0, PI * 1.95, Stroke::new(9.0 * unit, color));
    painter.circle_filled(center + vec2(0.0, radius), 10.0 * unit, color);
    head(painter, center, radius, PI * 1.95, unit, color);
    painter.circle_filled(center, if running { 24.0 } else { 14.0 } * unit, color);
}

/// Ponta de seta no fim de um arco, no sentido do relógio.
fn head(painter: &Painter, center: Pos2, radius: f32, angle: f32, unit: f32, color: Color32) {
    let (tip, along, side) = (center + Vec2::angled(angle) * radius, Vec2::angled(angle + PI / 2.0), Vec2::angled(angle));
    let points = vec![tip + along * 17.0 * unit, tip + side * 14.0 * unit - along * unit, tip - side * 14.0 * unit - along * unit];
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

fn arc(painter: &Painter, center: Pos2, radius: f32, from: f32, to: f32, stroke: Stroke) {
    const STEPS: u8 = 64;
    let points = (0..=STEPS).map(|step| center + Vec2::angled(from + (to - from) * f32::from(step) / f32::from(STEPS)) * radius);
    painter.line(points.collect(), stroke);
}

/// Fechar da barra. O da Phosphor Fill é uma caixa cheia.
pub(crate) fn cross(painter: &Painter, center: Pos2, half: f32, color: Color32) {
    for corner in [vec2(half, half), vec2(half, -half)] {
        painter.line_segment([center - corner, center + corner], Stroke::new(3.0, color));
    }
}

/// Alça do corte: triângulo que encosta na linha do tempo por baixo.
pub(crate) fn handle(painter: &Painter, tip: Pos2, color: Color32) {
    let points = vec![tip, pos2(tip.x + 9.0, tip.y + 16.0), pos2(tip.x - 9.0, tip.y + 16.0)];
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}
