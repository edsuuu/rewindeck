use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, de::IntoDeserializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    Overlay,
    Record,
    SaveReplay,
    ToggleReplay,
    FpsCounter,
    Microphone,
}

/// `key` usa os nomes do W3C (`KeyZ`, `F10`), os mesmos que o `global-hotkey` lê.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combo {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// Ação sem tecla não aparece no mapa: o microfone nasce assim.
pub type Hotkeys = BTreeMap<Action, Combo>;

/// Lê os atalhos guardados e deixa de lado os de ações que não existem mais: por causa de um deles, a pessoa perderia todos os ajustes.
pub(crate) fn known<'de, D: Deserializer<'de>>(source: D) -> Result<Hotkeys, D::Error> {
    let kept = BTreeMap::<String, Combo>::deserialize(source)?;
    let action = |name: String| Action::deserialize(IntoDeserializer::<serde::de::value::Error>::into_deserializer(name)).ok();
    Ok(kept.into_iter().filter_map(|(name, combo)| Some((action(name)?, combo))).collect())
}

pub fn defaults() -> Hotkeys {
    let alt = |key: &str| Combo { control: false, alt: true, shift: false, key: key.into() };
    BTreeMap::from([
        (Action::Overlay, alt("KeyZ")),
        (Action::Record, alt("F9")),
        (Action::SaveReplay, alt("F10")),
        (Action::ToggleReplay, Combo { shift: true, ..alt("F10") }),
        (Action::FpsCounter, alt("F12")),
    ])
}
