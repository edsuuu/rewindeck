//! Os ajustes na janela do programa. Mudam o mesmo `Config` da sobreposição, com desenho próprio.

use egui::{Align2, Key, Rect, Stroke, StrokeKind, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    contract::{
        Backdrop, CaptureStatus, Config, Corner, Method, MethodChoice, NvFbcState, Reduction, Renderer, Request, Snapshot, VoiceFilter,
    },
    hotkeys::{self, Action, Combo},
    size::{Quality, Resolution},
    text::Language,
};

use super::{
    pieces::{self, Answer, Question},
    sheet::{Card, Columns, Place, Sheet},
};
use crate::{
    badges::Badge,
    draft::Draft,
    hotkey_entry::{self, HotkeyEntry, describe},
    icons,
    kit::{Kit, Range, State, Weight},
    monitors,
    nvfbc_entry::NvFbcEntry,
    screen::{LINES, PERCENT, Page, Textures, fps_source, lock_reason, preset, resolution_key, resolution_name, verdict},
    shell::{DeskShell, Folder, Startup},
    text,
    theme::{self, bold, regular},
};

#[derive(Debug, Default)]
pub(super) struct Settings {
    draft: Draft,
    hotkeys: HotkeyEntry,
    nvfbc: NvFbcEntry,
    /// Por que abrir com o Windows não mudou.
    startup_refusal: Option<String>,
    textures: Textures,
}

/// O que uma página lê e escreve enquanto se desenha.
struct Turn<'a> {
    snapshot: &'a Snapshot,
    config: Config,
    requests: Vec<Request>,
    shell: &'a mut dyn DeskShell,
}

impl Settings {
    /// Um atalho esperando tecla deixaria todos os outros desligados.
    pub fn leave(&mut self) {
        self.hotkeys.cancel();
        self.nvfbc.cancel();
        self.startup_refusal = None;
    }

    /// Uma pergunta está por cima da janela.
    pub fn is_asking(&self) -> bool {
        self.nvfbc.is_asking()
    }

    pub fn is_capturing_hotkey(&self) -> bool {
        self.hotkeys.is_waiting()
    }

    pub fn hotkey_taken(&mut self, combo: Combo) {
        self.hotkeys.reject(combo);
    }

