//! O registro do programa: o que ele fez e o que deu errado, do mais novo para o mais velho.

use std::time::Duration;

use egui::{Align2, Color32, Rect, ScrollArea, UiBuilder, accesskit::Role, pos2, scroll_area::ScrollBarVisibility, vec2};

use super::pieces::{self, Field, line};
use crate::{
    icons,
    kit::{Kit, State},
    screen::explain,
    shell::{Entry, Journal, Severity},
    theme::{self, bold, regular},
};

const ROW: f32 = 30.0;
/// O recado escolhido, inteiro.
const DETAIL: f32 = 150.0;
const GAP: f32 = 16.0;
/// Por quanto tempo o botão diz que copiou, em segundos.
const COPIED: f64 = 2.0;

#[derive(Debug, Default)]
pub(super) struct LogsPage {
    /// Mostra deste para cima.
    least: Option<Severity>,
    search: String,
    chosen: Option<Entry>,
    copied_at: Option<f64>,
    failure: Option<String>,
}

impl LogsPage {
    pub fn draw(&mut self, kit: &mut Kit, area: Rect, journal: &mut dyn Journal) {
        kit.page = "desk logs";
        kit.ui.ctx().request_repaint_after(Duration::from_secs(1));
        line(kit, area.min, 300.0, kit.t("Logs", "Logs"), bold(24.0), theme::TEXT);
        let folder = journal.folder().display().to_string();
        let place = Rect::from_min_size(area.min + vec2(0.0, 36.0), vec2(area.width() - 340.0, 20.0));
        kit.elided(place, Align2::LEFT_CENTER, &folder, regular(14.0), theme::MUTED, 1);
        kit.say(place, &folder);
        let button = Rect::from_min_size(pos2(area.right() - 150.0, area.top()), vec2(150.0, 40.0));
        if pieces::labelled(kit, button, "folder", kit.t("Abrir a pasta", "Open folder"), icons::FOLDER).clicked() {
            self.failure = journal.open_folder().err();
        }

        self.filters(kit, area);
        let entries = journal.follow();
        let wanted = self.search.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&wanted);
        let shown: Vec<&Entry> = entries
            .iter()
            .rev()
            .filter(|entry| self.least.is_none_or(|least| entry.severity >= least))
            .filter(|entry| wanted.is_empty() || has(&entry.text) || has(&entry.source))
            .collect();
        kit.locked(shown.is_empty(), |kit| self.copy(kit, button.translate(vec2(-166.0, 0.0)), &shown));

        let mut list = Rect::from_min_max(area.min + vec2(0.0, 128.0), area.max);
        if let Some(reason) = &self.failure {
            let message = Rect::from_min_size(list.min, vec2(list.width(), 26.0));
            pieces::message(kit, message, false, reason);
            list.min.y += 34.0;
        }
        if shown.is_empty() {
            let (title, help) = if entries.is_empty() {
                (
                    kit.t("Nada registrado ainda", "Nothing logged yet"),
                    kit.t("O que o programa fizer aparece aqui.", "What the app does shows up here."),
                )
            } else {
                (kit.t("Nada encontrado", "Nothing found"), kit.t("Mude o filtro ou a busca.", "Change the filter or the search."))
            };
            return explain(kit, list, icons::LIST, title, help);
        }
        if let Some(chosen) = &self.chosen {
            list.max.y -= DETAIL + GAP;
            detail(kit, Rect::from_min_size(pos2(list.left(), list.bottom() + GAP), vec2(list.width(), DETAIL)), chosen);
        }
        self.rows(kit, list, &shown);
    }

    fn filters(&mut self, kit: &mut Kit, area: Rect) {
        let levels = [
            (None, "all", kit.t("Tudo", "All"), 90.0),
            (Some(Severity::Warning), "warnings", kit.t("Avisos e erros", "Warnings and errors"), 180.0),
            (Some(Severity::Error), "errors", kit.t("Só erros", "Errors only"), 110.0),
        ];
        let mut corner = area.min + vec2(0.0, 72.0);
        for (least, key, name, width) in levels {
            if kit.choice(Rect::from_min_size(corner, vec2(width, 40.0)), key, name, None, self.least == least) {
                self.least = least;
            }
            corner.x += width + 4.0;
        }
        let name = kit.t("Procurar nos logs", "Search the logs");
        let field = Field { key: "search", name, hint: name, icon: Some(icons::SEARCH), limit: 60 };
        field.draw(kit, Rect::from_min_size(pos2(area.right() - 300.0, corner.y), vec2(300.0, 40.0)), &mut self.search);
    }

    /// Copia o que está na tela, na ordem em que aconteceu, pronto para colar numa conversa.
    fn copy(&mut self, kit: &mut Kit, rect: Rect, shown: &[&Entry]) {
        let now = kit.ui.input(|input| input.time);
        let copied = self.copied_at.is_some_and(|at| now - at < COPIED);
        let (name, icon) = if copied { (kit.t("Copiado", "Copied"), icons::CHECK) } else { (kit.t("Copiar", "Copy"), icons::COPY) };
        if pieces::labelled(kit, rect, "copy", name, icon).clicked() {
            let lines: Vec<String> = shown.iter().rev().map(|entry| whole(entry)).collect();
            kit.ui.ctx().copy_text(lines.join("\n"));
            self.copied_at = Some(now);
            kit.ui.ctx().request_repaint();
        }
    }

    fn rows(&mut self, kit: &mut Kit, list: Rect, shown: &[&Entry]) {
        kit.fill(list, theme::SIDEBAR);
        let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(list).id_salt("lines"));
        ui.shrink_clip_rect(list);
        let mut chosen = None;
        ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show_viewport(
            &mut ui,
            |ui, viewport| {
                ui.set_height(ROW * shown.len() as f32);
                let first = (viewport.min.y / ROW) as usize;
                let last = (viewport.max.y / ROW).ceil() as usize;
                let corner = ui.max_rect().min;
                for (index, entry) in shown.iter().enumerate().take(last).skip(first) {
                    let rect = Rect::from_min_size(corner + vec2(0.0, ROW * index as f32), vec2(list.width(), ROW));
                    let selected = self.chosen.as_ref() == Some(entry);
                    if row(&mut kit.over(ui), rect, index, entry, selected) {
                        chosen = Some((!selected).then(|| (*entry).clone()));
                    }
                }
            },
        );
        if let Some(chosen) = chosen {
            self.chosen = chosen;
            kit.ui.ctx().request_repaint();
        }
    }
}

