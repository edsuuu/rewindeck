//! Os atalhos que valem com qualquer programa na frente.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use rewindeck_core::hotkeys::{Action, Combo, Hotkeys};

pub struct Registry {
    manager: GlobalHotKeyManager,
    actions: Arc<Mutex<BTreeMap<u32, Action>>>,
    registered: Vec<HotKey>,
    current: Hotkeys,
}

impl Registry {
    /// `press` roda na thread da janela. Uma por processo: o `global-hotkey` só guarda um destino para os eventos.
    pub fn new(press: impl Fn(Action) + Send + Sync + 'static) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|error| error.to_string())?;
        let actions = Arc::new(Mutex::new(BTreeMap::new()));
        let known = actions.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let action = known.lock().unwrap_or_else(PoisonError::into_inner).get(&event.id).copied();
            if let Some(action) = action.filter(|_| event.state == HotKeyState::Pressed) {
                tracing::info!("atalho apertado: {action:?}");
                press(action);
            }
        }));
        Ok(Self { manager, actions, registered: Vec::new(), current: Hotkeys::new() })
    }

    /// Passa a valer `wanted`, e só ele. Devolve as combinações que o sistema recusou: outro programa chegou antes.
    pub fn sync(&mut self, wanted: &Hotkeys) -> Vec<Combo> {
        if self.current == *wanted {
            return Vec::new();
        }
        for hotkey in self.registered.drain(..) {
            if let Err(error) = self.manager.unregister(hotkey) {
                tracing::warn!("soltar um atalho: {error}");
            }
        }
        self.current.clone_from(wanted);
        let mut actions = self.actions.lock().unwrap_or_else(PoisonError::into_inner);
        actions.clear();
        let mut refused = Vec::new();
        for (action, combo) in wanted {
            let registered =
                hotkey(combo).and_then(|hotkey| self.manager.register(hotkey).map(|()| hotkey).map_err(|error| error.to_string()));
            match registered {
                Ok(hotkey) => {
                    actions.insert(hotkey.id(), *action);
                    self.registered.push(hotkey);
                }
                Err(error) => {
                    tracing::warn!("atalho recusado: {error}");
                    refused.push(combo.clone());
                }
            }
        }
        // Quem joga corre com Shift e agacha com Ctrl. O sistema só entrega a combinação exata, então a tecla sozinha
        // precisa valer também com eles. Recusada, a principal continua valendo.
        for (action, held) in wanted.iter().flat_map(|(action, combo)| while_playing(combo).map(move |held| (action, held))) {
            if wanted.values().any(|combo| *combo == held) {
                continue;
            }
            if let Some(hotkey) = hotkey(&held).ok().filter(|hotkey| self.manager.register(*hotkey).is_ok()) {
                actions.insert(hotkey.id(), *action);
                self.registered.push(hotkey);
            }
        }
        refused
    }
}

/// A mesma tecla com o que a mão já segura no jogo. Só a que foi escolhida sozinha: as outras já pedem a combinação.
fn while_playing(combo: &Combo) -> impl Iterator<Item = Combo> + use<> {
    let alone = !(combo.control || combo.alt || combo.shift);
    let combo = combo.clone();
    [(false, true), (true, false), (true, true)].into_iter().filter(move |_| alone).map(move |(control, shift)| Combo {
        control,
        shift,
        ..combo.clone()
    })
}

fn hotkey(combo: &Combo) -> Result<HotKey, String> {
    let modifiers = [(combo.control, "Control+"), (combo.alt, "Alt+"), (combo.shift, "Shift+")];
    let text: String = modifiers.into_iter().filter(|(held, _)| *held).map(|(_, name)| name).chain([combo.key.as_str()]).collect();
    text.parse().map_err(|error: global_hotkey::hotkey::HotKeyParseError| error.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use eframe::egui::{Key, Modifiers};
    use global_hotkey::hotkey::{Code, Modifiers as Held};
    use rewindeck_core::hotkeys;

    use super::*;

    #[test]
    fn every_key_the_screen_accepts_is_one_the_system_knows() {
        let modifiers = Modifiers { alt: true, shift: true, ..Default::default() };
        let combos: Vec<_> = Key::ALL.iter().filter_map(|key| rewindeck_ui::combo(*key, modifiers)).collect();
        assert!(combos.len() > 60, "{}", combos.len());
        for combo in &combos {
            assert!(hotkey(combo).is_ok_and(|hotkey| hotkey.mods == Held::ALT | Held::SHIFT), "{combo:?}");
        }
    }

    #[test]
    fn the_defaults_are_the_ones_of_the_study() {
        let known: Vec<_> =
            hotkeys::defaults().values().map(|combo| hotkey(combo).unwrap()).map(|hotkey| (hotkey.mods, hotkey.key)).collect();
        let alt = Held::ALT;
        assert_eq!(known, [(alt, Code::KeyZ), (alt, Code::F9), (alt, Code::F10), (alt | Held::SHIFT, Code::F10), (alt, Code::F12)]);
    }

    #[test]
    fn only_a_key_chosen_alone_also_answers_with_shift_and_control() {
        let end = Combo { control: false, alt: false, shift: false, key: "End".into() };
        let held: Vec<_> = while_playing(&end).map(|combo| hotkey(&combo).unwrap().mods).collect();
        assert_eq!(held, [Held::SHIFT, Held::CONTROL, Held::CONTROL | Held::SHIFT]);
        assert_eq!(while_playing(&Combo { alt: true, ..end }).count(), 0);
    }

    #[test]
    fn a_key_that_does_not_exist_is_refused_without_panic() {
        for key in ["", "Tecla", "KeyZ+KeyY", "F99"] {
            assert!(hotkey(&Combo { control: false, alt: true, shift: false, key: key.into() }).is_err(), "{key}");
        }
    }
}