    pub fn draw<'a>(
        &mut self,
        kit: &mut Kit,
        area: Rect,
        page: Page,
        snapshot: &'a Snapshot,
        shell: &'a mut dyn DeskShell,
    ) -> Vec<Request> {
        if kit.ui.input(|input| input.key_pressed(Key::Escape)) {
            if let Some(action) = self.hotkeys.cancel() {
                *kit.focus = Some(hotkey_entry::key_of(action).into());
            } else if self.nvfbc.cancel() {
                *kit.focus = Some("nvfbc on".into());
            }
        }
        let config = self.draft.current(snapshot);
        let mut turn = Turn { snapshot, config: config.clone(), requests: Vec::new(), shell };
        match page {
            Page::Monitor => monitor(kit, area, &mut turn),
            Page::Audio => audio(kit, area, &mut turn),
            Page::Hotkeys => self.hotkeys(kit, area, &mut turn),
            Page::Indicators => self.indicators(kit, area, &mut turn),
            Page::Folders => folders(kit, area, &mut turn),
            Page::Preferences => self.preferences(kit, area, &mut turn),
            Page::Diagnostics => {
                kit.locked(self.nvfbc.is_asking(), |kit| self.diagnostics(kit, area, &mut turn));
                self.question(kit, turn.shell);
            }
            _ => recording(kit, area, &mut turn),
        }
        let Turn { config: wanted, mut requests, .. } = turn;
        requests.extend(self.draft.settle(snapshot, &config, wanted));
        if !requests.is_empty() || kit.focus.is_some() {
            kit.ui.ctx().request_repaint();
        }
        requests
    }

    fn hotkeys(&mut self, kit: &mut Kit, area: Rect, turn: &mut Turn) {
        kit.page = "desk hotkeys";
        self.hotkeys.read(kit.ui, &mut turn.config.hotkeys);
        let same = turn.config.hotkeys == hotkeys::defaults();
        kit.locked(same || self.hotkeys.is_waiting(), |kit| {
            let rect = Rect::from_min_size(pos2(area.right() - 220.0, area.top()), vec2(220.0, 40.0));
            let name = kit.t("Redefinir para padrões", "Reset to defaults");
            if pieces::labelled(kit, rect, "defaults", name, icons::UNDO).clicked() {
                turn.config.hotkeys = hotkeys::defaults();
                self.hotkeys.forget_problem();
            }
        });
        let (problem, message) = self.hotkeys.message(kit);
        let title = kit.t("Atalhos do teclado", "Keyboard shortcuts");
        Sheet::draw(kit, area, title, if problem { "" } else { &message }, Columns::Fit, |kit, sheet| {
            let warning = self.hotkeys.warning(kit, &turn.config.hotkeys);
            for warning in [problem.then_some(message.as_str()), warning].into_iter().flatten() {
                sheet.card(kit, Place::Wide, "", |kit, card| pieces::message(kit, card.space(32.0), false, warning));
            }
            let groups = [
                (kit.t("Gravação", "Recording"), &[Action::Record, Action::ToggleReplay, Action::SaveReplay][..]),
                (kit.t("Geral", "General"), &[Action::Overlay, Action::Microphone, Action::FpsCounter]),
            ];
            for (group, actions) in groups {
                sheet.card(kit, Place::Next, group, |kit, card| {
                    actions.iter().for_each(|&action| self.hotkey(kit, card, turn, action));
                });
            }
        });
    }

    fn hotkey(&mut self, kit: &mut Kit, card: &mut Card, turn: &Turn, action: Action) {
        let combo = turn.config.hotkeys.get(&action);
        let waiting = self.hotkeys.waits_for(action);
        let taken = !waiting && combo.is_some_and(|combo| self.hotkeys.is_taken(combo));
        let name = describe(kit, action);
        let note = if taken { kit.t("Em uso por outro programa", "In use by another program") } else { "" };
        let rect = card.row(kit, name, note, vec2(200.0, 40.0), false);
        let shown = hotkey_entry::shown(kit, combo, waiting);
        let state = State { value: Some(&shown), ..Default::default() };
        let response = kit.control(hotkey_entry::key_of(action), name, rect, Role::Button, state);
        kit.fill(rect, if waiting || response.hovered() { theme::SELECTED } else { theme::FIELD });
        let ink = match combo {
            _ if waiting => theme::ACCENT,
            _ if taken => theme::WARN,
            Some(_) => theme::TEXT,
            None => theme::MUTED,
        };
        kit.paint(rect.shrink(4.0), Align2::CENTER_CENTER, &shown, bold(16.0), ink);
        if waiting {
            // Esperar a tecla não pode soltar o foco: seta e Tab também são teclas.
            let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            kit.ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
        }
        kit.ring(&response);
        if response.clicked() && !waiting {
            self.hotkeys.start(action);
            response.request_focus();
        }
    }

    fn indicators(&mut self, kit: &mut Kit, area: Rect, turn: &mut Turn) {
        kit.page = "desk indicators";
        let title = kit.t("Indicadores na tela", "On-screen indicators");
        let note = kit.t("O que aparece por cima do jogo, e em que canto.", "What shows up over the game, and in which corner.");
        Sheet::draw(kit, area, title, note, Columns::Split(0.6), |kit, sheet| {
            sheet.card(kit, Place::Column(0), kit.t("Prévia", "Preview"), |kit, card| {
                let width = card.inner();
                let frame = card.space((width * 9.0 / 16.0).round());
                self.preview(kit, frame, turn);
                card.space(12.0);
            });
            let badges = [
                (Badge::Status, kit.t("Estado da gravação", "Recording status"), kit.t("Mostrar o estado", "Show the status")),
                (Badge::Fps, "FPS", kit.t("Mostrar o FPS", "Show FPS")),
            ];
            for (badge, title, switch) in badges {
                let source = fps_source(kit, turn.shell.fps());
                let (key, usual, corner) = match badge {
                    Badge::Status => ("status", Corner::TopRight, &mut turn.config.indicators.status),
                    Badge::Fps => ("fps", Corner::TopLeft, &mut turn.config.indicators.fps),
                };
                let note = match badge {
                    Badge::Fps => source,
                    Badge::Status if corner.is_none() => kit.t(
                        "Sem ele, só dá para saber que está gravando abrindo o Rewindeck.",
                        "Without it, you can only tell it's recording by opening Rewindeck.",
                    ),
                    Badge::Status => {
                        kit.t("Um sinal pequeno enquanto grava ou guarda o Replay.", "A small sign while recording or keeping Replay.")
                    }
                };
                sheet.card(kit, Place::Column(1), title, |kit, card| {
                    let mut on = corner.is_some();
                    if card.toggle(kit, key, switch, note, &mut on) {
                        *corner = on.then_some(usual);
                    }
                    let rect = card.row(kit, kit.t("Posição", "Position"), "", vec2(152.0, 86.0), true);
                    corners(kit, rect, key, title, corner);
                });
            }
        });
    }

    /// A cena num monitor, com os dois indicadores onde vão ficar.
    fn preview(&mut self, kit: &mut Kit, frame: Rect, turn: &Turn) {
        kit.fill(frame, theme::SELECTED);
        let glass = frame.shrink(6.0);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let scene = self.textures.preview(kit.ui.ctx());
        kit.ui.painter().image(scene, glass, whole, egui::Color32::WHITE);
        let example = Snapshot { config: turn.config.clone(), replay: Some(0), ..Default::default() };
        for (badge, rect) in crate::badges(glass, &example) {
            crate::draw_badge(kit.ui, rect, badge, &example, turn.shell.fps());
        }
    }

    fn diagnostics(&mut self, kit: &mut Kit, area: Rect, turn: &mut Turn) {
        kit.page = "desk diagnostics";
        let title = kit.t("Diagnóstico de tela preta", "Black screen diagnostics");
        let note = kit.t("Como a tela está sendo gravada agora.", "How the screen is being recorded right now.");
        let snapshot = turn.snapshot;
        let capture = &snapshot.capture;
        Sheet::draw(kit, area, title, note, Columns::Split(0.5), |kit, sheet| {
            sheet.card(kit, Place::Wide, "", |kit, card| {
                let (icon, color, verdict) = verdict(kit, capture);
                let rect = card.space(40.0);
                kit.icon(pos2(rect.left() + 16.0, rect.center().y), icon, 28.0, color);
                let label = Rect::from_min_max(rect.min + vec2(46.0, 0.0), rect.max);
                kit.text(label, Align2::LEFT_CENTER, verdict, regular(16.0), theme::TEXT);
                card.space(10.0);
            });
            sheet.card(kit, Place::Wide, text::method(Method::NvFbc), |kit, card| {
                let off = capture.nvfbc == NvFbcState::Off;
                let row = card.space(40.0);
                let ink = if capture.method == Some(Method::NvFbc) { theme::ACCENT } else { theme::MUTED };
                kit.text(row, Align2::LEFT_CENTER, NvFbcEntry::state(kit, capture), regular(16.0), ink);
                if off {
                    let rect = Rect::from_min_size(pos2(row.right() - 180.0, row.top()), vec2(180.0, 40.0));
                    if kit.button(rect, "nvfbc on", kit.t("Ligar o NvFBC", "Turn NvFBC on"), Weight::Main, 16.0).clicked() {
                        self.nvfbc.ask();
                        *kit.focus = Some("keep".into());
                    }
                }
                let note = kit.t(
                    "O método da própria placa, e sempre o primeiro. O Rewindeck só usa os do Windows enquanto o driver recusa este.",
                    "The card's own method, and always the first. Rewindeck only uses the ones from Windows while the driver refuses this one.",
                );
                card.note(kit, note);
                if let Some(reason) = self.nvfbc.refusal() {
                    pieces::message(kit, card.space(40.0), false, reason);
                }
            });
            sheet.card(kit, Place::Wide, kit.t("Método de captura", "Capture method"), |kit, card| {
                let options = [MethodChoice::Auto, MethodChoice::Fixed(Method::Wgc), MethodChoice::Fixed(Method::Dda)];
                let choice = &mut turn.config.capture.choice;
                let names = [
                    ("auto", automatic(kit, capture), *choice == options[0]),
                    ("wgc", text::method(Method::Wgc), *choice == options[1]),
                    ("dda", text::method(Method::Dda), *choice == options[2]),
                ];
                if let Some(slot) = card.wide_options(kit, kit.t("Gravar com", "Record with"), &names) {
                    *choice = options[slot];
                }
                let mode = match choice {
                    MethodChoice::Auto => kit.t(
                        "Grava com o NvFBC da NVIDIA. Se ele falhar, passa para os dois do Windows e troca entre eles quando só um fica preto.",
                        "Records with NVIDIA NvFBC. If it fails, moves to the two from Windows, switching between them when only one goes black.",
                    ),
                    MethodChoice::Fixed(_) => kit.t(
                        "Fixo num método do Windows. Volte à primeira opção se a tela sair preta.",
                        "Fixed on a Windows method. Go back to the first option if the screen records as black.",
                    ),
                };
                card.note(kit, mode);
            });
            let images = capture.probes.as_ref().map_or([None, None], |probes| self.textures.probes(kit.ui.ctx(), probes));
            for (slot, method) in [Method::Wgc, Method::Dda].into_iter().enumerate() {
                sheet.card(kit, Place::Column(slot), text::method(method), |kit, card| {
                    let in_use = capture.method == Some(method);
                    let protected = capture.probes.as_ref().is_some_and(|probes| probes[slot].protected);
                    let state = match (in_use, protected) {
                        (true, true) => kit.t("Em uso, com conteúdo protegido", "In use, with protected content"),
                        (true, false) => kit.t("Em uso", "In use"),
                        (false, true) => kit.t("Com conteúdo protegido", "With protected content"),
                        (false, false) => kit.t("Em espera", "Standing by"),
                    };
                    let ink = if in_use { theme::ACCENT } else { theme::MUTED };
                    kit.text(card.space(26.0), Align2::LEFT_TOP, state, regular(14.0), ink);
                    let width = card.inner();
                    let frame = card.space((width * 9.0 / 16.0).round());
                    kit.fill(frame, theme::FIELD);
                    let empty = kit.t("Sem imagem ainda", "No image yet");
                    let described = if let Some(texture) = images[slot] {
                        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        kit.ui.painter().image(texture, frame, whole, egui::Color32::WHITE);
                        kit.t("Imagem da última comparação", "Image from the last comparison")
                    } else {
                        kit.paint(frame, Align2::CENTER_CENTER, empty, regular(16.0), theme::MUTED);
                        empty
                    };
                    kit.say(frame, &format!("{}: {described}", text::method(method)));
                    card.space(12.0);
                });
            }
            sheet.card(kit, Place::Wide, kit.t("O que nenhum método grava", "What no method records"), |kit, card| {
                card.note(kit, kit.t(
                    "Vídeo protegido, como o da Netflix, e janela que pede para não ser gravada saem pretos por regra do Windows e do serviço. Trocar de método não muda isso.",
                    "Protected video, such as Netflix, and windows that ask not to be recorded come out black by rule of Windows and of the service. Switching methods doesn't change that.",
                ));
            });
        });
    }

    /// Ligar o NvFBC reinicia a placa: só com a pessoa avisada.
    fn question(&mut self, kit: &mut Kit, shell: &mut dyn DeskShell) {
        if !self.nvfbc.is_asking() {
            return;
        }
        let question = Question {
            title: kit.t("Ligar o NvFBC agora?", "Turn NvFBC on now?"),
            keep: kit.t("Cancelar", "Cancel"),
            confirm: kit.t("Ligar agora", "Turn on now"),
            color: theme::WARN,
        };
        let answer = question.draw(kit, |kit, rect| {
            kit.text(rect, Align2::LEFT_TOP, NvFbcEntry::warning(kit), regular(16.0), theme::TEXT);
            false
        });
        match answer {
            Answer::Waiting => return,
            Answer::Keep => _ = self.nvfbc.cancel(),
            Answer::Confirm => self.nvfbc.confirm(shell),
        }
        *kit.focus = Some("nvfbc on".into());
        kit.ui.ctx().request_repaint();
    }

    /// Um cartão embaixo do outro: assim os controles ficam todos na mesma coluna.
    fn preferences(&mut self, kit: &mut Kit, area: Rect, turn: &mut Turn) {
        kit.page = "desk preferences";
        let note = kit.t("Idioma, início com o Windows e aparência.", "Language, starting with Windows and looks.");
        let look = &mut turn.config.look;
        Sheet::draw(kit, area, kit.t("Preferências", "Preferences"), note, Columns::Fit, |kit, sheet| {
            sheet.card(kit, Place::Wide, kit.t("Geral", "General"), |kit, card| {
                let options = [
                    ("portuguese", "Português", look.language == Language::Portuguese),
                    ("english", "English", look.language == Language::English),
                ];
                if let Some(slot) = card.options(kit, kit.t("Idioma", "Language"), "", 150.0, &options) {
                    look.language = [Language::Portuguese, Language::English][slot];
                }
                let note = kit.t("Os avisos e as telas aparecem sem deslizar.", "Notices and screens appear without sliding.");
                card.toggle(kit, "motion", kit.t("Reduzir movimento", "Reduce motion"), note, &mut look.reduce_motion);
            });
            sheet.card(kit, Place::Wide, kit.t("Inicialização", "Startup"), |kit, card| self.startup(kit, card, turn.shell.startup()));
            sheet.card(kit, Place::Wide, kit.t("Sobreposição", "Overlay"), |kit, card| {
                let options = [
                    ("transparent", kit.t("Transparente", "Transparent"), look.backdrop == Backdrop::Transparent),
                    ("frame", kit.t("Último quadro", "Last frame"), look.backdrop == Backdrop::Frame),
                ];
                let note =
                    kit.t("Se o fundo ficar todo preto, use o último quadro.", "If the background is all black, use the last frame.");
                if let Some(slot) = card.options(kit, kit.t("Fundo", "Background"), note, 150.0, &options) {
                    look.backdrop = [Backdrop::Transparent, Backdrop::Frame][slot];
                }
                let options =
                    [("glow", "OpenGL", look.renderer == Renderer::Glow), ("wgpu", "DirectX/Vulkan", look.renderer == Renderer::Wgpu)];
                let note = kit.t("Vale na próxima vez que o Rewindeck abrir.", "Takes effect the next time Rewindeck opens.");
                if let Some(slot) = card.options(kit, kit.t("Desenho da interface", "Interface rendering"), note, 150.0, &options) {
                    look.renderer = [Renderer::Glow, Renderer::Wgpu][slot];
                }
            });
        });
    }

    fn startup(&mut self, kit: &mut Kit, card: &mut Card, startup: &mut dyn Startup) {
        let state = startup.is_on();
        let note = if state.is_some() {
            kit.t(
                "Abre na bandeja, já como administrador e sem pedir confirmação.",
                "Opens in the tray, already as administrator and without asking.",
            )
        } else {
            kit.t(
                "Só na versão instalada. Esta cópia não veio do instalador.",
                "Only in the installed version. This copy didn't come from the installer.",
            )
        };
        kit.locked(state.is_none(), |kit| {
            let mut on = state.unwrap_or_default();
            if card.toggle(kit, "startup", kit.t("Iniciar com o Windows", "Start with Windows"), note, &mut on) {
                self.startup_refusal = startup.set(on).err();
            }
        });
        if let Some(reason) = &self.startup_refusal {
            pieces::message(kit, card.space(40.0), false, reason);
        }
    }
}

