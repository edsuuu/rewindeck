use egui::{Align2, Color32, Rect, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    black::Verdict,
    contract::{CaptureStatus, Method, MethodChoice, NvFbcState},
};

use super::{Page, Screen, Turn};
use crate::{
    icons,
    kit::{Kit, State, Weight},
    monitors,
    nvfbc_entry::NvFbcEntry,
    text,
    theme::{self, bold, regular},
};

/// Faixa, fundo e título das telas de ajuste, com o bloco preto da seção à esquerda.
pub(super) fn panel(kit: &mut Kit, icon: &str, section: &str, title: &str) {
    let tile = kit.rect(340.0, 160.0, 240.0, 240.0);
    kit.fill(tile, theme::SELECTED);
    kit.text(kit.rect(348.0, 178.0, 224.0, 26.0), Align2::CENTER_CENTER, section, bold(18.0), theme::TEXT);
    kit.icon(tile.center() + vec2(0.0, 10.0), icon, 120.0, theme::TEXT);
    kit.fill(kit.rect(620.0, 160.0, 680.0, 782.0), theme::PANEL);
    kit.fill(kit.rect(620.0, 160.0, 680.0, 6.0), theme::ACCENT);
    kit.text(kit.rect(660.0, 204.0, 600.0, 26.0), Align2::LEFT_CENTER, title, bold(18.0), theme::TEXT);
}

/// Parágrafo dentro do painel.
pub(super) fn paragraph(kit: &mut Kit, y: f32, height: f32, text: &str, color: Color32) {
    kit.text(kit.rect(660.0, y, 600.0, height), Align2::LEFT_TOP, text, regular(16.0), color);
}

impl Screen {
    pub(super) fn settings(&mut self, kit: &mut Kit) {
        let section = kit.t("Configurações", "Settings");
        panel(kit, icons::GEAR, section, kit.t("Página principal", "Main page"));
        let items = [
            (Page::Indicators, icons::LAYOUT, kit.t("Indicadores na tela", "On-screen indicators"), ""),
            (Page::Hotkeys, icons::KEYBOARD, kit.t("Atalhos do teclado", "Keyboard shortcuts"), ""),
            (
                Page::Monitor,
                icons::MONITOR,
                kit.t("Monitor", "Monitor"),
                kit.t("Onde o Rewindeck aparece e o que ele grava", "Where Rewindeck shows up and what it records"),
            ),
            (
                Page::Recording,
                icons::VIDEO,
                kit.t("Captura de vídeo", "Video capture"),
                kit.t("Duração do Replay, qualidade e resolução", "Replay length, quality and resolution"),
            ),
            (Page::Audio, icons::WAVE, kit.t("Áudio", "Audio"), ""),
            (Page::Folders, icons::DISK, kit.t("Pastas", "Folders"), ""),
            (
                Page::Diagnostics,
                icons::WRENCH,
                kit.t("Diagnóstico de tela preta", "Black screen diagnostics"),
                kit.t("NvFBC em uso e os métodos do Windows lado a lado", "NvFBC in use and the Windows methods side by side"),
            ),
            (
                Page::Preferences,
                icons::SLIDERS,
                kit.t("Preferências", "Preferences"),
                kit.t("Idioma, movimento e fundo", "Language, motion and background"),
            ),
        ];
        for (slot, (page, icon, name, detail)) in items.into_iter().enumerate() {
            let rect = kit.rect(660.0, 248.0 + 84.0 * slot as f32, 580.0, 64.0);
            let state = State { value: (!detail.is_empty()).then_some(detail), ..Default::default() };
            let response = kit.control(page.key(), name, rect, Role::Button, state);
            kit.outline(rect);
            kit.icon(rect.min + vec2(37.0, 32.0), icon, 32.0, theme::TEXT);
            let (top, height) = if detail.is_empty() { (0.0, 64.0) } else { (11.0, 23.0) };
            let label = Rect::from_min_size(rect.min + vec2(65.0, top), vec2(505.0, height));
            kit.paint(label, Align2::LEFT_CENTER, name, regular(16.0), theme::TEXT);
            let below = Rect::from_min_size(rect.min + vec2(65.0, 34.0), vec2(505.0, 17.0));
            kit.paint(below, Align2::LEFT_CENTER, detail, regular(12.0), theme::MUTED);
            kit.ring(&response);
            if response.clicked() {
                self.go(page, page.key());
            }
        }
        if kit.side_button(0, "back", kit.t("Concluído", "Done"), Weight::Main).clicked() {
            self.back();
        }
    }

