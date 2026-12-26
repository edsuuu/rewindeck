use std::path::PathBuf;

use egui::{Align2, Color32, Rect, ScrollArea, Sense, Spinner, UiBuilder, accesskit::Role, pos2, scroll_area::ScrollBarVisibility, vec2};
use rewindeck_core::{
    contract::{Request, SECOND, Tick},
    hotkeys::Action,
    text::Language,
};

use super::{Screen, Turn};
use crate::{
    icons,
    kit::{Kit, Range, State, Weight},
    shell::{Library, Playback, Player, Shell, Video, VideoState},
    text,
    theme::{self, bold, regular},
};

const ROW: f32 = 104.0;
/// O controle anda em décimos de segundo; a seta, em segundos.
const TENTH: Tick = SECOND / 10;
/// Trecho mais curto que dá para cortar.
const SHORTEST: u32 = 10;

#[derive(Debug, Default)]
pub(super) struct Gallery {
    selected: Option<PathBuf>,
    /// Estado do vídeo escolhido na última ida ao tocador. Mudou, precisa ir de novo.
    state: Option<VideoState>,
    /// Por que o tocador recusou o vídeo escolhido.
    refusal: Option<String>,
    /// Começo e fim do corte, em décimos. `None`: sem cortar.
    trim: Option<(u32, u32)>,
    asking_to_delete: bool,
    message: Option<Message>,
}

#[derive(Debug)]
enum Message {
    TrimAsked,
    Failed(String),
}

impl Gallery {
    /// Esc fecha a pergunta, se houver uma.
    pub fn cancel(&mut self) -> bool {
        std::mem::take(&mut self.asking_to_delete)
    }

    pub fn is_asking(&self) -> bool {
        self.asking_to_delete
    }

    /// Põe o vídeo escolhido no tocador, se ele já puder ser aberto.
    fn load(&mut self, player: &mut dyn Player) {
        player.close();
        self.refusal = None;
        if self.state == Some(VideoState::Ready)
            && let Some(path) = &self.selected
        {
            self.refusal = player.open(path).err();
        }
    }
}

impl Screen {
    /// Solta o vídeo aberto: arquivo preso no tocador não pode ser apagado no Windows.
    pub(super) fn leave_gallery(&mut self, shell: &mut dyn Shell) {
        if self.gallery.selected.is_some() {
            shell.player().close();
            self.textures.forget_gallery();
        }
        self.gallery = Gallery::default();
    }

    pub(super) fn gallery(&mut self, kit: &mut Kit, turn: &mut Turn) {
        kit.locked(self.gallery.asking_to_delete, |kit| {
            self.list(kit, turn);
            self.viewer(kit, turn);
            self.gallery_buttons(kit, turn);
        });
        if self.gallery.asking_to_delete {
            self.delete_question(kit, turn);
        }
    }

    fn select(&mut self, turn: &mut Turn, video: &Video) {
        self.gallery = Gallery { selected: Some(video.path.clone()), state: Some(video.state), ..Default::default() };
        self.gallery.load(turn.shell.player());
    }