/// Onde há NvFBC, automático quer dizer ele primeiro.
fn automatic(kit: &Kit, capture: &CaptureStatus) -> &'static str {
    let known = capture.nvfbc != NvFbcState::Unavailable || capture.method == Some(Method::NvFbc);
    if known { text::method(Method::NvFbc) } else { kit.t("Automático", "Automatic") }
}

/// O que está travado, e o botão que destrava ali mesmo.
fn lock_card(kit: &mut Kit, sheet: &mut Sheet, turn: &mut Turn, reason: &str) {
    sheet.card(kit, Place::Wide, "", |kit, card| {
        let rect = card.space(44.0);
        let mut right = rect.right();
        let stops = [
            (turn.snapshot.replay.is_some(), "replay off", kit.t("Desligar o Replay", "Turn Replay off"), Request::ReplayOff),
            (turn.snapshot.recording.is_some(), "stop", kit.t("Parar a gravação", "Stop recording"), Request::StopRecording),
        ];
        for (_, key, name, request) in stops.into_iter().filter(|(running, ..)| *running) {
            let button = Rect::from_min_size(pos2(right - 180.0, rect.top() + 2.0), vec2(180.0, 40.0));
            if kit.button(button, key, name, Weight::Common, 16.0).clicked() {
                turn.requests.push(request);
            }
            right = button.left() - 8.0;
        }
        kit.warning(Rect::from_min_max(rect.min, pos2(right - 12.0, rect.bottom())), reason);
        card.space(8.0);
    });
}

