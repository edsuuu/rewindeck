use egui::{Align2, Rect, Response, Ui, accesskit::Role, pos2, vec2};
use rewindeck_core::{
    contract::{Corner, Request},
    hotkeys::Action,
};

use super::{Page, Screen, Submenu, Turn};
use crate::{
    icons,
    kit::{Kit, State},
    text,
    theme::{self, bold, regular},
};

const ROW: f32 = 44.0;

pub(super) fn opener(submenu: Submenu) -> &'static str {
    match submenu {
        Submenu::Replay => "replay",
        Submenu::Record => "record",
    }
}

struct Row<'a> {
    key: &'a str,
    icon: &'a str,
    name: &'a str,
    shortcut: Option<Action>,
}

impl Screen {
    pub(super) fn menu(&mut self, kit: &mut Kit, turn: &mut Turn) {
        self.quick_actions(kit, turn);

        let (snapshot, accent) = (turn.snapshot, theme::ACCENT);
        let on = snapshot.replay.is_some();
        let state = if on { kit.t("Ligado", "On") } else { kit.t("Desligado", "Off") };
        let detail = snapshot.replay.map(|kept| format!("{} {}", text::clock(kept), kit.t("guardados", "kept"))).unwrap_or_default();
        let tile = Tile { submenu: Submenu::Replay, name: "Replay", x: 720.0, on, state, detail };
        self.big_tile(kit, &tile, |ui, rect| icons::replay(ui.painter(), rect, if on { accent } else { theme::TEXT }, false));
        if self.submenu == Some(Submenu::Replay) {
            self.replay_rows(kit, turn);
        }

        let on = snapshot.recording.is_some();
        let state = if on { kit.t("Gravando", "Recording") } else { kit.t("Não está gravando", "Not recording") };
        let detail = snapshot.recording.map(text::clock).unwrap_or_default();
        let tile = Tile { submenu: Submenu::Record, name: kit.t("Gravar", "Record"), x: 960.0, on, state, detail };
        self.big_tile(kit, &tile, |ui, rect| icons::record(ui.painter(), rect, if on { accent } else { theme::TEXT }, on));
        if self.submenu == Some(Submenu::Record) {
            self.record_rows(kit, turn);
        }

        self.gallery_and_settings(kit, turn);
        self.close_submenu_outside(kit);
    }

    fn quick_actions(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let on = turn.config.indicators.fps.is_some();
        let state = if on { kit.t("Ligado", "On") } else { kit.t("Desligado", "Off") };
        if quick(kit, 0, "fps", (icons::SPEED, kit.t("Contador de FPS", "FPS counter"), state), Some(on)).clicked() {
            turn.config.indicators.fps = if on { None } else { Some(Corner::TopLeft) };
        }
        let name = kit.t("Diagnóstico", "Diagnostics");
        let detail = kit.t("Partes pretas no vídeo", "Black areas in videos");
        if quick(kit, 1, "diagnostics", (icons::WRENCH, name, detail), None).clicked() {
            self.go(Page::Diagnostics, "diagnostics");
        }
    }

