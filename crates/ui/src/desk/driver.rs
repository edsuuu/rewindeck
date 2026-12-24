//! O driver da NVIDIA: o que está instalado, o mais recente, baixar e abrir o instalador dela.

use egui::{Align2, Rect, ScrollArea, UiBuilder, pos2, scroll_area::ScrollBarVisibility, vec2};
use rewindeck_core::contract::Snapshot;

use super::pieces::{self, line};
use crate::{
    icons,
    kit::{Kit, Weight},
    screen::explain,
    shell::{Driver, DriverState, Installed, Release},
    text,
    theme::{self, bold, regular},
};

const BUTTON: egui::Vec2 = vec2(240.0, 48.0);

#[derive(Debug, Default)]
pub(super) struct DriverPage {
    failure: Option<String>,
    /// O que está instalado, lembrado enquanto o estado fala só do novo.
    installed: Option<Installed>,
}

impl DriverPage {
    pub fn draw(&mut self, kit: &mut Kit, area: Rect, snapshot: &Snapshot, driver: &mut dyn Driver) {
        kit.page = "desk driver";
        let state = driver.state();
        if let DriverState::UpToDate { installed, .. } | DriverState::Available { installed, .. } = &state {
            self.installed = Some(installed.clone());
        }
        line(kit, area.min, 400.0, kit.t("Driver NVIDIA", "NVIDIA driver"), bold(24.0), theme::TEXT);
        let busy = matches!(state, DriverState::Checking | DriverState::Downloading { .. } | DriverState::Verifying { .. });
        let page = Rect::from_min_size(pos2(area.right() - 180.0, area.top()), vec2(180.0, 40.0));
        if pieces::labelled(kit, page, "page", kit.t("Site da NVIDIA", "NVIDIA website"), icons::OUTSIDE).clicked() {
            self.failure = driver.open_page().err();
        }
        if state != DriverState::Unsupported {
            kit.locked(busy, |kit| {
                let rect = page.translate(vec2(-196.0, 0.0));
                if pieces::labelled(kit, rect, "check", kit.t("Procurar agora", "Check now"), icons::SEARCH).clicked() {
                    self.failure = None;
                    driver.check();
                }
            });
        }

        let card = Rect::from_min_size(area.min + vec2(0.0, 60.0), vec2(area.width(), 210.0));
        match &state {
            DriverState::Unsupported => {
                let help = kit.t("Esta aba só serve para placas da NVIDIA.", "This tab is only for NVIDIA graphics cards.");
                return explain(kit, card, icons::CARD, kit.t("Nenhuma placa NVIDIA encontrada", "No NVIDIA card found"), help);
            }
            DriverState::Idle => {
                let help = kit.t(
                    "O Rewindeck procura sozinho de tempos em tempos e avisa quando sai um driver novo.",
                    "Rewindeck checks on its own from time to time and tells you when a new driver is out.",
                );
                return explain(kit, card, icons::CARD, kit.t("Ainda não procurou", "Not checked yet"), help);
            }
            _ => {}
        }
        kit.fill(card, theme::PANEL);
        kit.fill(Rect::from_min_size(card.min, vec2(card.width(), 4.0)), theme::ACCENT);
        self.versions(kit, card, &state);
        self.action(kit, card, snapshot, driver, &state);
        if let Some(release) = release(&state) {
            notes(kit, Rect::from_min_max(pos2(area.left(), card.bottom() + 24.0), area.max), release);
        }
    }