fn monitor(kit: &mut Kit, area: Rect, turn: &mut Turn) {
    kit.page = "desk monitor";
    let note = kit.t("Onde o Rewindeck aparece e o que ele grava.", "Where Rewindeck shows up and what it records.");
    let connected = turn.shell.monitors();
    Sheet::draw(kit, area, kit.t("Monitor", "Monitor"), note, Columns::Fit, |kit, sheet| {
        sheet.card(kit, Place::Wide, "", |kit, card| {
            monitors::choose(kit, &mut turn.config, &connected, |_, _| {
                let rect = card.space(44.0);
                card.space(8.0);
                rect
            });
            monitors::notes(kit).into_iter().for_each(|note| card.note(kit, note));
        });
    });
}

fn recording(kit: &mut Kit, area: Rect, turn: &mut Turn) {
    kit.page = "desk recording";
    let title = kit.t("Captura de vídeo", "Video capture");
    let note = kit.t("Vale para as gravações e para o Replay.", "Applies to recordings and to Replay.");
    let locked = lock_reason(kit, turn.snapshot);
    Sheet::draw(kit, area, title, note, Columns::Fit, |kit, sheet| {
        if let Some(reason) = locked {
            lock_card(kit, sheet, turn, reason);
        }
        sheet.card(kit, Place::Next, kit.t("Repetição instantânea", "Instant Replay"), |kit, card| {
            let mut on = turn.snapshot.replay.is_some();
            let name = kit.t("Replay ligado", "Replay on");
            let note =
                kit.t("Guarda os últimos minutos o tempo todo, para salvar depois.", "Keeps the last minutes all the time, to save later.");
            if card.toggle(kit, "replay", name, note, &mut on) {
                turn.requests.push(if on { Request::ReplayOn } else { Request::ReplayOff });
            }
            kit.locked(locked.is_some(), |kit| replay_length(kit, card, &mut turn.config));
        });
        kit.locked(locked.is_some(), |kit| {
            sheet.card(kit, Place::Column(1), kit.t("Qualidade", "Quality"), |kit, card| quality(kit, card, &mut turn.config));
            sheet.card(kit, Place::Column(0), kit.t("Imagem", "Picture"), |kit, card| picture(kit, card, &mut turn.config));
        });
    });
}