    fn big_tile(&mut self, kit: &mut Kit, tile: &Tile, drawing: impl FnOnce(&Ui, Rect)) {
        let rect = kit.rect(tile.x, 160.0, 240.0, 240.0);
        let opened = self.submenu == Some(tile.submenu);
        let key = opener(tile.submenu);
        let value = format!("{} {}", tile.state, tile.detail);
        let response = kit.tile(key, tile.name, rect, State { value: Some(value.trim()), ..Default::default() });
        kit.ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(opened));
        if opened {
            kit.fill(rect, theme::SELECTED);
            kit.fill(Rect::from_min_size(rect.min, vec2(240.0, 3.0)), theme::ACCENT);
        }
        let line = |y: f32, height: f32| Rect::from_min_size(rect.min + vec2(8.0, y), vec2(224.0, height));
        kit.paint(line(18.0, 26.0), Align2::CENTER_CENTER, tile.name, bold(18.0), theme::TEXT);
        drawing(kit.ui, Rect::from_center_size(rect.min + vec2(120.0, 120.0), vec2(120.0, 120.0)));
        let color = if tile.on { theme::ACCENT } else { theme::MUTED };
        kit.paint(line(192.0, 22.0), Align2::CENTER_CENTER, tile.state, if tile.on { bold(16.0) } else { regular(16.0) }, color);
        kit.paint(line(214.0, 17.0), Align2::CENTER_CENTER, &tile.detail, regular(12.0), theme::MUTED);
        kit.ring(&response);
        if response.clicked() {
            self.submenu = (!opened).then_some(tile.submenu);
            self.focus = Some(if opened { key.into() } else { format!("{key} toggle") });
        }
    }

    fn replay_rows(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let on = turn.snapshot.replay.is_some();
        let (icon, name) = if on { (icons::STOP, kit.t("Desligar", "Turn off")) } else { (icons::PLAY, kit.t("Ligar", "Turn on")) };
        let toggle = Row { key: "replay toggle", icon, name, shortcut: Some(Action::ToggleReplay) };
        if row(kit, turn, (720.0, 0.0), &toggle).clicked() {
            self.submenu = None;
            self.focus = Some("replay".into());
            turn.requests.push(if on { Request::ReplayOff } else { Request::ReplayOn });
        }
        kit.locked(!turn.snapshot.replay.is_some_and(|kept| kept > 0), |kit| {
            let save = Row { key: "replay save", icon: icons::SAVE, name: kit.t("Salvar", "Save"), shortcut: Some(Action::SaveReplay) };
            let response = row(kit, turn, (720.0, ROW), &save);
            if response.clicked() {
                self.submenu = None;
                self.focus = Some("replay".into());
                turn.requests.push(Request::SaveReplay);
            }
            response.on_disabled_hover_text(kit.t("Ligue o Replay para ter o que salvar", "Turn Replay on to have something to save"));
        });
        self.settings_row(kit, turn, (720.0, 2.0 * ROW), "replay settings", "replay");
    }

    fn record_rows(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let on = turn.snapshot.recording.is_some();
        let (icon, name) = if on { (icons::STOP, kit.t("Parar", "Stop")) } else { (icons::PLAY, kit.t("Começar", "Start")) };
        if row(kit, turn, (960.0, 0.0), &Row { key: "record toggle", icon, name, shortcut: Some(Action::Record) }).clicked() {
            self.submenu = None;
            self.focus = Some("record".into());
            turn.requests.push(if on { Request::StopRecording } else { Request::StartRecording });
        }
        self.settings_row(kit, turn, (960.0, ROW), "record settings", "record");
    }

    fn settings_row(&mut self, kit: &mut Kit, turn: &Turn, (x, y): (f32, f32), key: &str, opener: &'static str) {
        kit.fill(kit.rect(x, 400.0 + y, 240.0, 1.0), theme::OUTLINE);
        let settings = Row { key, icon: "", name: kit.t("Configurações", "Settings"), shortcut: None };
        if row(kit, turn, (x, y + 1.0), &settings).clicked() {
            self.go(Page::Recording, opener);
        }
    }

    fn gallery_and_settings(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let rect = kit.rect(1240.0, 160.0, 240.0, 120.0);
        let name = kit.t("Galeria", "Gallery");
        let response = kit.tile("gallery", name, rect, State::default());
        kit.icon(rect.min + vec2(86.0, 60.0), icons::SLATE, 48.0, theme::TEXT);
        let label = Rect::from_min_size(rect.min + vec2(122.0, 40.0), vec2(110.0, 40.0));
        kit.paint(label, Align2::LEFT_CENTER, name, bold(18.0), theme::TEXT);
        kit.ring(&response);
        if response.clicked() {
            self.go(Page::Gallery, "gallery");
        }

        let on = turn.config.audio.microphone;
        let rect = kit.rect(1240.0, 300.0, 120.0, 100.0);
        let name = kit.t("Microfone", "Microphone");
        let response = kit.tile("microphone", name, rect, State { selected: Some(on), ..Default::default() });
        let (icon, color) = if on { (icons::MIC, theme::ACCENT) } else { (icons::MIC_OFF, theme::TEXT) };
        kit.icon(rect.center(), icon, 48.0, color);
        kit.ring(&response);
        if response.clicked() {
            turn.config.audio.microphone = !on;
        }
        response.on_hover_text(if on {
            kit.t("Microfone ligado", "Microphone on")
        } else {
            kit.t("Microfone desligado", "Microphone off")
        });

        let rect = kit.rect(1360.0, 300.0, 120.0, 100.0);
        let name = kit.t("Configurações", "Settings");
        let response = kit.tile("settings", name, rect, State::default());
        kit.icon(rect.center(), icons::GEAR, 48.0, theme::TEXT);
        kit.ring(&response);
        if response.clicked() {
            self.go(Page::Settings, "settings");
        }
        response.on_hover_text(name);
    }

    fn close_submenu_outside(&mut self, kit: &Kit) {
        let Some(submenu) = self.submenu else { return };
        let x = if submenu == Submenu::Replay { 720.0 } else { 960.0 };
        let menu = kit.rect(x, 160.0, 240.0, 240.0 + 3.0 * ROW + 1.0);
        let outside =
            |ui: &Ui| ui.input(|input| input.pointer.any_click() && input.pointer.interact_pos().is_some_and(|at| !menu.contains(at)));
        if outside(kit.ui) {
            self.submenu = None;
        }
    }
}

