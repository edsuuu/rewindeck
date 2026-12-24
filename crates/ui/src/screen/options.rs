use egui::{Align2, Rect, Stroke, StrokeKind, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    contract::{Backdrop, Corner, Renderer, Snapshot},
    hotkeys::{self, Action},
    size::{Quality, Resolution},
    text::Language,
};

use super::{
    Screen, Turn,
    settings::{panel, paragraph},
};
use crate::{
    badges::Badge,
    hotkey_entry::{self, describe},
    icons,
    kit::{Kit, Range, State, Weight},
    shell::{Folder, Fps, FpsSource},
    text,
    theme::{self, bold, regular},
};

/// Alturas oferecidas. 8K fica de fora: o H.264, padrão da v1, não chega lá.
pub(crate) const LINES: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];
pub(crate) const PERCENT: [(u32, &str); 11] =
    [(0, "0"), (10, "10"), (20, "20"), (30, "30"), (40, "40"), (50, "50"), (60, "60"), (70, "70"), (80, "80"), (90, "90"), (100, "100")];

pub(crate) fn preset(quality: Quality) -> Option<u32> {
    match quality {
        Quality::Low => Some(15),
        Quality::Medium => Some(25),
        Quality::High => Some(50),
        Quality::Custom => None,
    }
}

impl Screen {
    pub(super) fn recording(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::VIDEO, kit.t("Configurações", "Settings"), kit.t("Captura de vídeo", "Video capture"));
        let running = turn.running();
        let y = lock_warning(kit, turn, 246.0);
        let picking = self.picking_resolution;
        kit.locked(running || picking, |kit| self.recording_options(kit, turn, y));
        if picking {
            self.resolutions(kit, turn, y + 249.0);
        }
        kit.locked(picking, |kit| self.back_button(kit, 0));
    }

    fn recording_options(&mut self, kit: &mut Kit, turn: &mut Turn, y: f32) {
        let config = &mut turn.config;
        let label = |kit: &mut Kit, x: f32, y: f32, text: &str| {
            let ink = kit.ink();
            kit.text(kit.rect(x, y, 280.0, 22.0), Align2::LEFT_CENTER, text, regular(16.0), ink);
        };

        label(kit, 660.0, y, kit.t("Duração do Replay:", "Replay length:"));
        let megabits = u64::from(config.replay_seconds) * u64::from(config.bitrate_mbps);
        let size = text::bytes(kit.language, megabits * 1_000_000 / 8);
        let caption = format!("{} ({size})", text::duration(kit.language, config.replay_seconds));
        let range = Range {
            key: "duration",
            name: kit.t("Duração do Replay", "Replay length"),
            min: 15,
            max: 1800,
            step: 15,
            stride: 15,
            caption: &caption,
        };
        let marks = [(15, "15 s"), (300, "5"), (600, "10"), (900, "15"), (1200, "20"), (1500, "25"), (1800, "30 min")];
        kit.slider(kit.rect(660.0, y + 39.0, 600.0, 2.0), &range, &marks, &mut config.replay_seconds);

        label(kit, 660.0, y + 98.0, kit.t("Qualidade:", "Quality:"));
        let qualities = [
            (Quality::Low, "low", icons::LOW, kit.t("Baixa", "Low")),
            (Quality::Medium, "medium", icons::MEDIUM, kit.t("Média", "Medium")),
            (Quality::High, "high", icons::HIGH, kit.t("Alta", "High")),
            (Quality::Custom, "custom", icons::WRENCH, kit.t("Personalizada", "Custom")),
        ];
        for (slot, (quality, key, icon, name)) in qualities.into_iter().enumerate() {
            let rect = kit.rect(660.0 + 150.0 * slot as f32, y + 125.0, 150.0, 76.0);
            if kit.choice(rect, key, name, Some(icon), config.quality == quality) {
                config.quality = quality;
                config.bitrate_mbps = preset(quality).unwrap_or(config.bitrate_mbps);
            }
        }

        label(kit, 660.0, y + 222.0, kit.t("Resolução:", "Resolution:"));
        let rect = kit.rect(660.0, y + 249.0, 280.0, 49.0);
        let value = resolution_name(kit, config.resolution);
        let state = State { value: Some(&value), ..Default::default() };
        let response = kit.control("resolution", kit.t("Resolução", "Resolution"), rect, Role::ComboBox, state);
        kit.fill(rect, if response.hovered() { theme::SELECTED } else { theme::FIELD });
        kit.paint(rect.shrink2(vec2(14.0, 0.0)), Align2::LEFT_CENTER, &value, regular(16.0), kit.ink());
        kit.icon(pos2(rect.right() - 20.0, rect.center().y), icons::DOWN, 14.0, kit.ink());
        kit.ring(&response);
        if response.clicked() {
            self.picking_resolution = true;
            self.focus = Some(resolution_key(config.resolution));
        }

        label(kit, 980.0, y + 222.0, kit.t("Quadros por segundo:", "Frames per second:"));
        for (slot, fps) in [30, 60, 120].into_iter().enumerate() {
            let rect = kit.rect(980.0 + 96.0 * slot as f32, y + 249.0, 88.0, 49.0);
            if kit.choice(rect, &format!("fps {fps}"), &fps.to_string(), None, config.fps == fps) {
                config.fps = fps;
            }
        }

        label(kit, 660.0, y + 319.0, kit.t("Taxa de bits:", "Bitrate:"));
        let caption = format!("{} Mbps", config.bitrate_mbps);
        let name = kit.t("Taxa de bits", "Bitrate");
        let range = Range { key: "bitrate", name, min: 10, max: 130, step: 5, stride: 5, caption: &caption };
        let numbers: Vec<(u32, String)> = (10..=130).step_by(10).map(|mark| (mark, mark.to_string())).collect();
        let marks: Vec<(u32, &str)> = numbers.iter().map(|(mark, label)| (*mark, label.as_str())).collect();
        if kit.slider(kit.rect(660.0, y + 358.0, 600.0, 2.0), &range, &marks, &mut config.bitrate_mbps) {
            config.quality = Quality::Custom;
        }
        let note = kit.t(
            "Mais quadros e mais resolução pedem uma taxa maior para a imagem não borrar.",
            "More frames and more resolution need a higher bitrate to keep the image sharp.",
        );
        kit.text(kit.rect(660.0, y + 424.0, 600.0, 18.0), Align2::LEFT_CENTER, note, regular(12.0), theme::MUTED);
    }

    /// Lista aberta por cima do painel. O resto espera a escolha.
    fn resolutions(&mut self, kit: &mut Kit, turn: &mut Turn, y: f32) {
        let options = [Resolution::Native].into_iter().chain(LINES.map(Resolution::Lines));
        for (slot, option) in options.enumerate() {
            let rect = kit.rect(660.0, y + 49.0 + 44.0 * slot as f32, 280.0, 44.0);
            let name = resolution_name(kit, option);
            let selected = option == turn.config.resolution;
            let state = State { selected: Some(selected), ..Default::default() };
            let response = kit.control(&resolution_key(option), &name, rect, Role::ListBoxOption, state);
            kit.fill(rect, if response.hovered() { theme::BUTTON } else { theme::SELECTED });
            let ink = if selected { theme::ACCENT } else { theme::TEXT };
            kit.paint(rect.shrink2(vec2(14.0, 0.0)), Align2::LEFT_CENTER, &name, regular(16.0), ink);
            kit.ring(&response);
            if response.clicked() {
                turn.config.resolution = option;
                self.picking_resolution = false;
                self.focus = Some("resolution".into());
            }
        }
        let list = kit.rect(660.0, y, 280.0, 49.0 + 44.0 * (LINES.len() + 1) as f32);
        let outside = kit.ui.input(|input| input.pointer.any_click() && input.pointer.interact_pos().is_some_and(|at| !list.contains(at)));
        if outside {
            self.picking_resolution = false;
        }
    }

    pub(super) fn audio(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::WAVE, kit.t("Configurações", "Settings"), kit.t("Áudio", "Audio"));
        let running = turn.running();
        let audio = &mut turn.config.audio;

        heading(kit, 256.0, kit.t("Sons do sistema", "System sounds"));
        volume(kit, 303.0, "system", kit.t("Volume do sistema", "System volume"), &mut audio.system_volume);

        heading(kit, 372.0, kit.t("Microfone", "Microphone"));
        let name = kit.t("Gravar o microfone", "Record the microphone");
        kit.toggle(kit.rect(680.0, 406.0, 580.0, 48.0), "microphone", name, &mut audio.microphone);
        kit.locked(!audio.microphone, |kit| {
            volume(kit, 492.0, "voice", kit.t("Volume do microfone", "Microphone volume"), &mut audio.microphone_volume);
            line_label(kit, 562.0, kit.t("Reforço:", "Boost:"));
            let mut boost = audio.microphone_boost_db.clamp(0.0, 20.0).round() as u32;
            let caption = format!("+{boost} dB");
            let name = kit.t("Reforço do microfone", "Microphone boost");
            let range = Range { key: "boost", name, min: 0, max: 20, step: 1, stride: 1, caption: &caption };
            let marks = [(0, "0"), (5, "5"), (10, "10"), (15, "15"), (20, "20")];
            if kit.slider(kit.rect(810.0, 573.0, 450.0, 2.0), &range, &marks, &mut boost) {
                audio.microphone_boost_db = boost as f32;
            }
        });
        if !audio.microphone {
            let hint = kit.t("Ligue o microfone para mudar o volume e o reforço.", "Turn the microphone on to change volume and boost.");
            kit.text(kit.rect(680.0, 624.0, 580.0, 18.0), Align2::LEFT_CENTER, hint, regular(12.0), theme::MUTED);
        }

        heading(kit, 662.0, kit.t("Trilhas de som", "Audio tracks"));
        kit.locked(running, |kit| {
            let separate = audio.separate_tracks;
            if kit.choice(kit.rect(680.0, 696.0, 280.0, 49.0), "one", kit.t("Uma trilha", "One track"), None, !separate) {
                audio.separate_tracks = false;
            }
            let name = kit.t("Trilhas separadas", "Separate tracks");
            if kit.choice(kit.rect(980.0, 696.0, 280.0, 49.0), "separate", name, None, separate) {
                audio.separate_tracks = true;
            }
        });
        if running {
            let reason = kit.t(
                "Pare a gravação e desligue o Replay para mudar as trilhas.",
                "Stop recording and turn Replay off to change the tracks.",
            );
            kit.warning(kit.rect(680.0, 760.0, 580.0, 44.0), reason);
        } else {
            let note = kit.t(
                "Separadas, o sistema e o microfone ficam cada um na sua trilha, para editar depois. Muitos tocadores só tocam a primeira.",
                "When separate, system and microphone each get their own track for editing. Many players only play the first one.",
            );
            kit.text(kit.rect(680.0, 757.0, 580.0, 36.0), Align2::LEFT_TOP, note, regular(12.0), theme::MUTED);
        }
        self.back_button(kit, 0);
    }

    pub(super) fn folders(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::DISK, kit.t("Configurações", "Settings"), kit.t("Pastas", "Folders"));
        let y = lock_warning(kit, turn, 246.0);
        let folders = [
            (
                Folder::Temporary,
                kit.t("Arquivos temporários", "Temporary files"),
                kit.t(
                    "O Replay guarda aqui os últimos minutos e apaga sozinho. Prefira o disco mais rápido.",
                    "Replay keeps the last minutes here and cleans up by itself. Prefer your fastest disk.",
                ),
            ),
            (Folder::Videos, kit.t("Vídeos", "Videos"), kit.t("Gravações e replays salvos.", "Recordings and saved replays.")),
        ];
        kit.locked(turn.running(), |kit| {
            for (slot, (folder, name, note)) in folders.into_iter().enumerate() {
                let y = y + 130.0 * slot as f32;
                let ink = kit.ink();
                kit.text(kit.rect(660.0, y, 600.0, 22.0), Align2::LEFT_CENTER, name, regular(16.0), ink);
                let chosen = match folder {
                    Folder::Temporary => &mut turn.config.folders.temporary,
                    Folder::Videos => &mut turn.config.folders.videos,
                };
                let path = chosen.clone().unwrap_or_else(|| turn.shell.folder(folder)).display().to_string();
                let field = kit.rect(660.0, y + 27.0, 498.0, 46.0);
                kit.fill(field, theme::FIELD);
                kit.elided(field.shrink2(vec2(13.0, 0.0)), Align2::LEFT_CENTER, &path, regular(16.0), kit.ink(), 1);
                kit.say(field, &path);

                let buttons = [1168.0, 1219.0].map(|x| kit.rect(x, y + 27.0, 41.0, 46.0));
                buttons.iter().for_each(|&button| kit.outline(button));
                let choose = format!("{}: {name}", kit.t("Escolher pasta", "Choose folder"));
                if kit.icon_button(buttons[0], &format!("choose {slot}"), &choose, icons::FOLDER).clicked()
                    && let Some(path) = turn.shell.choose_folder(folder)
                {
                    *chosen = Some(path);
                }
                let has_choice = chosen.is_some();
                kit.locked(!has_choice, |kit| {
                    let reset = format!("{}: {name}", kit.t("Usar a pasta do Windows", "Use the Windows folder"));
                    let response = kit.icon_button(buttons[1], &format!("reset {slot}"), &reset, icons::UNDO);
                    if response.clicked() {
                        *chosen = None;
                        self.focus = Some(format!("choose {slot}"));
                    }
                    response.on_disabled_hover_text(kit.t("Já é a pasta do Windows", "Already the Windows folder"));
                });
                kit.text(kit.rect(660.0, y + 78.0, 600.0, 18.0), Align2::LEFT_CENTER, note, regular(12.0), theme::MUTED);
            }
        });
        self.back_button(kit, 0);
    }

    pub(super) fn hotkeys(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::KEYBOARD, kit.t("Configurações", "Settings"), kit.t("Atalhos do teclado", "Keyboard shortcuts"));
        self.hotkeys.read(kit.ui, &mut turn.config.hotkeys);

        let mut y = 246.0;
        let general = [Action::Overlay, Action::Microphone, Action::FpsCounter];
        let record = [Action::Record, Action::ToggleReplay, Action::SaveReplay];
        let groups = [(kit.t("Geral", "General"), &general[..]), (kit.t("Gravação", "Recording"), &record)];
        for (group, actions) in groups {
            kit.text(kit.rect(660.0, y, 600.0, 22.0), Align2::LEFT_CENTER, group, bold(16.0), theme::TEXT);
            y += 26.0;
            for &action in actions {
                self.hotkey_row(kit, turn, y, action);
                y += 52.0;
            }
            y += 6.0;
        }

        let area = kit.rect(660.0, 742.0, 600.0, 44.0);
        match self.hotkeys.message(kit) {
            (true, message) => kit.warning(area, &message),
            (false, message) => kit.text(area, Align2::LEFT_CENTER, &message, regular(16.0), theme::MUTED),
        }
        if let Some(message) = self.hotkeys.taken_warning(kit, &turn.config.hotkeys) {
            kit.warning(kit.rect(660.0, 794.0, 600.0, 44.0), message);
        }

        kit.locked(self.hotkeys.is_waiting(), |kit| {
            self.back_button(kit, 0);
            let same = turn.config.hotkeys == hotkeys::defaults();
            kit.locked(same, |kit| {
                let response = kit.side_button(1, "defaults", kit.t("Redefinir para padrões", "Reset to defaults"), Weight::Common);
                if response.clicked() {
                    turn.config.hotkeys = hotkeys::defaults();
                    self.hotkeys.forget_problem();
                    self.focus = Some("back".into());
                }
                response.on_disabled_hover_text(kit.t("Já são os padrões", "Already the defaults"));
            });
        });
    }

    fn hotkey_row(&mut self, kit: &mut Kit, turn: &Turn, y: f32, action: Action) {
        let rect = kit.rect(680.0, y, 174.0, 42.0);
        let combo = turn.config.hotkeys.get(&action);
        let waiting = self.hotkeys.waits_for(action);
        let taken = combo.is_some_and(|combo| self.hotkeys.is_taken(combo));
        let shown = hotkey_entry::shown(kit, combo, waiting);
        let key = hotkey_entry::key_of(action);
        let name = describe(kit, action);
        let response = kit.control(key, name, rect, Role::Button, State { value: Some(&shown), ..Default::default() });
        kit.fill(rect, if waiting || response.hovered() { theme::SELECTED } else { theme::PANEL });
        kit.outline(rect);
        let ink = match combo {
            _ if waiting => theme::ACCENT,
            Some(_) => theme::TEXT,
            None => theme::MUTED,
        };
        kit.paint(rect.shrink(4.0), Align2::CENTER_CENTER, &shown, regular(16.0), ink);
        if waiting {
            // Esperar a tecla não pode soltar o foco: seta e Tab também são teclas.
            let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            kit.ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
        }
        kit.ring(&response);
        kit.paint(kit.rect(877.0, y, 290.0, 42.0), Align2::LEFT_CENTER, name, regular(16.0), theme::TEXT);
        if taken && !waiting {
            kit.text(kit.rect(1170.0, y, 90.0, 42.0), Align2::RIGHT_CENTER, kit.t("Em uso", "In use"), bold(16.0), theme::WARN);
        }
        if response.clicked() && !waiting {
            self.hotkeys.start(action);
            response.request_focus();
        }
    }

    pub(super) fn indicators(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let title = kit.t("Indicadores na tela", "On-screen indicators");
        panel(kit, icons::LAYOUT, kit.t("Configurações", "Settings"), title);
        let badges = [(Badge::Status, "status", kit.t("Estado", "Status")), (Badge::Fps, "fps", "FPS")];
        for (slot, (badge, key, name)) in badges.into_iter().enumerate() {
            if kit.choice(kit.rect(660.0, 248.0 + 56.0 * slot as f32, 140.0, 48.0), key, name, None, self.placing == badge) {
                self.placing = badge;
            }
        }
        let indicators = &mut turn.config.indicators;
        let corner = if self.placing == Badge::Status { &mut indicators.status } else { &mut indicators.fps };
        kit.text(kit.rect(820.0, 248.0, 146.0, 26.0), Align2::LEFT_CENTER, kit.t("Posição:", "Position:"), regular(16.0), theme::TEXT);
        let corners = [
            (Corner::TopLeft, "top left", kit.t("Canto superior esquerdo", "Top left corner")),
            (Corner::TopRight, "top right", kit.t("Canto superior direito", "Top right corner")),
            (Corner::BottomLeft, "bottom left", kit.t("Canto inferior esquerdo", "Bottom left corner")),
            (Corner::BottomRight, "bottom right", kit.t("Canto inferior direito", "Bottom right corner")),
        ];
        for (slot, (option, key, name)) in corners.into_iter().enumerate() {
            let (column, line) = ((slot % 2) as f32, (slot / 2) as f32);
            let rect = kit.rect(820.0 + 74.0 * column, 278.0 + 43.0 * line, 72.0, 41.0);
            let selected = *corner == Some(option);
            let response = kit.control(key, name, rect, Role::RadioButton, State { selected: Some(selected), ..Default::default() });
            let lift = if response.hovered() { 0.12 } else { 0.0 };
            kit.fill(rect, if selected { theme::ACCENT } else { theme::BUTTON }.lerp_to_gamma(egui::Color32::WHITE, lift));
            if response.has_focus() {
                let color = if selected { theme::TEXT } else { theme::ACCENT };
                kit.ui.painter().rect_stroke(rect, 0.0, Stroke::new(3.0, color), StrokeKind::Inside);
            }
            if response.clicked() {
                *corner = Some(option);
            }
        }
        let off = corner.is_none();
        if kit.choice(kit.rect(820.0, 374.0, 146.0, 56.0), "off", kit.t("Desligado", "Off"), None, off) {
            *corner = None;
        }
        self.monitor(kit, turn);

        let warning = turn.config.indicators.status.is_none();
        if warning {
            let message = kit.t(
                "Sem o indicador de estado, só dá para saber que está gravando ao abrir esta sobreposição.",
                "Without the status indicator, you can only tell it's recording by opening this overlay.",
            );
            kit.warning(kit.rect(660.0, 480.0, 600.0, 44.0), message);
        }
        let y = if warning { 544.0 } else { 484.0 };
        let source = fps_source(kit, turn.shell.fps());
        paragraph(kit, y, 66.0, source, theme::MUTED);
        self.back_button(kit, 0);
    }

    /// Prévia num monitor, com os dois indicadores ligados.
    fn monitor(&mut self, kit: &mut Kit, turn: &Turn) {
        kit.fill(kit.rect(981.0, 248.0, 1.0, 204.0), theme::SELECTED);
        let frame = kit.rect(998.0, 248.0, 262.0, 154.0);
        kit.fill(frame, theme::SELECTED);
        kit.fill(kit.rect(1106.0, 402.0, 46.0, 28.0), theme::SELECTED);
        kit.fill(kit.rect(1074.0, 430.0, 110.0, 8.0), theme::SELECTED);
        let glass = frame.shrink(6.0);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let scene = self.textures.preview(kit.ui.ctx());
        kit.ui.painter().image(scene, glass, whole, egui::Color32::WHITE);
        let mut example = rewindeck_core::contract::Snapshot { config: turn.config.clone(), ..Default::default() };
        example.replay = Some(0);
        for (badge, rect) in crate::badges(glass, &example) {
            crate::draw_badge(kit.ui, rect, badge, &example, turn.shell.fps());
        }
    }

    pub(super) fn preferences(&mut self, kit: &mut Kit, turn: &mut Turn) {
        panel(kit, icons::SLIDERS, kit.t("Configurações", "Settings"), kit.t("Preferências", "Preferences"));
        let look = &mut turn.config.look;
        let label = |kit: &mut Kit, y: f32, text: &str| {
            kit.text(kit.rect(660.0, y, 600.0, 22.0), Align2::LEFT_CENTER, text, regular(16.0), theme::TEXT);
        };
        let note = |kit: &mut Kit, y: f32, text: &str| {
            kit.text(kit.rect(660.0, y, 600.0, 18.0), Align2::LEFT_CENTER, text, regular(12.0), theme::MUTED);
        };
        let sides = |kit: &Kit, y: f32| [660.0, 980.0].map(|x| kit.rect(x, y, 280.0, 49.0));

        label(kit, 250.0, kit.t("Idioma:", "Language:"));
        let [left, right] = sides(kit, 277.0);
        if kit.choice(left, "portuguese", "Português", None, look.language == Language::Portuguese) {
            look.language = Language::Portuguese;
        }
        if kit.choice(right, "english", "English", None, look.language == Language::English) {
            look.language = Language::English;
        }

        let name = kit.t("Reduzir movimento: os avisos só aparecem", "Reduce motion: notices just appear");
        kit.toggle(kit.rect(660.0, 350.0, 600.0, 56.0), "motion", name, &mut look.reduce_motion);

        label(kit, 430.0, kit.t("Fundo da sobreposição:", "Overlay background:"));
        let [left, right] = sides(kit, 457.0);
        if kit.choice(left, "transparent", kit.t("Transparente", "Transparent"), None, look.backdrop == Backdrop::Transparent) {
            look.backdrop = Backdrop::Transparent;
        }
        if kit.choice(right, "frame", kit.t("Último quadro", "Last frame"), None, look.backdrop == Backdrop::Frame) {
            look.backdrop = Backdrop::Frame;
        }
        note(kit, 513.0, kit.t("Se o fundo ficar todo preto, use o último quadro.", "If the background is all black, use the last frame."));

        label(kit, 552.0, kit.t("Desenho da interface:", "Interface rendering:"));
        let [left, right] = sides(kit, 579.0);
        if kit.choice(left, "glow", "OpenGL", None, look.renderer == Renderer::Glow) {
            look.renderer = Renderer::Glow;
        }
        if kit.choice(right, "wgpu", "DirectX/Vulkan", None, look.renderer == Renderer::Wgpu) {
            look.renderer = Renderer::Wgpu;
        }
        note(kit, 635.0, kit.t("Vale na próxima vez que o Rewindeck abrir.", "Takes effect the next time Rewindeck opens."));
        self.back_button(kit, 0);
    }
}