/// Verdadeiro quando a pessoa clica.
fn row(kit: &mut Kit, rect: Rect, index: usize, entry: &Entry, selected: bool) -> bool {
    let first = entry.text.lines().next().unwrap_or_default();
    let state = State { selected: Some(selected), ..Default::default() };
    let response = kit.control(&format!("line {index}"), first, rect, Role::ListBoxOption, state);
    let amount = if selected { 1.0 } else { crate::motion::hover(kit.ui, &response, "line-hover") * 0.6 };
    kit.fill(rect, theme::BUTTON.gamma_multiply(amount));
    let column = |x: f32, width: f32| Rect::from_min_size(rect.min + vec2(x, 0.0), vec2(width, ROW));
    // Sem os milésimos, que ficam para o recado inteiro.
    let at = entry.at.get(..19).unwrap_or(&entry.at);
    kit.paint(column(12.0, 150.0), Align2::LEFT_CENTER, at, regular(14.0), theme::MUTED);
    let (name, ink) = severity(kit, entry.severity);
    kit.paint(column(172.0, 60.0), Align2::LEFT_CENTER, name, bold(14.0), ink);
    kit.elided(column(240.0, rect.width() - 262.0), Align2::LEFT_CENTER, first, regular(14.0), theme::TEXT, 1);
    kit.ring(&response);
    response.clicked()
}

fn detail(kit: &mut Kit, rect: Rect, entry: &Entry) {
    kit.fill(rect, theme::PANEL);
    let inner = rect.shrink2(vec2(20.0, 14.0));
    let (name, ink) = severity(kit, entry.severity);
    line(kit, inner.min, 70.0, name, bold(14.0), ink);
    let source = format!("{}  {}", entry.at, entry.source);
    let head = Rect::from_min_size(inner.min + vec2(70.0, 0.0), vec2(inner.width() - 70.0, 20.0));
    kit.elided(head, Align2::LEFT_CENTER, &source, regular(14.0), theme::MUTED, 1);
    let page = Rect::from_min_max(inner.min + vec2(0.0, 30.0), inner.max);
    let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(page).id_salt("whole line"));
    ui.shrink_clip_rect(page);
    ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show(&mut ui, |ui| {
        ui.set_width(page.width() - 16.0);
        ui.add(egui::Label::new(egui::RichText::new(&entry.text).font(regular(14.0)).color(theme::TEXT)).wrap());
    });
}

fn severity(kit: &Kit, severity: Severity) -> (&'static str, Color32) {
    match severity {
        Severity::Info => (kit.t("INFO", "INFO"), theme::MUTED),
        Severity::Warning => (kit.t("AVISO", "WARN"), theme::WARN),
        Severity::Error => (kit.t("ERRO", "ERROR"), theme::DANGER),
    }
}

fn whole(entry: &Entry) -> String {
    let severity = match entry.severity {
        Severity::Info => "INFO",
        Severity::Warning => "WARN",
        Severity::Error => "ERROR",
    };
    format!("{} {severity:>5} {}: {}", entry.at, entry.source, entry.text)
}
