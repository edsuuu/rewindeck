//! A troca de um atalho: esperar a combinação, conferir se ela pode e guardar. Serve à sobreposição e à janela.

use egui::{Event, Key, Modifiers, Ui};
use rewindeck_core::{
    hotkeys::{self, Action, Combo, Hotkeys},
    text::Language,
};

use crate::{kit::Kit, text};

#[derive(Debug, PartialEq)]
enum Problem {
    /// A combinação já é desta ação.
    Repeated(Combo, Action),
    Unsupported,
}

#[derive(Debug, Default)]
pub(crate) struct HotkeyEntry {
    waiting: Option<Action>,
    problem: Option<Problem>,
    /// Atalhos que o Windows recusou, com outro programa na frente.
    taken: Vec<Combo>,
    /// O primeiro clique em redefinir só pergunta: um clique sem querer apagaria todos.
    resetting: bool,
}

impl HotkeyEntry {
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn waits_for(&self, action: Action) -> bool {
        self.waiting == Some(action)
    }

    pub fn start(&mut self, action: Action) {
        (self.waiting, self.problem, self.resetting) = (Some(action), None, false);
    }

    /// Desiste. Devolve a ação que esperava.
    pub fn cancel(&mut self) -> Option<Action> {
        (self.problem, self.resetting) = (None, false);
        self.waiting.take()
    }

    /// A pessoa foi para outra página.
    pub fn forget_problem(&mut self) {
        (self.problem, self.resetting) = (None, false);
    }

    pub fn reset_name(&self, kit: &Kit) -> &'static str {
        if self.resetting { kit.t("Redefinir mesmo?", "Really reset?") } else { kit.t("Redefinir para padrões", "Reset to defaults") }
    }

    /// O botão de redefinir foi apertado. Só o segundo clique muda, e devolve verdadeiro.
    pub fn reset(&mut self, hotkeys: &mut Hotkeys) -> bool {
        self.resetting = !self.resetting;
        if self.resetting {
            return false;
        }
        *hotkeys = hotkeys::defaults();
        self.problem = None;
        true
    }

    pub fn reject(&mut self, combo: Combo) {
        if !self.taken.contains(&combo) {
            self.taken.push(combo);
        }
    }

    pub fn is_taken(&self, combo: &Combo) -> bool {
        self.taken.contains(combo)
    }

    /// A primeira tecla apertada depois do clique vira o atalho, se puder.
    pub fn read(&mut self, ui: &Ui, hotkeys: &mut Hotkeys) {
        let Some(action) = self.waiting else { return };
        let pressed = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, modifiers)) = pressed else { return };
        if key == Key::Backspace && !modifiers.any() {
            hotkeys.remove(&action);
            self.cancel();
            return;
        }
        let Some(combo) = combo(key, modifiers) else {
            self.problem = Some(Problem::Unsupported);
            return;
        };
        let owner = hotkeys.iter().find(|(owner, used)| **owner != action && **used == combo);
        if let Some((&owner, _)) = owner {
            self.problem = Some(Problem::Repeated(combo, owner));
            return;
        }
        // Trocada a tecla, a recusa antiga não vale mais.
        self.taken.retain(|taken| *taken != combo && Some(taken) != hotkeys.get(&action));
        hotkeys.insert(action, combo);
        self.cancel();
    }

    /// O que dizer agora, e se é um problema.
    pub fn message(&self, kit: &Kit) -> (bool, String) {
        match &self.problem {
            Some(Problem::Repeated(combo, action)) => {
                let (combo, owner) = (text::combo(combo), describe(kit, *action).to_lowercase());
                let message = match kit.language {
                    Language::Portuguese => format!("{combo} já serve para {owner}. Aperte outra combinação."),
                    Language::English => format!("{combo} is already used to {owner}. Press another combination."),
                };
                (true, message)
            }
            Some(Problem::Unsupported) => (true, kit.t("Esta tecla não pode ser atalho.", "This key can't be a shortcut.").into()),
            None if self.is_waiting() => {
                let message = kit.t(
                    "Aperte uma tecla ou combinação. Esc desiste e Backspace deixa sem tecla.",
                    "Press a key or combination. Esc gives up and Backspace clears it.",
                );
                (false, message.into())
            }
            None => (false, kit.t("Clique numa tecla para trocar.", "Click a shortcut to change it.").into()),
        }
    }

    /// Outro programa ficou com algum destes atalhos, ou um deles tira uma tecla de escrever dos outros programas.
    pub fn warning(&self, kit: &Kit, hotkeys: &Hotkeys) -> Option<&'static str> {
        if hotkeys.values().any(|combo| self.is_taken(combo)) {
            return Some(kit.t(
                "Em uso: outro programa pegou a tecla primeiro. Se for o NVIDIA App, mude lá ou aqui.",
                "In use: another program took the shortcut first. If it's NVIDIA App, change it there or here.",
            ));
        }
        hotkeys.values().any(writes).then(|| {
            kit.t(
                "Uma letra, um número ou o espaço sozinho deixa de funcionar nos jogos e no chat.",
                "A letter, a number or the space bar on its own stops working in games and chat.",
            )
        })
    }
}