    fn list(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let area = kit.rect(340.0, 160.0, 300.0, 782.0);
        kit.fill(area, theme::BAR);
        kit.text(kit.rect(356.0, 172.0, 268.0, 26.0), Align2::LEFT_CENTER, kit.t("Galeria", "Gallery"), bold(18.0), theme::TEXT);
        let rows = kit.rect(340.0, 210.0, 300.0, 732.0);
        // Copiado para a lista não prender o `shell` enquanto um clique abre outro vídeo.
        let videos = match turn.shell.library() {
            Library::Loading => return skeleton(kit, rows),
            Library::Failed(_) => return,
            Library::Ready([]) => return,
            Library::Ready(videos) => videos.to_vec(),
        };
        let count = match videos.len() {
            1 => kit.t("1 vídeo", "1 video").to_owned(),
            count => format!("{count} {}", kit.t("vídeos", "videos")),
        };
        kit.text(kit.rect(500.0, 172.0, 124.0, 26.0), Align2::RIGHT_CENTER, &count, regular(12.0), theme::MUTED);
        if let Some(path) = &self.gallery.selected {
            let state = videos.iter().find(|video| video.path == *path).map(|video| video.state);
            if state.is_none() {
                turn.shell.player().close();
                self.gallery = Gallery::default();
            } else if state != self.gallery.state {
                // A gravação terminou, ou o arquivo foi consertado.
                self.gallery.state = state;
                self.gallery.load(turn.shell.player());
            }
        }
        if self.gallery.selected.is_none()
            && let Some(video) = videos.iter().find(|video| video.state == VideoState::Ready).or(videos.first())
        {
            self.select(turn, video);
        }

        let mut clicked = None;
        let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(rows).id_salt("videos"));
        ui.shrink_clip_rect(rows);
        ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show_viewport(
            &mut ui,
            |ui, viewport| {
                ui.set_height(ROW * videos.len() as f32);
                // Uma linha a mais de cada lado, para as setas terem para onde ir.
                let first = ((viewport.min.y / ROW) as usize).saturating_sub(1);
                let last = ((viewport.max.y / ROW) as usize + 2).min(videos.len());
                let corner = ui.max_rect().min;
                for (index, video) in videos.iter().enumerate().take(last).skip(first) {
                    let rect = Rect::from_min_size(corner + vec2(8.0, ROW * index as f32), vec2(278.0, ROW - 4.0));
                    let mut kit = kit.over(ui);
                    if self.video_row(&mut kit, rect, index, video) {
                        clicked = Some(index);
                    }
                }
            },
        );
        if let Some(video) = clicked.and_then(|index| videos.get(index)) {
            self.select(turn, video);
        }
    }

    fn video_row(&mut self, kit: &mut Kit, rect: Rect, index: usize, video: &Video) -> bool {
        let selected = self.gallery.selected.as_ref() == Some(&video.path);
        let name = video.name();
        let length = video.length.map(text::clock).unwrap_or_default();
        let detail = match video.state {
            VideoState::Ready => text::bytes(kit.language, video.bytes),
            VideoState::Recording => kit.t("Gravando", "Recording").into(),
            VideoState::Broken => kit.t("Não abre", "Can't open").into(),
        };
        let value = format!("{length} {detail}");
        let state = State { selected: Some(selected), value: Some(value.trim()) };
        let response = kit.control(&format!("video {index}"), &name, rect, Role::ListBoxOption, state);
        if selected || response.hovered() {
            kit.fill(rect, theme::BUTTON);
        }
        if selected {
            kit.fill(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), theme::ACCENT);
        }
        let picture = Rect::from_min_size(rect.min + vec2(8.0, 5.0), vec2(160.0, 90.0));
        kit.fill(picture, theme::FIELD);
        match self.textures.thumbnail(kit.ui.ctx(), video) {
            Some(texture) => {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                kit.ui.painter().image(texture, picture, whole, Color32::WHITE);
            }
            None => {
                let icon = if video.state == VideoState::Broken { icons::WARNING } else { icons::VIDEO };
                kit.icon(picture.center(), icon, 32.0, theme::MUTED);
            }
        }
        if !length.is_empty() {
            let width = 12.0 + 6.5 * length.len() as f32;
            let tag = Rect::from_min_max(picture.max - vec2(width, 18.0), picture.max);
            kit.fill(tag, theme::BAR);
            kit.paint(tag, Align2::CENTER_CENTER, &length, regular(12.0), theme::TEXT);
        }
        let mut label = Rect::from_min_size(rect.min + vec2(178.0, 6.0), vec2(94.0, 62.0));
        if let Some(game) = &video.game {
            kit.elided(label, Align2::LEFT_TOP, game, bold(12.0), theme::TEXT, 1);
            label.min.y += 18.0;
        }
        let rows = if video.game.is_some() { 2 } else { 3 };
        kit.elided(label, Align2::LEFT_TOP, &video.title(), regular(14.0), theme::TEXT, rows);
        let ink = match video.state {
            VideoState::Recording => theme::ACCENT,
            VideoState::Broken => theme::WARN,
            VideoState::Ready if selected || response.hovered() => theme::TEXT,
            VideoState::Ready => theme::MUTED,
        };
        kit.paint(Rect::from_min_size(rect.min + vec2(178.0, 74.0), vec2(94.0, 18.0)), Align2::LEFT_CENTER, &detail, regular(12.0), ink);
        kit.ring(&response);
        // Clicar no escolhido só serve para tentar de novo o que o tocador recusou.
        response.clicked() && (!selected || self.gallery.refusal.is_some())
    }

    fn viewer(&mut self, kit: &mut Kit, turn: &mut Turn) {
        kit.fill(kit.rect(660.0, 160.0, 660.0, 782.0), theme::PANEL);
        kit.fill(kit.rect(660.0, 160.0, 660.0, 6.0), theme::ACCENT);
        let stage = kit.rect(670.0, 176.0, 640.0, 360.0);
        kit.fill(stage, theme::SELECTED);
        let videos = match turn.shell.library() {
            Library::Loading => return loading(kit, turn, stage),
            Library::Failed(reason) => {
                let reason = reason.to_owned();
                let title = kit.t("Não deu para ler a pasta de vídeos", "Couldn't read the videos folder");
                return explain(kit, stage, icons::WARNING, title, &reason);
            }
            Library::Ready(videos) => videos,
        };
        let video = videos.iter().find(|video| Some(&video.path) == self.gallery.selected.as_ref()).cloned();
        let Some(video) = video else {
            let key = |action, fallback: &str| turn.config.hotkeys.get(&action).map_or(fallback.to_owned(), text::combo);
            let (record, save) = (key(Action::Record, "Gravar"), key(Action::SaveReplay, "Salvar"));
            let help = match kit.language {
                Language::Portuguese => {
                    format!("{record} começa uma gravação. Com o Replay ligado, {save} salva o que já aconteceu.")
                }
                Language::English => {
                    format!("{record} starts a recording. With Replay on, {save} saves what already happened.")
                }
            };
            return explain(kit, stage, icons::SLATE, kit.t("Nenhum vídeo ainda", "No videos yet"), &help);
        };

        match video.state {
            VideoState::Recording => {
                let help = kit.t("Dá para abrir quando a gravação terminar.", "You can open it when the recording ends.");
                explain(kit, stage, icons::VIDEO, kit.t("Este vídeo ainda está sendo gravado", "This video is still being recorded"), help);
            }
            VideoState::Broken => {
                let help = kit.t(
                    "O arquivo está incompleto ou não é um vídeo que o Rewindeck entende.",
                    "The file is incomplete or isn't a video Rewindeck understands.",
                );
                explain(kit, stage, icons::WARNING, kit.t("Este vídeo não abre", "This video can't be opened"), help);
            }
            VideoState::Ready => self.playing(kit, turn, stage, &video),
        }
        self.about(kit, &video);
    }

    fn playing(&mut self, kit: &mut Kit, turn: &mut Turn, stage: Rect, video: &Video) {
        let player = turn.shell.player();
        let Some(playback) = player.playback() else {
            let title = kit.t("O tocador não abriu este vídeo", "The player couldn't open this video");
            return explain(kit, stage, icons::WARNING, title, self.gallery.refusal.as_deref().unwrap_or_default());
        };
        let frame = player.frame();
        let shape = frame.as_ref().map_or(vec2(16.0, 9.0), |frame| vec2(frame.width() as f32, frame.height() as f32));
        if let Some(texture) = self.textures.video(kit.ui.ctx(), frame) {
            // Monitor que não é 16:9 entra com faixas, nunca esticado.
            let size = shape * (stage.width() / shape.x).min(stage.height() / shape.y);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            kit.ui.painter().image(texture, Rect::from_center_size(stage.center(), size), whole, Color32::WHITE);
        }
        let click = kit.ui.interact(stage, kit.ui.scope_id().with("stage"), Sense::CLICK - Sense::FOCUSABLE);
        if click.clicked() {
            player.play(!playback.playing);
        }
        if playback.playing {
            kit.ui.ctx().request_repaint();
        }
        self.controls(kit, turn, playback);
        self.timeline(kit, turn, playback, video);
    }

    /// Barra de 72 px: tocar, tempo, corte e volume.
    fn controls(&mut self, kit: &mut Kit, turn: &mut Turn, playback: Playback) {
        let bar = kit.rect(670.0, 536.0, 640.0, 72.0);
        kit.fill(bar, theme::SELECTED);
        let (icon, name) = if playback.playing { (icons::PAUSE, kit.t("Pausar", "Pause")) } else { (icons::PLAY, kit.t("Tocar", "Play")) };
        if kit.icon_button(kit.rect(682.0, 548.0, 48.0, 48.0), "play", name, icon).clicked() {
            let player = turn.shell.player();
            // No fim, tocar recomeça; com corte, recomeça do trecho.
            let start = self.gallery.trim.map_or(0, |(from, _)| Tick::from(from) * TENTH);
            if !playback.playing && playback.position >= playback.length {
                player.seek(start);
            }
            player.play(!playback.playing);
        }
        let time = format!("{} / {}", text::clock(playback.position), text::clock(playback.length));
        kit.text(kit.rect(744.0, 536.0, 170.0, 72.0), Align2::LEFT_CENTER, &time, regular(16.0), theme::TEXT);

        let length = tenths(playback.length);
        let trimming = self.gallery.trim.is_some();
        kit.locked(length < 2 * SHORTEST, |kit| {
            let rect = kit.rect(1000.0, 548.0, 110.0, 48.0);
            let name = kit.t("Cortar", "Trim");
            let state = State { selected: Some(trimming), ..Default::default() };
            let response = kit.control("trim", name, rect, Role::Switch, state);
            let ink = if trimming { theme::ACCENT } else { kit.ink() };
            if response.hovered() {
                kit.fill(rect, theme::BUTTON);
            }
            kit.icon(rect.min + vec2(24.0, 24.0), icons::SCISSORS, 26.0, ink);
            kit.paint(Rect::from_min_max(rect.min + vec2(44.0, 0.0), rect.max), Align2::LEFT_CENTER, name, regular(16.0), ink);
            kit.ring(&response);
            if response.clicked() {
                self.gallery.trim = (!trimming).then_some((0, length));
                self.gallery.message = None;
            }
            response.on_disabled_hover_text(kit.t("Curto demais para cortar", "Too short to trim"));
        });

        kit.icon(kit.rect(1126.0, 548.0, 32.0, 48.0).center(), icons::SPEAKER, 24.0, theme::TEXT);
        let rail = kit.rect(1166.0, 571.0, 126.0, 2.0);
        let mut percent = (playback.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        let before = percent;
        let caption = format!("{percent}%");
        let range = Range { key: "volume", name: "Volume", min: 0, max: 100, step: 1, stride: 5, caption: &caption };
        let response = kit.range(rail.expand2(vec2(6.0, 14.0)), rail, &range, &mut percent);
        kit.fill(rail, theme::RAIL);
        kit.knob(pos2(range.place(rail, percent), rail.center().y), &response);
        if percent != before {
            turn.shell.player().set_volume(percent as f32 / 100.0);
        }
    }

    fn timeline(&mut self, kit: &mut Kit, turn: &mut Turn, playback: Playback, video: &Video) {
        let length = tenths(playback.length).max(1);
        let rail = kit.rect(684.0, 634.0, 612.0, 8.0);
        let mut position = tenths(playback.position).min(length);
        let before = position;
        let caption = text::clock(playback.position);
        let name = kit.t("Posição no vídeo", "Position in the video");
        let range = Range { key: "position", name, min: 0, max: length, step: 1, stride: 10, caption: &caption };
        let response = kit.range(rail.expand2(vec2(6.0, 8.0)), rail, &range, &mut position);
        if position != before {
            turn.shell.player().seek(Tick::from(position) * TENTH);
        }
        kit.fill(rail, theme::OUTLINE);
        let (from, to) = self.gallery.trim.unwrap_or((0, position));
        let mut lit = rail;
        lit.min.x = range.place(rail, from);
        lit.max.x = range.place(rail, to);
        kit.fill(lit, theme::ACCENT);
        kit.knob(pos2(range.place(rail, position), rail.center().y), &response);

        let Some((from, to)) = self.gallery.trim else { return };
        let (from, to) = (from.min(length), to.min(length));
        let mut trim = (from, to);
        // As alças param a um segundo uma da outra.
        let caption = text::clock(Tick::from(from) * TENTH);
        let start = Range { key: "trim start", name: kit.t("Começo do corte", "Trim start"), max: length, caption: &caption, ..range };
        if handle(kit, rail, &start, &mut trim.0) {
            trim.0 = trim.0.min(to.saturating_sub(SHORTEST));
            turn.shell.player().seek(Tick::from(trim.0) * TENTH);
        }
        let caption = text::clock(Tick::from(to) * TENTH);
        let end = Range { key: "trim end", name: kit.t("Fim do corte", "Trim end"), max: length, caption: &caption, ..range };
        if handle(kit, rail, &end, &mut trim.1) {
            trim.1 = trim.1.max(from + SHORTEST).min(length);
            turn.shell.player().seek(Tick::from(trim.1) * TENTH);
        }
        self.gallery.trim = Some(trim);

        let [start, end] = [trim.0, trim.1].map(|tenths| Tick::from(tenths) * TENTH);
        let summary = match kit.language {
            Language::Portuguese => {
                format!("De {} a {}: {} no total", text::clock(start), text::clock(end), text::clock(end - start))
            }
            Language::English => {
                format!("From {} to {}: {} in total", text::clock(start), text::clock(end), text::clock(end - start))
            }
        };
        kit.text(kit.rect(684.0, 774.0, 400.0, 22.0), Align2::LEFT_CENTER, &summary, regular(16.0), theme::TEXT);
        let note = kit.t(
            "O corte não perde qualidade e pode começar até 1 segundo antes.",
            "Trimming keeps the quality and may start up to 1 second earlier.",
        );
        kit.text(kit.rect(684.0, 798.0, 400.0, 18.0), Align2::LEFT_CENTER, note, regular(12.0), theme::MUTED);
        kit.locked(trim == (0, length), |kit| {
            let response =
                kit.button(kit.rect(1116.0, 772.0, 180.0, 48.0), "save trim", kit.t("Salvar corte", "Save trim"), Weight::Main, 16.0);
            if response.clicked() {
                turn.shell.player().play(false);
                turn.requests.push(Request::Trim { source: video.path.clone(), from: start, to: end });
                self.gallery.trim = None;
                self.gallery.message = Some(Message::TrimAsked);
                self.focus = Some("trim".into());
            }
            response.on_disabled_hover_text(kit.t("Mova uma das alças", "Move one of the handles"));
        });
    }

    /// Nome, tamanho e o que aconteceu com o último pedido.
    fn about(&mut self, kit: &mut Kit, video: &Video) {
        let name = video.name();
        let rect = kit.rect(684.0, 680.0, 612.0, 48.0);
        kit.elided(rect, Align2::LEFT_TOP, &name, bold(18.0), theme::TEXT, 2);
        kit.say(rect, &name);
        let length = video.length.map(|length| format!("{}, ", text::clock(length))).unwrap_or_default();
        let detail = format!("{length}{}", text::bytes(kit.language, video.bytes));
        kit.text(kit.rect(684.0, 728.0, 612.0, 22.0), Align2::LEFT_CENTER, &detail, regular(16.0), theme::MUTED);
        let area = kit.rect(684.0, 846.0, 612.0, 44.0);
        match &self.gallery.message {
            Some(Message::TrimAsked) => {
                let message = kit.t(
                    "Cortando. O vídeo novo entra na lista quando ficar pronto, e o original fica como está.",
                    "Trimming. The new video joins the list when it's ready, and the original stays as it is.",
                );
                kit.icon(pos2(area.left() + 16.0, area.center().y), icons::CHECK, 28.0, theme::ACCENT);
                let label = Rect::from_min_max(pos2(area.left() + 46.0, area.top()), area.max);
                kit.text(label, Align2::LEFT_CENTER, message, regular(16.0), theme::TEXT);
            }
            Some(Message::Failed(reason)) => {
                let label = Rect::from_min_max(pos2(area.left() + 46.0, area.top()), area.max);
                kit.icon(pos2(area.left() + 16.0, area.center().y), icons::WARNING, 28.0, theme::WARN);
                kit.elided(label, Align2::LEFT_CENTER, reason, regular(16.0), theme::TEXT, 2);
                kit.say(label, reason);
            }
            None => {}
        }
    }

    fn gallery_buttons(&mut self, kit: &mut Kit, turn: &mut Turn) {
        self.back_button(kit, 0);
        if kit.side_button(1, "folder", kit.t("Abrir a pasta", "Open folder"), Weight::Common).clicked()
            && let Err(reason) = turn.shell.open_videos_folder()
        {
            self.gallery.message = Some(Message::Failed(reason));
        }
        let selected = match turn.shell.library() {
            Library::Failed(_) => {
                if kit.side_button(2, "reload", kit.t("Tentar de novo", "Try again"), Weight::Main).clicked() {
                    turn.shell.reload();
                }
                return;
            }
            Library::Loading => return,
            Library::Ready(videos) => videos.iter().find(|video| Some(&video.path) == self.gallery.selected.as_ref()),
        };
        let Some(state) = selected.map(|video| video.state) else { return };
        kit.locked(state == VideoState::Recording, |kit| {
            let response = kit.side_button(2, "delete", kit.t("Excluir", "Delete"), Weight::Common);
            if response.clicked() {
                self.gallery.asking_to_delete = true;
                self.focus = Some("keep".into());
            }
            response.on_disabled_hover_text(kit.t("Ainda está sendo gravado", "Still being recorded"));
        });
    }

    fn delete_question(&mut self, kit: &mut Kit, turn: &mut Turn) {
        let Some(path) = self.gallery.selected.clone() else {
            self.gallery.asking_to_delete = false;
            return;
        };
        kit.fill(kit.ui.ctx().content_rect(), theme::SCRIM);
        kit.fill(kit.rect(720.0, 400.0, 480.0, 240.0), theme::PANEL);
        kit.fill(kit.rect(720.0, 400.0, 480.0, 6.0), theme::WARN);
        let title = kit.t("Mandar para a lixeira?", "Move to the recycle bin?");
        kit.text(kit.rect(750.0, 430.0, 420.0, 26.0), Align2::LEFT_CENTER, title, bold(18.0), theme::TEXT);
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let rect = kit.rect(750.0, 470.0, 420.0, 66.0);
        kit.elided(rect, Align2::LEFT_TOP, &name, regular(16.0), theme::TEXT, 3);
        kit.say(rect, &name);
        if kit.button(kit.rect(750.0, 554.0, 200.0, 56.0), "keep", kit.t("Manter", "Keep"), Weight::Common, 16.0).clicked() {
            self.gallery.asking_to_delete = false;
            self.focus = Some("delete".into());
        }
        if kit.button(kit.rect(970.0, 554.0, 200.0, 56.0), "confirm", kit.t("Excluir", "Delete"), Weight::Main, 16.0).clicked() {
            turn.shell.player().close();
            self.gallery.asking_to_delete = false;
            match turn.shell.delete(&path) {
                Ok(()) => {
                    self.gallery = Gallery::default();
                    self.focus = Some("back".into());
                }
                Err(reason) => {
                    // O arquivo continua lá: volta ao tocador, que foi fechado para soltá-lo.
                    self.gallery.load(turn.shell.player());
                    self.gallery.message = Some(Message::Failed(reason));
                    self.focus = Some("delete".into());
                }
            }
        }
    }
}