    fn versions(&self, kit: &mut Kit, card: Rect, state: &DriverState) {
        let inside = card.min + vec2(24.0, 22.0);
        if let Some(installed) = &self.installed {
            line(kit, inside, 400.0, &installed.card, regular(16.0), theme::MUTED);
            line(kit, inside + vec2(0.0, 32.0), 180.0, kit.t("Instalado", "Installed"), regular(12.0), theme::MUTED);
            line(kit, inside + vec2(0.0, 50.0), 180.0, &installed.version, bold(28.0), theme::TEXT);
        }
        let Some(release) = release(state) else { return };
        line(kit, inside + vec2(200.0, 32.0), 200.0, kit.t("Mais recente", "Latest"), regular(12.0), theme::MUTED);
        let new = !matches!(state, DriverState::UpToDate { .. });
        let ink = if new { theme::ACCENT } else { theme::TEXT };
        line(kit, inside + vec2(200.0, 50.0), 200.0, &release.version, bold(28.0), ink);
        let size = release.bytes.map(|bytes| text::bytes(kit.language, bytes)).unwrap_or_default();
        let detail = [release.date.as_str(), size.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        let rect = Rect::from_min_size(inside + vec2(200.0, 92.0), vec2(280.0, 20.0));
        kit.elided(rect, Align2::LEFT_CENTER, &detail, regular(14.0), theme::MUTED, 1);
        kit.say(rect, &detail);
    }

    fn action(&mut self, kit: &mut Kit, card: Rect, snapshot: &Snapshot, driver: &mut dyn Driver, state: &DriverState) {
        let button = Rect::from_min_size(pos2(card.right() - BUTTON.x - 24.0, card.top() + 62.0), BUTTON);
        let below = Rect::from_min_size(card.min + vec2(24.0, 150.0), vec2(card.width() - 48.0, 46.0));
        match state {
            DriverState::Checking => {
                kit.text(button, Align2::CENTER_CENTER, kit.t("Procurando…", "Checking…"), regular(16.0), theme::TEXT);
            }
            DriverState::UpToDate { .. } => {
                pieces::message(kit, below, true, kit.t("Você já tem o driver mais recente.", "You already have the latest driver."));
            }
            DriverState::Available { .. } => {
                if kit.button(button, "download", kit.t("Baixar", "Download"), Weight::Main, 18.0).clicked() {
                    driver.download();
                }
                let note = kit.t(
                    "Baixa direto da NVIDIA e confere a assinatura dela. Nada é instalado sem você mandar.",
                    "Downloads straight from NVIDIA and checks its signature. Nothing is installed until you say so.",
                );
                kit.text(below, Align2::LEFT_TOP, note, regular(14.0), theme::MUTED);
            }
            DriverState::Downloading { received, total, .. } => {
                let part = if *total == 0 { 0.0 } else { *received as f32 / *total as f32 };
                let of = kit.t("de", "of");
                let caption = format!("{} {of} {}", text::bytes(kit.language, *received), text::bytes(kit.language, *total));
                pieces::progress(kit, Rect::from_min_size(below.min, vec2(below.width(), 6.0)), part);
                let label = Rect::from_min_size(below.min + vec2(0.0, 14.0), vec2(below.width(), 22.0));
                kit.text(label, Align2::LEFT_CENTER, &caption, regular(14.0), theme::TEXT);
                if kit.button(button, "cancel", kit.t("Cancelar", "Cancel"), Weight::Common, 16.0).clicked() {
                    driver.cancel();
                }
            }
            DriverState::Verifying { .. } => {
                let text = kit.t("Conferindo a assinatura da NVIDIA…", "Checking NVIDIA's signature…");
                kit.text(below, Align2::LEFT_TOP, text, regular(14.0), theme::TEXT);
            }
            DriverState::Ready { .. } => {
                let recording = snapshot.recording.is_some();
                kit.locked(recording, |kit| {
                    if kit.button(button, "install", kit.t("Instalar", "Install"), Weight::Main, 18.0).clicked() {
                        driver.install();
                    }
                });
                if recording {
                    let reason = kit.t("Pare a gravação para instalar o driver.", "Stop recording to install the driver.");
                    pieces::message(kit, below, false, reason);
                } else {
                    let note = kit.t(
                        "Abre o instalador da NVIDIA. A tela pisca no meio, e o Replay perde os minutos guardados.",
                        "Opens NVIDIA's installer. The screen flickers midway, and Replay loses the minutes it kept.",
                    );
                    kit.text(below, Align2::LEFT_TOP, note, regular(14.0), theme::MUTED);
                }
            }
            DriverState::Installing { .. } => {
                let note = kit.t("O instalador da NVIDIA está aberto. Siga por lá.", "NVIDIA's installer is open. Continue there.");
                pieces::message(kit, below, true, note);
            }
            DriverState::Failed(reason) => pieces::message(kit, below, false, reason),
            DriverState::Idle | DriverState::Unsupported => {}
        }
        if let Some(reason) = &self.failure {
            pieces::message(kit, Rect::from_min_size(card.right_top() + vec2(-420.0, 14.0), vec2(400.0, 40.0)), false, reason);
        }
    }
}

fn release(state: &DriverState) -> Option<&Release> {
    match state {
        DriverState::UpToDate { release, .. }
        | DriverState::Available { release, .. }
        | DriverState::Downloading { release, .. }
        | DriverState::Verifying { release }
        | DriverState::Ready { release }
        | DriverState::Installing { release } => Some(release),
        DriverState::Idle | DriverState::Checking | DriverState::Unsupported | DriverState::Failed(_) => None,
    }
}

fn notes(kit: &mut Kit, area: Rect, release: &Release) {
    if release.notes.trim().is_empty() {
        return;
    }
    line(kit, area.min, 400.0, kit.t("O que mudou", "What changed"), bold(18.0), theme::TEXT);
    let page = Rect::from_min_max(area.min + vec2(0.0, 36.0), area.max);
    kit.fill(page, theme::SIDEBAR);
    let inner = page.shrink2(vec2(20.0, 16.0));
    let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(inner).id_salt("notes"));
    ui.shrink_clip_rect(inner);
    ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show(&mut ui, |ui| {
        ui.set_width(inner.width() - 16.0);
        ui.add(egui::Label::new(egui::RichText::new(release.notes.trim()).font(regular(14.0)).color(theme::TEXT)).wrap());
    });
}
