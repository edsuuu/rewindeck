//! Uma mudança nos ajustes. A tela conhece só o retrato que tinha, e gravar esse retrato inteiro desfaria o que mudou depois dele.

use rewindeck_core::{
    contract::{Config, Request},
    hotkeys::{Action, Hotkeys},
};
use serde_json::{Map, Value};

use crate::bridge::Command;

pub struct Change {
    /// O que a tela via quando a pessoa mexeu.
    seen: Config,
    wanted: Config,
}

impl Change {
    pub fn new(seen: Config, wanted: Config) -> Self {
        Self { seen, wanted }
    }

    /// O pedido de uma tela que via `seen`.
    pub fn command(seen: &Config, request: Request) -> Command {
        match request {
            Request::Apply(wanted) => Command::Change(Box::new(Self::new(seen.clone(), *wanted))),
            request => Command::Request(request),
        }
    }

    /// Só o que a pessoa mudou, por cima do que vale agora.
    pub fn over(self, now: &Config) -> Config {
        let values = [now, &self.seen, &self.wanted].map(serde_json::to_value);
        let [Ok(Value::Object(mut now)), Ok(Value::Object(seen)), Ok(Value::Object(wanted))] = values else { return self.wanted };
        merge(&mut now, &seen, wanted);
        serde_json::from_value(Value::Object(now)).unwrap_or_else(|error| {
            tracing::error!("juntar os ajustes: {error}");
            self.wanted
        })
    }
}

fn merge(now: &mut Map<String, Value>, seen: &Map<String, Value>, wanted: Map<String, Value>) {
    now.retain(|name, _| wanted.contains_key(name) || !seen.contains_key(name));
    for (name, value) in wanted {
        let before = seen.get(&name);
        if before == Some(&value) {
            continue;
        }
        match (now.get_mut(&name), before, value) {
            (Some(Value::Object(now)), Some(Value::Object(seen)), Value::Object(wanted)) => merge(now, seen, wanted),
            (_, _, value) => _ = now.insert(name, value),
        }
    }
}

/// Os atalhos que mudaram, para o registro dizer quando foi e o que era antes.
pub fn log_hotkeys(before: &Hotkeys, after: &Hotkeys) {
    let name = |hotkeys: &Hotkeys, action| {
        hotkeys.get(&action).map_or("sem tecla".to_owned(), |combo| {
            let held = [(combo.control, "Ctrl+"), (combo.alt, "Alt+"), (combo.shift, "Shift+")];
            held.into_iter().filter(|(held, _)| *held).map(|(_, name)| name).chain([combo.key.as_str()]).collect()
        })
    };
    use Action::{FpsCounter, Microphone, Overlay, Record, SaveReplay, ToggleReplay};
    for action in [Overlay, Record, SaveReplay, ToggleReplay, FpsCounter, Microphone] {
        if before.get(&action) != after.get(&action) {
            tracing::info!("atalho trocado: {action:?}, de {} para {}", name(before, action), name(after, action));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use rewindeck_core::{hotkeys::Combo, size::Resolution};

    use super::*;

    fn end() -> Combo {
        Combo { control: false, alt: false, shift: false, key: "End".into() }
    }

    /// Trocar o atalho e logo depois outro ajuste, com o motor ocupado: o segundo pedido ainda traz o atalho antigo.
    #[test]
    fn a_change_made_on_an_old_picture_keeps_the_new_shortcut() {
        let seen = Config::default();
        let mut now = seen.clone();
        now.hotkeys.insert(Action::SaveReplay, end());
        let wanted = Config { bitrate_mbps: 115, resolution: Resolution::Lines(1440), ..seen.clone() };
        let merged = Change::new(seen.clone(), wanted).over(&now);
        assert_eq!((merged.bitrate_mbps, merged.resolution), (115, Resolution::Lines(1440)));
        assert_eq!(merged.hotkeys[&Action::SaveReplay], end());

        // Outra tecla mudada no retrato antigo muda só ela.
        let mut wanted = seen.clone();
        wanted.hotkeys.insert(Action::Record, Combo { key: "Home".into(), ..end() });
        wanted.hotkeys.remove(&Action::FpsCounter);
        let merged = Change::new(seen, wanted).over(&now);
        assert_eq!(merged.hotkeys[&Action::SaveReplay], end());
        assert_eq!(merged.hotkeys[&Action::Record].key, "Home");
        assert!(!merged.hotkeys.contains_key(&Action::FpsCounter));
    }

    #[test]
    fn with_an_up_to_date_picture_the_result_is_what_was_asked() {
        let seen = Config { resolution: Resolution::Lines(1080), ..Config::default() };
        let mut wanted = Config { resolution: Resolution::default(), fps: 144, ..seen.clone() };
        wanted.audio.microphone_volume = 0.35;
        wanted.indicators.fps = None;
        assert_eq!(Change::new(seen.clone(), wanted.clone()).over(&seen), wanted);
    }
}
