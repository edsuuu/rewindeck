//! Demonstração interativa dos mesmos avisos usados pelo aplicativo.
use std::time::{Duration, Instant};

use eframe::egui::{Align2, Button, Rect, RichText, Ui, pos2, vec2};
use rewindeck_core::contract::{Look, Notice};
use rewindeck_ui::{Notices, theme};

pub struct NoticeDemo {
    notices: Notices,
    since: Instant,
}

impl Default for NoticeDemo {
    fn default() -> Self {
        let mut notices = Notices::default();
        for notice in [
            Notice::ReplayOn,
            Notice::Failed { reason: "Demonstração: aviso grande, com a mensagem em mais linhas".into() },
            Notice::Failed {
                reason: "Demonstração: este aviso alto mostra uma mensagem maior, com quebra entre palavras e giro 3D ao trocar o conteúdo"
                    .into(),
            },
            Notice::RecordingStarted,
        ] {
            notices.push_flip(notice);
        }
        Self { notices, since: Instant::now() }
    }
}

impl NoticeDemo {
    /// Devolve verdadeiro quando o botão pede abrir/fechar a overlay.
    pub fn draw(&mut self, ui: &mut Ui, overlay_open: bool) -> bool {
        if self.since.elapsed() >= Duration::from_secs(22) {
            *self = Self::default();
        }
        let window = ui.ctx().content_rect();
        let center = window.center();
        if !overlay_open {
            ui.painter().text(
                center - vec2(0.0, 56.0),
                Align2::CENTER_CENTER,
                "Rewindeck · avisos GeForce",
                theme::bold(32.0),
                theme::TEXT,
            );
            ui.painter().text(center, Align2::CENTER_CENTER, "Pequeno → Grande → Alto → Gravação", theme::regular(24.0), theme::TEXT);
            ui.painter().text(
                center + vec2(0.0, 42.0),
                Align2::CENTER_CENTER,
                "Observe o canto superior direito: a troca acontece a cada 5 segundos.",
                theme::regular(18.0),
                theme::TEXT,
            );
        }
        let y = window.bottom() - 100.0;
        let button = |x, label: &str| {
            (Rect::from_min_size(pos2(x, y), vec2(280.0, 52.0)), Button::new(RichText::new(label).size(20.0)).fill(theme::BUTTON))
        };
        let (rect, widget) = button(center.x - 290.0, "Repetir sequência");
        if ui.put(rect, widget).clicked() {
            *self = Self::default();
        }
        let (rect, widget) = button(center.x + 10.0, if overlay_open { "Ocultar overlay" } else { "Ver overlay e ícones" });
        let toggle = ui.put(rect, widget).clicked();
        // Depois da overlay: o scrim não pode escurecer os avisos da demonstração.
        let look = Look::default();
        self.notices.prepare(ui, &look);
        self.notices.draw(ui, self.notices.layout().viewport(window), &look);
        toggle
    }
}
