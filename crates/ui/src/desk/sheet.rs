//! A folha dos ajustes: cartões que se arrumam pela largura da janela, e as linhas dentro deles.

use egui::{
    Align, Align2, Pos2, Rect, ScrollArea, Shape, Stroke, UiBuilder, layers::ShapeIdx, pos2, scroll_area::ScrollBarVisibility, vec2,
};

use super::{MARGIN, pieces::line};
use crate::{
    kit::{Kit, Range},
    theme::{self, bold, regular},
};

const GAP: f32 = 16.0;
const HEADER: f32 = 72.0;
/// Com a folha desta largura para cima, os cartões ficam em duas colunas.
const TWO_COLUMNS: f32 = 1100.0;
const PADDING: f32 = 24.0;
const NOTE: f32 = 14.0;

#[derive(Clone, Copy)]
pub(super) enum Columns {
    /// Uma ou duas, pela largura.
    Fit,
    /// Sempre duas, com esta parte da largura para a primeira.
    Split(f32),
}

#[derive(Clone, Copy)]
pub(super) enum Place {
    /// Na coluna mais curta.
    Next,
    Column(usize),
    /// De ponta a ponta.
    Wide,
}

pub(super) struct Sheet {
    corner: Pos2,
    width: f32,
    /// Largura e fim de cada coluna.
    columns: Vec<(f32, f32)>,
    /// O último cartão de cada coluna, que se estica até o fim da coluna mais comprida.
    last: Vec<Option<(ShapeIdx, Rect)>>,
}

impl Sheet {
    /// Título, explicação e o resto numa área que rola quando não couber.
    pub fn draw(kit: &mut Kit, area: Rect, title: &str, note: &str, columns: Columns, body: impl FnOnce(&mut Kit, &mut Self)) {
        line(kit, area.min, area.width() * 0.6, title, bold(24.0), theme::TEXT);
        line(kit, area.min + vec2(0.0, 36.0), area.width() * 0.7, note, regular(NOTE), theme::MUTED);
        // A barra de rolagem fica na margem, sem tirar largura dos cartões.
        let outer = Rect::from_min_max(area.min + vec2(0.0, HEADER), area.max + vec2(MARGIN, MARGIN));
        let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(outer).id_salt(kit.page));
        ui.shrink_clip_rect(outer);
        ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show(&mut ui, |ui| {
            let corner = ui.max_rect().min;
            let width = area.width();
            let widths = match columns {
                Columns::Split(first) => vec![(width - GAP) * first, (width - GAP) * (1.0 - first)],
                Columns::Fit if width >= TWO_COLUMNS => vec![(width - GAP) / 2.0; 2],
                Columns::Fit => vec![width],
            };
            let last = vec![None; widths.len()];
            let mut sheet = Self { corner, width, columns: widths.into_iter().map(|width| (width, corner.y)).collect(), last };
            let mut kit = kit.over(ui);
            body(&mut kit, &mut sheet);
            sheet.level(&kit);
            let bottom = sheet.bottom() - GAP + MARGIN;
            ui.expand_to_include_rect(Rect::from_min_max(corner, pos2(corner.x + width, bottom)));
        });
    }

    fn bottom(&self) -> f32 {
        self.columns.iter().map(|(_, bottom)| *bottom).fold(self.corner.y, f32::max)
    }

    /// Acerta o fim das colunas, para os cartões lado a lado terminarem na mesma linha.
    fn level(&mut self, kit: &Kit) {
        let bottom = self.bottom();
        for (column, last) in self.columns.iter_mut().zip(&mut self.last) {
            if let Some((background, rect)) = last.take() {
                column.1 = bottom;
                kit.ui.painter().set(background, Shape::rect_filled(rect.with_max_y(bottom - GAP), 0.0, theme::PANEL));
            }
        }
    }

    pub fn card(&mut self, kit: &mut Kit, place: Place, title: &str, body: impl FnOnce(&mut Kit, &mut Card)) {
        if matches!(place, Place::Wide) {
            self.level(kit);
        }
        let shortest = if self.columns.len() == 2 && self.columns[1].1 < self.columns[0].1 { 1 } else { 0 };
        let column = match place {
            Place::Wide => None,
            Place::Next => Some(shortest),
            Place::Column(column) => Some(column.min(self.columns.len() - 1)),
        };
        let (corner, width) = match column {
            None => (pos2(self.corner.x, self.bottom()), self.width),
            Some(column) => {
                let left = self.columns[..column].iter().map(|(width, _)| width + GAP).sum::<f32>();
                (pos2(self.corner.x + left, self.columns[column].1), self.columns[column].0)
            }
        };
        let background = kit.ui.painter().add(Shape::Noop);
        let mut card = Card { corner, width, y: corner.y + 18.0, background, first: true };
        if !title.is_empty() {
            line(kit, pos2(corner.x + PADDING, card.y), width - 2.0 * PADDING, title, bold(18.0), theme::TEXT);
            card.y += 32.0;
        }
        body(kit, &mut card);
        let rect = Rect::from_min_max(corner, pos2(corner.x + width, card.y + 8.0));
        kit.ui.painter().set(card.background, Shape::rect_filled(rect, 0.0, theme::PANEL));
        let bottom = rect.bottom() + GAP;
        match column {
            None => self.columns.iter_mut().for_each(|column| column.1 = bottom),
            Some(column) => {
                self.columns[column].1 = bottom;
                self.last[column] = Some((card.background, rect));
            }
        }
    }
}