struct Tile<'a> {
    submenu: Submenu,
    name: &'a str,
    x: f32,
    on: bool,
    state: &'a str,
    detail: String,
}

fn quick(kit: &mut Kit, slot: u8, key: &str, (icon, name, detail): (&str, &str, &str), on: Option<bool>) -> Response {
    let rect = kit.rect(440.0, 160.0 + 120.0 * f32::from(slot), 240.0, 120.0);
    let response = kit.tile(key, name, rect, State { selected: on, value: Some(detail) });
    let lit = if on == Some(true) { theme::ACCENT } else { theme::TEXT };
    kit.icon(rect.min + vec2(47.0, 60.0), icon, 48.0, lit);
    kit.paint(Rect::from_min_size(rect.min + vec2(81.0, 38.0), vec2(155.0, 26.0)), Align2::LEFT_CENTER, name, bold(18.0), theme::TEXT);
    let muted = if on == Some(true) { theme::ACCENT } else { theme::MUTED };
    kit.paint(Rect::from_min_size(rect.min + vec2(81.0, 63.0), vec2(155.0, 18.0)), Align2::LEFT_CENTER, detail, regular(12.0), muted);
    kit.ring(&response);
    response
}

/// Linha de 44 px do menu que desce do bloco.
fn row(kit: &mut Kit, turn: &Turn, (x, y): (f32, f32), row: &Row) -> Response {
    let rect = kit.rect(x, 400.0 + y, 240.0, ROW);
    let shortcut = row.shortcut.and_then(|action| turn.config.hotkeys.get(&action)).map(text::combo).unwrap_or_default();
    let state = State { value: (!shortcut.is_empty()).then_some(shortcut.as_str()), ..Default::default() };
    let response = kit.control(row.key, row.name, rect, Role::MenuItem, state);
    kit.fill(rect, theme::SELECTED);
    kit.icon(pos2(rect.left() + 22.0, rect.center().y), row.icon, 24.0, kit.ink());
    let label = Rect::from_min_max(pos2(rect.left() + 41.0, rect.top()), rect.max);
    kit.paint(label, Align2::LEFT_CENTER, row.name, regular(18.0), kit.ink());
    let shortcut_area = Rect::from_min_max(pos2(rect.left() + 110.0, rect.top()), rect.max - vec2(12.0, 0.0));
    kit.paint(shortcut_area, Align2::RIGHT_CENTER, &shortcut, regular(12.0), theme::MUTED);
    kit.ring(&response);
    response
}