/// O que parar antes de mudar o que só vale montando a captura de novo.
pub(crate) fn lock_reason(kit: &Kit, snapshot: &Snapshot) -> Option<&'static str> {
    let reason = match (snapshot.recording.is_some(), snapshot.replay.is_some()) {
        (false, false) => return None,
        (true, false) => kit.t("Pare a gravação para mudar estas opções.", "Stop recording to change these options."),
        (false, true) => kit.t("Desligue o Replay para mudar estas opções.", "Turn Replay off to change these options."),
        (true, true) => kit.t(
            "Pare a gravação e desligue o Replay para mudar estas opções.",
            "Stop recording and turn Replay off to change these options.",
        ),
    };
    Some(reason)
}

/// Aviso do que parar. Devolve onde o resto da tela começa.
fn lock_warning(kit: &mut Kit, turn: &Turn, y: f32) -> f32 {
    let Some(reason) = lock_reason(kit, turn.snapshot) else { return y + 10.0 };
    kit.warning(kit.rect(660.0, y, 600.0, 40.0), reason);
    y + 58.0
}

fn heading(kit: &mut Kit, y: f32, text: &str) {
    kit.text(kit.rect(660.0, y, 600.0, 24.0), Align2::LEFT_CENTER, text, bold(16.0), theme::TEXT);
}