    pub(super) fn monitor_choice(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::MONITOR, kit.t("Configurações", "Settings"), kit.t("Monitor", "Monitor"));
        let mut below = 248.0;
        let connected = turn.shell.monitors();
        monitors::choose(kit, &mut turn.config, &connected, |kit, slot| {
            let top = 248.0 + 60.0 * slot as f32;
            below = top + 60.0;
            kit.rect(660.0, top, 600.0, 52.0)
        });
        let [applies, switching] = monitors::notes(kit);
        paragraph(kit, below + 16.0, 66.0, applies, theme::TEXT);
        paragraph(kit, below + 96.0, 66.0, switching, theme::MUTED);
        self.back_button(kit, 0);
    }

    pub(super) fn diagnostics(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let title = kit.t("Diagnóstico de tela preta", "Black screen diagnostics");
        panel(kit, icons::WRENCH, kit.t("Diagnóstico", "Diagnostics"), title);
        let capture = &turn.snapshot.capture;
        let choice = turn.config.capture.choice;

        let (icon, color, verdict) = verdict(kit, capture);
        kit.icon(kit.rect(660.0, 250.0, 32.0, 40.0).center(), icon, 28.0, color);
        kit.text(kit.rect(706.0, 248.0, 554.0, 44.0), Align2::LEFT_CENTER, verdict, regular(16.0), theme::TEXT);

        self.methods(kit, capture);

        if self.nvfbc.is_asking() {
            paragraph(kit, 500.0, 110.0, NvFbcEntry::warning(kit), theme::TEXT);
            if kit.side_button(0, "nvfbc confirm", kit.t("Ligar agora", "Turn on now"), Weight::Main).clicked() {
                self.nvfbc.confirm(turn.shell);
                self.focus = Some("nvfbc on".into());
            }
            if kit.side_button(1, "nvfbc cancel", kit.t("Cancelar", "Cancel"), Weight::Common).clicked() {
                self.nvfbc.cancel();
                self.focus = Some("nvfbc on".into());
            }
            return;
        }

        let nvidia = capture.nvfbc != NvFbcState::Unavailable || capture.method == Some(Method::NvFbc);
        let mode = match choice {
            MethodChoice::Auto => kit.t(
                "O NvFBC da NVIDIA é sempre o primeiro. Se o driver recusar, a gravação passa para os dois do Windows e troca entre eles quando só um fica preto.",
                "NVIDIA NvFBC always comes first. If the driver refuses, recording moves to the two from Windows, switching between them when only one goes black.",
            ),
            MethodChoice::Fixed(_) if nvidia => kit.t(
                "Você escolheu um método do Windows, e o NvFBC está de fora. Volte a ele no botão ao lado.",
                "You picked a Windows method, and NvFBC is left out. Go back to it with the button on the side.",
            ),
            MethodChoice::Fixed(_) => kit.t(
                "Você escolheu o método, e a troca automática está desligada. Volte ao automático se a tela sair preta.",
                "You picked the method, and automatic switching is off. Go back to automatic if the screen records as black.",
            ),
        };
        paragraph(kit, 500.0, 66.0, mode, theme::TEXT);
        let limits = kit.t(
            "Vídeo protegido, como o da Netflix, e janela que pede para não ser gravada saem pretos por regra do Windows e do serviço. Trocar de método não muda isso.",
            "Protected video, such as Netflix, and windows that ask not to be recorded come out black by rule of Windows and of the service. Switching methods doesn't change that.",
        );
        paragraph(kit, 582.0, 88.0, limits, theme::MUTED);
        if let Some(reason) = self.nvfbc.refusal() {
            kit.warning(kit.rect(660.0, 686.0, 600.0, 66.0), reason);
        }

        let mut slot = 0;
        if capture.nvfbc == NvFbcState::Off {
            if kit.side_button(slot, "nvfbc on", kit.t("Ligar o NvFBC", "Turn NvFBC on"), Weight::Main).clicked() {
                self.nvfbc.ask();
                self.focus = Some("nvfbc cancel".into());
            }
            slot += 1;
        }
        let weight = if slot == 0 { Weight::Main } else { Weight::Common };
        if kit.side_button(slot, "swap", kit.t("Trocar método", "Switch method"), weight).clicked() {
            let current = match choice {
                MethodChoice::Fixed(method) => method,
                MethodChoice::Auto => capture.method.unwrap_or(Method::Wgc),
            };
            turn.config.capture.choice = MethodChoice::Fixed(if current == Method::Wgc { Method::Dda } else { Method::Wgc });
        }
        kit.locked(choice == MethodChoice::Auto, |kit| {
            let name = if nvidia { kit.t("Voltar ao NvFBC", "Back to NvFBC") } else { kit.t("Voltar ao automático", "Back to automatic") };
            let response = kit.side_button(slot + 1, "auto", name, Weight::Common);
            if response.clicked() {
                turn.config.capture.choice = MethodChoice::Auto;
                self.focus = Some("swap".into());
            }
            let same = if nvidia {
                kit.t("O NvFBC já é o primeiro", "NvFBC already comes first")
            } else {
                kit.t("A troca automática já está ligada", "Automatic switching is already on")
            };
            response.on_disabled_hover_text(same);
        });
        self.back_button(kit, slot + 2);
    }

    /// Os três métodos lado a lado, com o da NVIDIA na frente. Ele não entra na comparação, e por isso não tem imagem.
    fn methods(&mut self, kit: &mut Kit, capture: &CaptureStatus) {
        let images = capture.probes.as_ref().map_or([None, None], |probes| self.textures.probes(kit.ui.ctx(), probes));
        for (slot, method) in [Method::NvFbc, Method::Wgc, Method::Dda].into_iter().enumerate() {
            let x = 660.0 + 204.0 * slot as f32;
            let in_use = capture.method == Some(method);
            let frame = kit.rect(x, 312.0, 192.0, 108.0);
            kit.fill(frame, theme::FIELD);
            let color = if in_use { theme::ACCENT } else { theme::MUTED };
            let state = match slot.checked_sub(1) {
                None => {
                    kit.icon(frame.center(), icons::CARD, 44.0, color);
                    NvFbcEntry::state(kit, capture)
                }
                Some(probe) => {
                    let empty = kit.t("Sem imagem ainda", "No image yet");
                    let mut described = empty;
                    if let Some(texture) = images[probe] {
                        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        kit.ui.painter().image(texture, frame, whole, Color32::WHITE);
                        described = kit.t("Imagem da última comparação", "Image from the last comparison");
                    } else {
                        kit.paint(frame, Align2::CENTER_CENTER, empty, regular(14.0), theme::MUTED);
                    }
                    kit.say(frame, &format!("{}: {described}", text::method(method)));
                    let protected = capture.probes.as_ref().is_some_and(|probes| probes[probe].protected);
                    match (in_use, protected) {
                        (true, true) => kit.t("Em uso, com parte protegida", "In use, partly protected"),
                        (true, false) => kit.t("Em uso", "In use"),
                        (false, true) => kit.t("Com parte protegida", "Partly protected"),
                        (false, false) => kit.t("Em espera", "Standing by"),
                    }
                }
            };
            if in_use {
                kit.fill(kit.rect(x, 420.0, 192.0, 3.0), theme::ACCENT);
            }
            kit.text(kit.rect(x, 430.0, 196.0, 22.0), Align2::LEFT_CENTER, text::method(method), bold(14.0), theme::TEXT);
            kit.text(kit.rect(x, 452.0, 196.0, 20.0), Align2::LEFT_CENTER, state, regular(12.0), color);
        }
    }
}