fn replay_length(kit: &mut Kit, card: &mut Card, config: &mut Config) {
    let bits = u64::from(config.replay_seconds) * u64::from(config.bitrate_mbps) * 1_000_000;
    let size = text::bytes(kit.language, bits / 8);
    let caption = format!("{} ({size})", text::duration(kit.language, config.replay_seconds));
    let name = kit.t("Duração do Replay", "Replay length");
    let range = Range { key: "duration", name, min: 15, max: 1800, step: 15, stride: 15, caption: &caption };
    let marks = [(15, "15 s"), (300, "5"), (600, "10"), (900, "15"), (1200, "20"), (1500, "25"), (1800, "30 min")];
    card.slider(kit, &range, &marks, &mut config.replay_seconds);
}

fn picture(kit: &mut Kit, card: &mut Card, config: &mut Config) {
    let resolutions: Vec<Resolution> = [Resolution::Native].into_iter().chain(LINES.map(Resolution::Lines)).collect();
    let names: Vec<_> = resolutions
        .iter()
        .map(|&option| {
            let name = if option == Resolution::Native { kit.t("Nativa", "Native").to_owned() } else { short(option) };
            (resolution_key(option), name, option == config.resolution)
        })
        .collect();
    let options: Vec<_> = names.iter().map(|(key, name, selected)| (key.as_str(), name.as_str(), *selected)).collect();
    let heading = format!("{}: {}", kit.t("Resolução", "Resolution"), resolution_name(kit, config.resolution));
    if let Some(slot) = card.wide_options(kit, &heading, &options) {
        config.resolution = resolutions[slot];
    }
    let rates = [30, 60, 120];
    let options = [("fps 30", "30", config.fps == 30), ("fps 60", "60", config.fps == 60), ("fps 120", "120", config.fps == 120)];
    if let Some(slot) = card.options(kit, kit.t("Quadros por segundo", "Frames per second"), "", 88.0, &options) {
        config.fps = rates[slot];
    }
}