fn line_label(kit: &mut Kit, y: f32, text: &str) {
    let ink = kit.ink();
    kit.text(kit.rect(680.0, y, 120.0, 22.0), Align2::LEFT_CENTER, text, regular(16.0), ink);
}

fn volume(kit: &mut Kit, y: f32, key: &str, name: &str, value: &mut f32) {
    line_label(kit, y - 11.0, "Volume:");
    let mut percent = (value.clamp(0.0, 1.0) * 100.0).round() as u32;
    let caption = format!("{percent}%");
    let range = Range { key, name, min: 0, max: 100, step: 1, stride: 5, caption: &caption };
    if kit.slider(kit.rect(810.0, y, 450.0, 2.0), &range, &PERCENT, &mut percent) {
        *value = percent as f32 / 100.0;
    }
}

pub(crate) fn resolution_name(kit: &Kit, resolution: Resolution) -> String {
    match resolution {
        Resolution::Native => kit.t("A do monitor", "Same as monitor").into(),
        Resolution::Lines(2160) => "2160p (4K)".into(),
        Resolution::Lines(lines) => format!("{lines}p"),
    }
}

pub(crate) fn resolution_key(resolution: Resolution) -> String {
    match resolution {
        Resolution::Native => "native".into(),
        Resolution::Lines(lines) => format!("{lines} lines"),
    }
}

/// De onde vem o número do FPS.
pub(crate) fn fps_source(kit: &Kit, fps: Option<Fps>) -> &'static str {
    match fps.map(|fps| fps.source) {
        Some(FpsSource::Events) => kit.t(
            "O FPS vem dos eventos do Windows: os quadros que o jogo apresentou.",
            "FPS comes from Windows events: the frames the game presented.",
        ),
        Some(FpsSource::Capture) => kit.t(
            "O FPS vem da captura: os quadros novos que ela recebe, até a taxa do monitor. A conta do Windows não tem permissão para ler os eventos do jogo.",
            "FPS comes from the capture: the new frames it receives, up to the monitor rate. This Windows account isn't allowed to read game events.",
        ),
        None => kit.t("Ainda não há leitura de FPS.", "There is no FPS reading yet."),
    }
}