/// O que está escrito na tecla de uma ação.
pub(crate) fn shown(kit: &Kit, combo: Option<&Combo>, waiting: bool) -> String {
    match combo {
        _ if waiting => kit.t("Aperte…", "Press…").to_owned(),
        Some(combo) => text::combo(combo),
        None => kit.t("Sem tecla", "None").to_owned(),
    }
}

pub(crate) fn key_of(action: Action) -> &'static str {
    match action {
        Action::Overlay => "overlay",
        Action::Record => "record",
        Action::SaveReplay => "save",
        Action::ToggleReplay => "replay",
        Action::FpsCounter => "fps",
        Action::Microphone => "microphone",
    }
}

pub(crate) fn describe(kit: &Kit, action: Action) -> &'static str {
    match action {
        Action::Overlay => kit.t("Abrir ou fechar a sobreposição", "Open or close the overlay"),
        Action::Record => kit.t("Começar ou parar a gravação", "Start or stop recording"),
        Action::SaveReplay => kit.t("Salvar o Replay", "Save the Replay"),
        Action::ToggleReplay => kit.t("Ligar ou desligar o Replay", "Turn Replay on or off"),
        Action::FpsCounter => kit.t("Mostrar ou esconder o FPS", "Show or hide FPS"),
        Action::Microphone => kit.t("Ligar ou desligar o microfone", "Turn the microphone on or off"),
    }
}

/// Tecla de escrever, sem nada que a separe do texto.
fn writes(combo: &Combo) -> bool {
    let typed = combo.key == "Space" || combo.key.starts_with("Key") || combo.key.starts_with("Digit");
    typed && !combo.control && !combo.alt
}

fn is_function(code: &str) -> bool {
    code.strip_prefix('F').is_some_and(|number| number.parse::<u8>().is_ok())
}

/// A combinação apertada, com a tecla pelo nome que o `global-hotkey` lê. `None`: tecla que não serve de atalho.
pub fn combo(key: Key, modifiers: Modifiers) -> Option<Combo> {
    key_code(key).map(|key| Combo { control: modifiers.ctrl, alt: modifiers.alt, shift: modifiers.shift, key })
}

/// Nome do W3C.
fn key_code(key: Key) -> Option<String> {
    let name = key.name();
    let code = match key {
        Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => format!("Arrow{name}"),
        Key::Insert | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Delete | Key::Space | Key::Pause | Key::ScrollLock => {
            name.to_owned()
        }
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() => format!("Key{name}"),
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_digit() => format!("Digit{name}"),
        _ if is_function(name) => name.to_owned(),
        _ => return None,
    };
    Some(code)
}