pub(super) struct Card {
    corner: Pos2,
    width: f32,
    y: f32,
    background: ShapeIdx,
    first: bool,
}

impl Card {
    pub fn inner(&self) -> f32 {
        self.width - 2.0 * PADDING
    }

    /// Espaço de ponta a ponta.
    pub fn space(&mut self, height: f32) -> Rect {
        let rect = Rect::from_min_size(pos2(self.corner.x + PADDING, self.y), vec2(self.inner(), height));
        self.y += height;
        rect
    }

    fn rule(&mut self, kit: &Kit) {
        if !std::mem::take(&mut self.first) {
            let (left, right) = (self.corner.x + PADDING, self.corner.x + self.width - PADDING);
            kit.ui.painter().hline(left..=right, self.y, Stroke::new(1.0, theme::BUTTON));
        }
    }

    /// Nome e explicação à esquerda, e o lugar do controle à direita. `spoken`: o leitor de tela lê o nome aqui, porque o
    /// controle não o diz.
    pub fn row(&mut self, kit: &mut Kit, name: &str, note: &str, control: egui::Vec2, spoken: bool) -> Rect {
        let (row, right) = self.lay(kit, name, note, control, spoken);
        Rect::from_center_size(pos2(row.right() - right.x / 2.0, row.center().y), right)
    }

    fn lay(&mut self, kit: &mut Kit, name: &str, note: &str, control: egui::Vec2, spoken: bool) -> (Rect, egui::Vec2) {
        self.rule(kit);
        let width = self.inner() - control.x - 24.0;
        let note_height = if note.is_empty() { 0.0 } else { height_of(kit, note, width) };
        let text = if note.is_empty() { 22.0 } else { 26.0 + note_height };
        let row = self.space(text.max(control.y) + 28.0);
        let top = row.center().y - text / 2.0;
        let label = Rect::from_min_size(pos2(row.left(), top), vec2(width, 22.0));
        kit.paint(label, Align2::LEFT_CENTER, name, regular(16.0), kit.ink());
        if spoken {
            kit.say(label, name);
        }
        if !note.is_empty() {
            let rect = Rect::from_min_size(pos2(row.left(), top + 26.0), vec2(width, note_height));
            kit.text(rect, Align2::LEFT_TOP, note, regular(NOTE), theme::MUTED);
        }
        (row, control)
    }