fn tenths(tick: Tick) -> u32 {
    u32::try_from(tick / TENTH).unwrap_or(0)
}

/// Alça do corte, embaixo da linha do tempo. Verdadeiro se andou.
fn handle(kit: &mut Kit, rail: Rect, range: &Range, value: &mut u32) -> bool {
    let before = *value;
    let tip = pos2(range.place(rail, before), rail.bottom() + 6.0);
    let area = Rect::from_min_size(pos2(tip.x - 12.0, tip.y - 2.0), vec2(24.0, 24.0));
    let response = kit.range(area, rail, range, value);
    let touched = response.hovered() || response.dragged() || response.has_focus();
    icons::handle(kit.ui.painter(), tip, if touched { theme::ACCENT } else { theme::RAIL });
    kit.ring(&response);
    // Clicar na alça sem arrastar não a tira do lugar.
    if response.clicked() {
        *value = before;
    }
    *value != before
}

/// Palco sem vídeo: ícone, o que houve e o que fazer.
pub(crate) fn explain(kit: &mut Kit, stage: Rect, icon: &str, title: &str, detail: &str) {
    let color = if icon == icons::WARNING { theme::WARN } else { theme::MUTED };
    kit.icon(stage.center() - vec2(0.0, 62.0), icon, 64.0, color);
    let line = |y: f32, height: f32| Rect::from_center_size(stage.center() + vec2(0.0, y), vec2(520.0, height));
    kit.text(line(6.0, 28.0), Align2::CENTER_CENTER, title, bold(18.0), theme::TEXT);
    let detail_area = line(52.0, 48.0);
    kit.elided(detail_area, Align2::CENTER_TOP, detail, regular(16.0), theme::MUTED, 2);
    kit.say(detail_area, detail);
}

fn skeleton(kit: &Kit, rows: Rect) {
    for slot in 0..6 {
        let corner = rows.min + vec2(16.0, 5.0 + ROW * slot as f32);
        kit.fill(Rect::from_min_size(corner, vec2(160.0, 90.0)), theme::FIELD);
        kit.fill(Rect::from_min_size(corner + vec2(170.0, 6.0), vec2(90.0, 12.0)), theme::FIELD);
        kit.fill(Rect::from_min_size(corner + vec2(170.0, 26.0), vec2(64.0, 12.0)), theme::FIELD);
    }
}

fn loading(kit: &mut Kit, turn: &Turn, stage: Rect) {
    let message = kit.t("Lendo a pasta de vídeos…", "Reading the videos folder…");
    let line = Rect::from_center_size(stage.center() + vec2(0.0, 40.0), vec2(520.0, 28.0));
    kit.text(line, Align2::CENTER_CENTER, message, regular(16.0), theme::TEXT);
    if !turn.config.look.reduce_motion {
        let spinner = Rect::from_center_size(stage.center() - vec2(0.0, 20.0), vec2(40.0, 40.0));
        kit.ui.put(spinner, Spinner::new().size(40.0).color(theme::ACCENT));
    }
}