fn short(resolution: Resolution) -> String {
    match resolution {
        Resolution::Lines(2160) => "4K".into(),
        Resolution::Lines(lines) => format!("{lines}p"),
        Resolution::Native => String::new(),
    }
}

fn quality(kit: &mut Kit, card: &mut Card, config: &mut Config) {
    let qualities = [Quality::Low, Quality::Medium, Quality::High, Quality::Custom];
    let names = [kit.t("Baixa", "Low"), kit.t("Média", "Medium"), kit.t("Alta", "High"), kit.t("Personalizada", "Custom")];
    let keys = ["low", "medium", "high", "custom"];
    let options: [_; 4] = std::array::from_fn(|slot| (keys[slot], names[slot], config.quality == qualities[slot]));
    if let Some(slot) = card.wide_options(kit, kit.t("Predefinição", "Preset"), &options) {
        config.quality = qualities[slot];
        config.bitrate_mbps = preset(config.quality).unwrap_or(config.bitrate_mbps);
    }
    let caption = format!("{} Mbps", config.bitrate_mbps);
    let name = kit.t("Taxa de bits", "Bitrate");
    let range = Range { key: "bitrate", name, min: 10, max: 130, step: 5, stride: 5, caption: &caption };
    let numbers: Vec<(u32, String)> = (10..=130).step_by(20).map(|mark| (mark, mark.to_string())).collect();
    let marks: Vec<(u32, &str)> = numbers.iter().map(|(mark, label)| (*mark, label.as_str())).collect();
    if card.slider(kit, &range, &marks, &mut config.bitrate_mbps) {
        config.quality = Quality::Custom;
    }
    let note = kit.t(
        "Mais quadros e mais resolução pedem uma taxa maior para a imagem não borrar.",
        "More frames and more resolution need a higher bitrate to keep the image sharp.",
    );
    card.note(kit, note);
}