    /// Linha com interruptor. O clique vale na linha toda.
    pub fn toggle(&mut self, kit: &mut Kit, key: &str, name: &str, note: &str, value: &mut bool) -> bool {
        let (row, _) = self.lay(kit, name, note, vec2(60.0, 24.0), false);
        kit.switch(row.expand2(vec2(12.0, -3.0)), key, name, value)
    }

    /// Opções lado a lado à direita. Devolve a que a pessoa escolheu.
    pub fn options(&mut self, kit: &mut Kit, name: &str, note: &str, width: f32, options: &[(&str, &str, bool)]) -> Option<usize> {
        let size = vec2(width * options.len() as f32 + 4.0 * (options.len() - 1) as f32, 40.0);
        let rect = self.row(kit, name, note, size, true);
        choose(kit, rect, options)
    }

    /// Nome em cima e opções de ponta a ponta embaixo.
    pub fn wide_options(&mut self, kit: &mut Kit, name: &str, options: &[(&str, &str, bool)]) -> Option<usize> {
        self.heading(kit, name, "", true);
        let rect = self.space(44.0);
        self.space(14.0);
        choose(kit, rect, options)
    }

    pub fn heading(&mut self, kit: &mut Kit, name: &str, value: &str, spoken: bool) {
        self.rule(kit);
        self.space(14.0);
        let rect = self.space(22.0);
        kit.paint(rect, Align2::LEFT_CENTER, name, regular(16.0), kit.ink());
        kit.paint(rect, Align2::RIGHT_CENTER, value, bold(16.0), kit.ink());
        if spoken {
            kit.say(rect, name);
        }
        self.space(10.0);
    }

    /// Nome e valor em cima, trilho de ponta a ponta embaixo.
    pub fn slider(&mut self, kit: &mut Kit, range: &Range, marks: &[(u32, &str)], value: &mut u32) -> bool {
        self.heading(kit, range.name, range.caption, false);
        let area = self.space(50.0);
        let before = *value;
        let rail = Rect::from_min_size(area.min + vec2(6.0, 10.0), vec2(area.width() - 12.0, 4.0));
        let response = kit.range(Rect::from_min_size(area.min, vec2(area.width(), 28.0)), rail, range, value);
        let painter = kit.ui.painter();
        painter.rect_filled(rail, 2.0, theme::OFF);
        let place = range.place(rail, *value);
        let lit = Rect::from_min_max(rail.min, pos2(kit.knob_x(place, &response), rail.bottom()));
        painter.rect_filled(lit, 2.0, if kit.enabled() { theme::ACCENT } else { theme::DISABLED });
        for &(mark, label) in marks {
            let align = match mark {
                mark if mark == range.min => Align::Min,
                mark if mark == range.max => Align::Max,
                _ => Align::Center,
            };
            let x = range.place(rail, mark);
            painter.text(pos2(x, rail.bottom() + 12.0), Align2([align, Align::Min]), label, regular(12.0), theme::MUTED);
        }
        kit.knob(pos2(place, rail.center().y), &response);
        self.space(6.0);
        *value != before
    }

    pub fn note(&mut self, kit: &mut Kit, text: &str) {
        let height = height_of(kit, text, self.inner());
        self.space(4.0);
        let rect = self.space(height);
        kit.text(rect, Align2::LEFT_TOP, text, regular(NOTE), theme::MUTED);
        self.space(12.0);
    }
}

fn height_of(kit: &Kit, text: &str, width: f32) -> f32 {
    kit.ui.painter().layout(text.to_owned(), regular(NOTE), theme::MUTED, width).size().y.ceil()
}

fn choose(kit: &mut Kit, rect: Rect, options: &[(&str, &str, bool)]) -> Option<usize> {
    let width = (rect.width() - 4.0 * (options.len() - 1) as f32) / options.len() as f32;
    let mut chosen = None;
    for (slot, (key, name, selected)) in options.iter().enumerate() {
        let one = Rect::from_min_size(rect.min + vec2((width + 4.0) * slot as f32, 0.0), vec2(width, rect.height()));
        if kit.choice(one, key, name, None, *selected) {
            chosen = Some(slot);
        }
    }
    chosen
}