/// O que a comparação dos métodos concluiu: ícone, cor e frase.
pub(crate) fn verdict(kit: &Kit, capture: &CaptureStatus) -> (&'static str, Color32, &'static str) {
    match (capture.verdict, &capture.probes) {
        _ if capture.method == Some(Method::NvFbc) => (
            icons::GAUGE,
            theme::MUTED,
            kit.t("NvFBC em uso. Os indicadores e avisos aparecem no vídeo.", "NvFBC in use. Badges and notices show up in the video."),
        ),
        _ if capture.nvfbc == NvFbcState::Off => (
            icons::WARNING,
            theme::WARN,
            kit.t(
                "O NvFBC está desligado no driver da NVIDIA. Trocar de driver costuma fazer isso.",
                "NvFBC is off in the NVIDIA driver. Changing drivers usually does that.",
            ),
        ),
        _ if capture.nvfbc == NvFbcState::Blocked && capture.choice == MethodChoice::Auto => (
            icons::WARNING,
            theme::WARN,
            kit.t(
                "Uma janela que pede para não ser gravada parou o NvFBC. Ele volta sozinho quando ela sair.",
                "A window that asks not to be recorded stopped NvFBC. It comes back by itself once the window is gone.",
            ),
        ),
        (Verdict::NotChecked, _) if capture.method.is_none() => (
            icons::GAUGE,
            theme::MUTED,
            kit.t("Ligue o Replay ou grave para comparar os dois métodos.", "Turn Replay on or record to compare both methods."),
        ),
        (Verdict::NotChecked, _) | (_, None) => {
            (icons::GAUGE, theme::MUTED, kit.t("Comparando os dois métodos…", "Comparing both methods…"))
        }
        (Verdict::Same, _) => (
            icons::CHECK,
            theme::ACCENT,
            kit.t("O método em uso mostra tudo o que o outro mostra.", "The method in use shows everything the other one shows."),
        ),
        (Verdict::Hole, _) => (
            icons::WARNING,
            theme::WARN,
            kit.t("O método em uso tem uma parte preta que o outro não tem.", "The method in use has a black area the other one doesn't."),
        ),
        (Verdict::AllBlack, _) => (
            icons::WARNING,
            theme::WARN,
            kit.t("O método em uso está todo preto, e o outro não.", "The method in use is all black, and the other one isn't."),
        ),
        (Verdict::Protected, _) => (
            icons::WARNING,
            theme::WARN,
            kit.t(
                "O Windows escondeu conteúdo protegido. Ele sai preto em qualquer método, e o resto continua gravando.",
                "Windows hid protected content. It records as black with any method, and everything else keeps recording.",
            ),
        ),
    }
}