fn audio(kit: &mut Kit, area: Rect, turn: &mut Turn) {
    kit.page = "desk audio";
    let note = kit.t("O som que entra nos vídeos.", "The sound that goes into the videos.");
    let locked = lock_reason(kit, turn.snapshot).is_some();
    Sheet::draw(kit, area, kit.t("Áudio", "Audio"), note, Columns::Fit, |kit, sheet| {
        sheet.card(kit, Place::Next, kit.t("Sons do sistema", "System sounds"), |kit, card| {
            let name = kit.t("Volume do sistema", "System volume");
            volume(kit, card, "system", name, &mut turn.config.audio.system_volume);
        });
        sheet.card(kit, Place::Next, kit.t("Microfone", "Microphone"), |kit, card| {
            let audio = &mut turn.config.audio;
            let name = kit.t("Gravar o microfone", "Record the microphone");
            let note = kit.t("Ligado, a sua voz entra junto com o som do jogo.", "When on, your voice goes in along with the game sound.");
            card.toggle(kit, "microphone", name, note, &mut audio.microphone);
            kit.locked(!audio.microphone, |kit| {
                volume(kit, card, "voice", kit.t("Volume do microfone", "Microphone volume"), &mut audio.microphone_volume);
                let mut boost = audio.microphone_boost_db.clamp(0.0, 20.0).round() as u32;
                let caption = format!("+{boost} dB");
                let name = kit.t("Reforço do microfone", "Microphone boost");
                let range = Range { key: "boost", name, min: 0, max: 20, step: 1, stride: 1, caption: &caption };
                if card.slider(kit, &range, &[(0, "0"), (5, "5"), (10, "10"), (15, "15"), (20, "20")], &mut boost) {
                    audio.microphone_boost_db = boost as f32;
                }
            });
        });
        sheet.card(kit, Place::Next, kit.t("Filtro de ruído do microfone", "Microphone noise filter"), |kit, card| {
            let (on, voice) = (turn.config.audio.microphone, &mut turn.config.audio.voice);
            kit.locked(!on, |kit| voice_filter(kit, card, voice));
            if !on {
                card.note(kit, kit.t("Ligue o microfone para usar o filtro.", "Turn the microphone on to use the filter."));
            }
        });
        sheet.card(kit, Place::Next, kit.t("Trilhas de som", "Audio tracks"), |kit, card| {
            let separate = &mut turn.config.audio.separate_tracks;
            kit.locked(locked, |kit| {
                let options =
                    [("one", kit.t("Uma trilha", "One track"), !*separate), ("separate", kit.t("Separadas", "Separate"), *separate)];
                if let Some(slot) = card.options(kit, kit.t("Sistema e microfone", "System and microphone"), "", 130.0, &options) {
                    *separate = slot == 1;
                }
            });
            let note = if locked {
                kit.t(
                    "Pare a gravação e desligue o Replay para mudar as trilhas.",
                    "Stop recording and turn Replay off to change the tracks.",
                )
            } else {
                kit.t(
                    "Separadas, cada um fica na sua trilha, para editar depois. Muitos tocadores só tocam a primeira.",
                    "When separate, each gets its own track for editing. Many players only play the first one.",
                )
            };
            card.note(kit, note);
        });
    });
}

fn voice_filter(kit: &mut Kit, card: &mut Card, voice: &mut VoiceFilter) {
    let levels = [
        (Reduction::Off, "noise off", kit.t("Desligada", "Off")),
        (Reduction::Light, "noise light", kit.t("Leve", "Light")),
        (Reduction::Balanced, "noise balanced", kit.t("Equilibrada", "Balanced")),
        (Reduction::Strong, "noise strong", kit.t("Forte", "Strong")),
    ];
    let options = levels.map(|(level, key, name)| (key, name, voice.reduction == level));
    if let Some(slot) = card.wide_options(kit, kit.t("Redução de ruído", "Noise reduction"), &options) {
        voice.reduction = levels[slot].0;
    }
    let note = match voice.reduction {
        Reduction::Off => kit.t("O microfone grava como é.", "The microphone is recorded as is."),
        Reduction::Light => kit.t("Abaixa o ruído e quase não mexe na voz.", "Lowers the noise and barely touches your voice."),
        Reduction::Balanced => kit.t("Boa para teclado, mouse e ventilador.", "Good for keyboard, mouse and fans."),
        Reduction::Strong => kit.t(
            "Tira tudo o que não parece voz. Num lugar muito barulhento, a voz pode soar abafada.",
            "Removes everything that doesn't sound like voice. In a very noisy place, your voice may sound muffled.",
        ),
    };
    card.note(kit, note);
    let name = kit.t("Cortar graves", "Cut low rumble");
    let note = kit.t("Tira zumbido, vento e batidas na mesa.", "Removes hum, wind and desk bumps.");
    card.toggle(kit, "low cut", name, note, &mut voice.low_cut);
    let name = kit.t("Silenciar entre as falas", "Mute between sentences");
    let note = kit.t("O microfone só abre quando o som passa do limite.", "The microphone only opens when the sound passes the limit.");
    card.toggle(kit, "gate", name, note, &mut voice.gate);
    kit.locked(!voice.gate, |kit| {
        let mut level = (voice.gate_db.clamp(-60.0, -20.0) + 60.0).round() as u32;
        let caption = format!("{} dB", level as i32 - 60);
        let name = kit.t("Limite para abrir", "Opening limit");
        let range = Range { key: "gate level", name, min: 0, max: 40, step: 1, stride: 1, caption: &caption };
        let marks = [(0, "-60"), (10, "-50"), (20, "-40"), (30, "-30"), (40, "-20")];
        if card.slider(kit, &range, &marks, &mut level) {
            voice.gate_db = level as f32 - 60.0;
        }
    });
}

fn volume(kit: &mut Kit, card: &mut Card, key: &str, name: &str, value: &mut f32) {
    let mut percent = (value.clamp(0.0, 1.0) * 100.0).round() as u32;
    let caption = format!("{percent}%");
    let range = Range { key, name, min: 0, max: 100, step: 1, stride: 5, caption: &caption };
    if card.slider(kit, &range, &PERCENT, &mut percent) {
        *value = percent as f32 / 100.0;
    }
}

