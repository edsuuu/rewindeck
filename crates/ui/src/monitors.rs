//! A escolha do monitor, igual na sobreposição e na janela do programa.

use egui::Rect;
use rewindeck_core::contract::{Config, MonitorChoice};

use crate::{kit::Kit, shell::Monitor};

/// Mais que isto não cabe na sobreposição.
const MOST: usize = 8;

/// Uma linha por monitor, na ordem: a do principal, os ligados, e o escolhido que está desligado.
fn rows(kit: &Kit, chosen: Option<&MonitorChoice>, monitors: &[Monitor]) -> Vec<(Option<MonitorChoice>, String)> {
    let mut rows = vec![(None, kit.t("Principal do Windows", "Windows main monitor").to_owned())];
    for Monitor { choice, size: (width, height), primary } in monitors.iter().take(MOST - 2) {
        let main = if *primary { kit.t(", o principal agora", ", the main one now") } else { "" };
        rows.push((Some(choice.clone()), format!("{}: {width} × {height}{main}", choice.name)));
    }
    if let Some(choice) = chosen.filter(|chosen| !rows.iter().any(|(row, _)| row.as_ref().is_some_and(|row| row.id == chosen.id))) {
        rows.push((Some(choice.clone()), format!("{}: {}", choice.name, kit.t("desligado", "disconnected"))));
    }
    rows
}

/// Desenha as linhas onde `place` disser e muda a escolha.
pub(crate) fn choose(kit: &mut Kit, config: &mut Config, monitors: &[Monitor], mut place: impl FnMut(&Kit, usize) -> Rect) {
    for (slot, (row, name)) in rows(kit, config.monitor.as_ref(), monitors).into_iter().enumerate() {
        let id = |choice: &Option<MonitorChoice>| choice.as_ref().map(|choice| choice.id.clone());
        let key = format!("monitor {}", id(&row).unwrap_or_default());
        let rect = place(kit, slot);
        if kit.choice(rect, &key, &name, None, id(&row) == id(&config.monitor)) {
            config.monitor = row;
        }
    }
}

/// O que a escolha vale, e o que acontece com o que está ligado.
pub(crate) fn notes(kit: &Kit) -> [&'static str; 2] {
    [
        kit.t(
            "Vale para a sobreposição, os indicadores, os avisos e a gravação. Se o escolhido for desligado, o principal fica no lugar até ele voltar.",
            "Applies to the overlay, the badges, the notices and the recording. If the chosen one is disconnected, the main one takes over until it is back.",
        ),
        kit.t(
            "Trocar com o Replay ligado começa o Replay de novo. Uma gravação em curso é salva e continua em outro arquivo.",
            "Switching with Replay on starts Replay over. A recording in progress is saved and goes on in another file.",
        ),
    ]
}