fn folders(kit: &mut Kit, area: Rect, turn: &mut Turn) {
    kit.page = "desk folders";
    let note = kit.t("Onde os vídeos e os arquivos do Replay ficam.", "Where videos and Replay files are kept.");
    let locked = lock_reason(kit, turn.snapshot);
    Sheet::draw(kit, area, kit.t("Pastas", "Folders"), note, Columns::Fit, |kit, sheet| {
        if let Some(reason) = locked {
            lock_card(kit, sheet, turn, reason);
        }
        let folders = [
            (Folder::Videos, "videos", kit.t("Vídeos", "Videos"), kit.t("Gravações e replays salvos.", "Recordings and saved replays.")),
            (
                Folder::Temporary,
                "temporary",
                kit.t("Arquivos temporários", "Temporary files"),
                kit.t(
                    "O Replay guarda aqui os últimos minutos e apaga sozinho. Prefira o disco mais rápido.",
                    "Replay keeps the last minutes here and cleans up by itself. Prefer your fastest disk.",
                ),
            ),
        ];
        kit.locked(locked.is_some(), |kit| {
            for (folder, key, name, note) in folders {
                sheet.card(kit, Place::Next, name, |kit, card| {
                    card.note(kit, note);
                    let chosen = match folder {
                        Folder::Temporary => &mut turn.config.folders.temporary,
                        Folder::Videos => &mut turn.config.folders.videos,
                    };
                    let path = chosen.clone().unwrap_or_else(|| turn.shell.folder(folder)).display().to_string();
                    let field = card.space(46.0);
                    kit.fill(field, theme::FIELD);
                    kit.icon(pos2(field.left() + 24.0, field.center().y), icons::FOLDER, 20.0, theme::MUTED);
                    let label = Rect::from_min_max(field.min + vec2(46.0, 0.0), field.max - vec2(12.0, 0.0));
                    kit.elided(label, Align2::LEFT_CENTER, &path, regular(16.0), kit.ink(), 1);
                    kit.say(field, &path);
                    card.space(12.0);
                    let row = card.space(40.0);
                    let choose = Rect::from_min_size(row.min, vec2(170.0, 40.0));
                    let spoken = format!("{}: {name}", kit.t("Escolher pasta", "Choose folder"));
                    if folder_button(kit, choose, &format!("choose {key}"), &spoken, kit.t("Escolher pasta", "Choose folder")).clicked()
                        && let Some(path) = turn.shell.choose_folder(folder)
                    {
                        *chosen = Some(path);
                    }
                    let usual = chosen.is_none();
                    kit.locked(usual, |kit| {
                        let reset = Rect::from_min_size(row.min + vec2(182.0, 0.0), vec2(230.0, 40.0));
                        let shown = kit.t("Usar a pasta do Windows", "Use the Windows folder");
                        let response = folder_button(kit, reset, &format!("reset {key}"), &format!("{shown}: {name}"), shown);
                        if response.clicked() {
                            *chosen = None;
                            *kit.focus = Some(format!("choose {key}"));
                        }
                        response.on_disabled_hover_text(kit.t("Já é a pasta do Windows", "Already the Windows folder"));
                    });
                    card.space(12.0);
                });
            }
        });
    });
}

/// Botão cujo nome falado diz também de que pasta é.
fn folder_button(kit: &mut Kit, rect: Rect, key: &str, spoken: &str, shown: &str) -> egui::Response {
    let response = kit.control(key, spoken, rect, Role::Button, State::default());
    let amount = crate::motion::hover(kit.ui, &response, "folder-hover");
    kit.fill(rect, theme::BUTTON.lerp_to_gamma(egui::Color32::WHITE, amount * 0.08));
    kit.paint(rect.shrink2(vec2(10.0, 0.0)), Align2::CENTER_CENTER, shown, regular(16.0), kit.ink());
    kit.ring(&response);
    response
}

fn corners(kit: &mut Kit, area: Rect, badge: &str, title: &str, corner: &mut Option<Corner>) {
    let options = [
        (Corner::TopLeft, "top left", kit.t("Canto superior esquerdo", "Top left corner")),
        (Corner::TopRight, "top right", kit.t("Canto superior direito", "Top right corner")),
        (Corner::BottomLeft, "bottom left", kit.t("Canto inferior esquerdo", "Bottom left corner")),
        (Corner::BottomRight, "bottom right", kit.t("Canto inferior direito", "Bottom right corner")),
    ];
    let size = (area.size() - vec2(2.0, 2.0)) / 2.0;
    for (slot, (option, key, name)) in options.into_iter().enumerate() {
        let place = vec2((slot % 2) as f32 * (size.x + 2.0), (slot / 2) as f32 * (size.y + 2.0));
        let rect = Rect::from_min_size(area.min + place, size);
        let selected = *corner == Some(option);
        let state = State { selected: Some(selected), ..Default::default() };
        let response = kit.control(&format!("{badge} {key}"), &format!("{title}: {name}"), rect, Role::RadioButton, state);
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
}
