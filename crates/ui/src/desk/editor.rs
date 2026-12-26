//! O editor: assistir, marcar o trecho, tirar o som, escolher o formato e salvar um arquivo novo.

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, TextureId, Vec2, pos2, vec2};
use rewindeck_core::contract::{SECOND, Tick};

use super::pieces::{self, line};
use crate::{
    icons,
    kit::{Kit, Range, Weight},
    screen::{Textures, explain},
    shell::{Clip, DeskShell, Export, Library, Playback, Player, Shape, VideoState},
    text,
    theme::{self, bold, regular},
};

/// As alças andam em milésimos; a seta, num quadro de 60 por segundo.
const MILLISECOND: Tick = SECOND / 1000;
const FRAME: u32 = 17;
/// Trecho mais curto que dá para salvar.
const SHORTEST: u32 = 200;
const OPTIONS: f32 = 280.0;
const CONTROLS: f32 = 56.0;
const STRIP: f32 = 56.0;
const HANDLE: f32 = 14.0;
/// 9:16.
const TALL: f32 = 9.0 / 16.0;

#[derive(Debug)]
pub(super) struct Editor {
    path: PathBuf,
    /// Estado do vídeo na última ida ao tocador. Mudou, precisa ir de novo.
    state: Option<VideoState>,
    refusal: Option<String>,
    /// Começo e fim, em milésimos. `None`: o vídeo inteiro.
    range: Option<(u32, u32)>,
    sound: bool,
    shape: Shape,
    /// Enquadramento do vertical, de 0 a 100.
    focus: u32,
}

impl Editor {
    pub fn new(path: PathBuf) -> Self {
        Self { path, state: None, refusal: None, range: None, sound: true, shape: Shape::Original, focus: 50 }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_recording(&self) -> bool {
        self.state == Some(VideoState::Recording)
    }

    /// Põe o vídeo no tocador assim que ele puder ser aberto.
    pub fn follow(&mut self, state: VideoState, player: &mut dyn Player) {
        if self.state == Some(state) {
            return;
        }
        self.state = Some(state);
        self.refusal = if state == VideoState::Ready { player.open(&self.path).err() } else { None };
    }

    /// O tocador foi fechado por fora, e o vídeo continua no lugar.
    pub fn reopen(&mut self) {
        self.state = None;
    }

    /// Devolve o clipe pronto que a pessoa pediu para abrir.
    pub fn draw(&mut self, kit: &mut Kit, area: Rect, shell: &mut dyn DeskShell, textures: &mut Textures) -> Option<PathBuf> {
        let options = Rect::from_min_max(pos2(area.right() - OPTIONS, area.top()), area.max);
        let width = area.width() - OPTIONS - 24.0;
        let height = (width * TALL).min(area.height() - CONTROLS - STRIP - 24.0);
        let stage = Rect::from_min_size(area.min, vec2(width, height.floor()));
        kit.fill(stage, theme::SELECTED);
        match self.state {
            Some(VideoState::Recording) => {
                let help = kit.t("Dá para abrir quando a gravação terminar.", "You can open it when the recording ends.");
                explain(kit, stage, icons::VIDEO, kit.t("Este vídeo ainda está sendo gravado", "This video is still being recorded"), help);
                return None;
            }
            Some(VideoState::Broken) => {
                let help = kit.t(
                    "O arquivo está incompleto ou não é um vídeo que o Rewindeck entende.",
                    "The file is incomplete or isn't a video Rewindeck understands.",
                );
                explain(kit, stage, icons::WARNING, kit.t("Este vídeo não abre", "This video can't be opened"), help);
                return None;
            }
            // No quadro seguinte o tocador já o tem.
            None => {
                kit.ui.ctx().request_repaint();
                return None;
            }
            Some(VideoState::Ready) => {}
        }
        let Some(playback) = shell.player().playback() else {
            let title = kit.t("O tocador não abriu este vídeo", "The player couldn't open this video");
            explain(kit, stage, icons::WARNING, title, self.refusal.as_deref().unwrap_or_default());
            return None;
        };
        let length = milliseconds(playback.length);
        let range = self.range.map_or((0, length), |(from, to)| (from.min(length), to.min(length)));
        self.stay_inside(shell.player(), playback, range, length);

        let wide = self.picture(kit, stage, shell.player(), playback, range, textures);
        let controls = Rect::from_min_size(stage.left_bottom(), vec2(width, CONTROLS));
        self.controls(kit, controls, shell.player(), playback, range, length);
        let strip = Rect::from_min_size(controls.left_bottom() + vec2(HANDLE, 12.0), vec2(width - 2.0 * HANDLE, STRIP));
        self.timeline(kit, strip, shell.player(), playback, range, length, textures);
        self.options(kit, options, shell, playback, length, wide)
    }

    /// A prévia para no fim do trecho.
    fn stay_inside(&self, player: &mut dyn Player, playback: Playback, (_, to): (u32, u32), length: u32) {
        if playback.playing && to < length && milliseconds(playback.position) >= to {
            player.play(false);
        }
    }

    fn toggle(&self, player: &mut dyn Player, playback: Playback, (from, to): (u32, u32)) {
        let position = milliseconds(playback.position);
        if !playback.playing && (position < from || position + FRAME >= to) {
            player.seek(ticks(from));
        }
        player.play(!playback.playing);
    }

    /// O quadro, com o que o vertical deixa de fora escurecido. Verdadeiro se a imagem é larga o bastante para virar vertical.
    fn picture(
        &self,
        kit: &mut Kit,
        stage: Rect,
        player: &mut dyn Player,
        playback: Playback,
        range: (u32, u32),
        textures: &mut Textures,
    ) -> bool {
        let frame = player.frame();
        let shape = frame.as_ref().map_or(vec2(16.0, 9.0), |frame| vec2(frame.width() as f32, frame.height() as f32));
        let wide = shape.x / shape.y > TALL + 0.01;
        let place = Rect::from_center_size(stage.center(), shape * (stage.width() / shape.x).min(stage.height() / shape.y));
        if let Some(texture) = textures.video(kit.ui.ctx(), frame) {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            kit.ui.painter().image(texture, place, whole, Color32::WHITE);
        }
        if wide && self.shape == Shape::Vertical {
            let width = place.height() * TALL;
            let left = place.left() + (place.width() - width) * self.focus as f32 / 100.0;
            let kept = Rect::from_min_size(pos2(left, place.top()), vec2(width, place.height()));
            kit.fill(Rect::from_min_max(place.min, kept.left_bottom()), Color32::from_black_alpha(170));
            kit.fill(Rect::from_min_max(kept.right_top(), place.max), Color32::from_black_alpha(170));
            kit.ui.painter().rect_stroke(kept, 0.0, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
        }
        let click = kit.ui.interact(stage, kit.ui.scope_id().with("desk stage"), Sense::CLICK - Sense::FOCUSABLE);
        if click.clicked() {
            self.toggle(player, playback, range);
        }
        if playback.playing {
            kit.ui.ctx().request_repaint();
        }
        wide
    }

    fn controls(&self, kit: &mut Kit, bar: Rect, player: &mut dyn Player, playback: Playback, range: (u32, u32), length: u32) {
        kit.fill(bar, theme::SELECTED);
        let button = |x: f32| Rect::from_min_size(bar.min + vec2(x, 8.0), vec2(40.0, 40.0));
        let (icon, name) = if playback.playing { (icons::PAUSE, kit.t("Pausar", "Pause")) } else { (icons::PLAY, kit.t("Tocar", "Play")) };
        if kit.icon_button(button(52.0), "play", name, icon).clicked() {
            self.toggle(player, playback, range);
        }
        let position = milliseconds(playback.position);
        let steps = [
            (8.0, "previous", kit.t("Um quadro antes", "One frame back"), icons::BACK, position.saturating_sub(FRAME)),
            (96.0, "next", kit.t("Um quadro depois", "One frame ahead"), icons::NEXT, (position + FRAME).min(length)),
        ];
        for (x, key, name, icon, target) in steps {
            kit.locked(target == position, |kit| {
                if kit.icon_button(button(x), key, name, icon).clicked() {
                    player.play(false);
                    player.seek(ticks(target));
                }
            });
        }
        let time = format!("{} / {}", text::precise(kit.language, playback.position), text::clock(playback.length));
        let label = Rect::from_min_size(bar.min + vec2(152.0, 0.0), vec2(220.0, bar.height()));
        kit.text(label, Align2::LEFT_CENTER, &time, regular(16.0), theme::TEXT);

        let rail = Rect::from_min_size(pos2(bar.right() - 146.0, bar.center().y - 1.0), vec2(126.0, 2.0));
        kit.icon(pos2(rail.left() - 24.0, bar.center().y), icons::SPEAKER, 22.0, theme::TEXT);
        let mut percent = (playback.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        let before = percent;
        let caption = format!("{percent}%");
        let name = kit.t("Volume da prévia", "Preview volume");
        let slider = Range { key: "volume", name, min: 0, max: 100, step: 1, stride: 5, caption: &caption };
        let response = kit.range(rail.expand2(vec2(6.0, 14.0)), rail, &slider, &mut percent);
        kit.fill(rail, theme::RAIL);
        kit.knob(pos2(slider.place(rail, percent), rail.center().y), &response);
        if percent != before {
            player.set_volume(percent as f32 / 100.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn timeline(
        &mut self,
        kit: &mut Kit,
        strip: Rect,
        player: &mut dyn Player,
        playback: Playback,
        (from, to): (u32, u32),
        length: u32,
        textures: &mut Textures,
    ) {
        let max = length.max(1);
        kit.fill(strip, theme::FIELD);
        let filmed = film(kit, strip, &textures.strip(kit.ui.ctx(), player.strip()));
        let mut position = milliseconds(playback.position).min(max);
        let before = position;
        let caption = text::precise(kit.language, playback.position);
        let name = kit.t("Posição no vídeo", "Position in the video");
        let slider = Range { key: "position", name, min: 0, max, step: 1, stride: FRAME, caption: &caption };
        let needle = kit.range(strip, strip, &slider, &mut position);
        if position != before {
            player.seek(ticks(position));
        }
        let kept = Rect::from_min_max(pos2(slider.place(strip, from), strip.top()), pos2(slider.place(strip, to), strip.bottom()));
        if filmed {
            // O que fica de fora do clipe escurece.
            kit.fill(Rect::from_min_max(strip.min, kept.left_bottom()), Color32::from_black_alpha(180));
            kit.fill(Rect::from_min_max(kept.right_top(), strip.max), Color32::from_black_alpha(180));
        } else {
            kit.fill(kept, theme::ACCENT.gamma_multiply(0.35));
        }
        kit.ui.painter().rect_stroke(kept, 0.0, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);

        let mut range = (from, to);
        let caption = text::precise(kit.language, ticks(from));
        let start = Range { key: "from", name: kit.t("Começo do clipe", "Clip start"), caption: &caption, ..slider };
        let area = Rect::from_min_max(kept.left_top() - vec2(HANDLE, 0.0), kept.left_bottom());
        if handle(kit, area, strip, &start, &mut range.0) {
            range.0 = range.0.min(to.saturating_sub(SHORTEST));
            player.seek(ticks(range.0));
        }
        let caption = text::precise(kit.language, ticks(to));
        let end = Range { key: "to", name: kit.t("Fim do clipe", "Clip end"), caption: &caption, ..slider };
        let area = Rect::from_min_max(kept.right_top(), kept.right_bottom() + vec2(HANDLE, 0.0));
        if handle(kit, area, strip, &end, &mut range.1) {
            range.1 = range.1.max(from.saturating_add(SHORTEST)).min(length);
            player.seek(ticks(range.1));
        }
        if range != (from, to) {
            self.range = Some(range);
        }

        let x = slider.place(strip, position);
        kit.fill(Rect::from_center_size(pos2(x, strip.center().y), vec2(2.0, strip.height() + 8.0)), theme::TEXT);
        kit.knob(pos2(x, strip.top() - 2.0), &needle);
    }

    fn options(
        &mut self,
        kit: &mut Kit,
        area: Rect,
        shell: &mut dyn DeskShell,
        playback: Playback,
        length: u32,
        wide: bool,
    ) -> Option<PathBuf> {
        let at = |x: f32, y: f32, width: f32, height: f32| Rect::from_min_size(area.min + vec2(x, y), vec2(width, height));
        line(kit, area.min, OPTIONS, kit.t("Clipe", "Clip"), bold(18.0), theme::TEXT);
        let (from, to) = self.range.unwrap_or((0, length));
        let position = milliseconds(playback.position);
        let short = kit.t("Perto demais da outra ponta", "Too close to the other end");
        let marks = [
            (36.0, "mark from", kit.t("Começo", "Start"), kit.t("Começar aqui", "Start here"), from, (position, to)),
            (80.0, "mark to", kit.t("Fim", "End"), kit.t("Terminar aqui", "End here"), to, (from, position)),
        ];
        for (y, key, label, action, value, wanted) in marks {
            line(kit, area.min + vec2(0.0, y), 60.0, label, regular(12.0), theme::MUTED);
            line(kit, area.min + vec2(0.0, y + 15.0), 130.0, &text::precise(kit.language, ticks(value)), regular(16.0), theme::TEXT);
            kit.locked(wanted.0 + SHORTEST > wanted.1, |kit| {
                let response = kit.button(at(140.0, y, 140.0, 36.0), key, action, Weight::Common, 14.0);
                if response.clicked() {
                    self.range = Some(wanted);
                }
                response.on_disabled_hover_text(short);
            });
        }
        let total = format!("{} {}", kit.t("Duração:", "Length:"), text::precise(kit.language, ticks(to.saturating_sub(from))));
        line(kit, area.min + vec2(0.0, 126.0), OPTIONS, &total, regular(14.0), theme::MUTED);

        let name = kit.t("Com som", "With sound");
        kit.toggle(at(-10.0, 154.0, OPTIONS + 10.0, 44.0), "sound", name, &mut self.sound);

        line(kit, area.min + vec2(0.0, 206.0), OPTIONS, kit.t("Formato", "Format"), regular(14.0), theme::MUTED);
        if !wide {
            self.shape = Shape::Original;
        }
        let shapes = [(Shape::Original, "original", "Original"), (Shape::Vertical, "vertical", "Vertical 9:16")];
        for (slot, (shape, key, name)) in shapes.into_iter().enumerate() {
            kit.locked(!wide && shape == Shape::Vertical, |kit| {
                if kit.choice(at(144.0 * slot as f32, 230.0, 136.0, 42.0), key, name, None, self.shape == shape) {
                    self.shape = shape;
                }
            });
        }
        if self.shape == Shape::Vertical {
            let caption = kit.t("Que parte da imagem fica", "Which part of the image stays");
            let name = kit.t("Enquadramento", "Framing");
            let slider = Range { key: "framing", name, min: 0, max: 100, step: 1, stride: 5, caption };
            let marks = [(0, kit.t("Esquerda", "Left")), (50, kit.t("Meio", "Middle")), (100, kit.t("Direita", "Right"))];
            kit.slider(at(6.0, 292.0, OPTIONS - 12.0, 2.0), &slider, &marks, &mut self.focus);
        }

        let state = shell.exporter().state();
        let changed = (from, to) != (0, length) || !self.sound || self.shape != Shape::Original;
        let working = matches!(state, Export::Working(_));
        kit.locked(!changed || working, |kit| {
            let response = kit.button(at(0.0, 352.0, OPTIONS, 52.0), "save", kit.t("Salvar clipe", "Save clip"), Weight::Main, 18.0);
            if response.clicked() {
                let player = shell.player();
                player.play(false);
                let clip = Clip {
                    source: self.path.clone(),
                    from: ticks(from),
                    // O último milésimo do vídeo não é o fim dele.
                    to: if to == length { playback.length } else { ticks(to) },
                    sound: self.sound,
                    shape: self.shape,
                    focus: self.focus as f32 / 100.0,
                    cover: player.frame(),
                };
                shell.exporter().start(clip);
            }
            let reason = if working {
                kit.t("Espere o clipe de agora ficar pronto", "Wait for the current clip to finish")
            } else {
                kit.t("Mova uma ponta, tire o som ou mude o formato", "Move an end, remove the sound or change the format")
            };
            response.on_disabled_hover_text(reason);
        });
        self.progress(kit, area.min + vec2(0.0, 418.0), shell, state)
    }

    fn progress(&self, kit: &mut Kit, corner: egui::Pos2, shell: &mut dyn DeskShell, state: Export) -> Option<PathBuf> {
        let at = |y: f32, height: f32| Rect::from_min_size(corner + vec2(0.0, y), vec2(OPTIONS, height));
        match state {
            Export::Idle => {
                let note = kit.t("Vira um arquivo novo. O original fica como está.", "It becomes a new file. The original stays as it is.");
                kit.text(at(0.0, 40.0), Align2::LEFT_TOP, note, regular(12.0), theme::MUTED);
            }
            Export::Working(part) => {
                let caption = format!("{} {:.0}%", kit.t("Salvando:", "Saving:"), part * 100.0);
                line(kit, corner, OPTIONS, &caption, regular(14.0), theme::TEXT);
                pieces::progress(kit, at(26.0, 6.0), part);
                if kit.button(at(44.0, 38.0), "cancel", kit.t("Cancelar", "Cancel"), Weight::Common, 14.0).clicked() {
                    shell.exporter().cancel();
                }
            }
            Export::Failed(reason) => pieces::message(kit, at(0.0, 80.0), false, &reason),
            // Vendo o próprio clipe, não há o que dizer.
            Export::Done(path) if path == self.path => {}
            Export::Done(path) => {
                pieces::message(kit, at(0.0, 26.0), true, kit.t("Clipe salvo na galeria", "Clip saved to the gallery"));
                let listed = matches!(shell.library(), Library::Ready(videos) if videos.iter().any(|video| video.path == path));
                if listed {
                    let name = kit.t("Ver o clipe", "Watch the clip");
                    if kit.button(at(34.0, 38.0), "watch", name, Weight::Common, 14.0).clicked() {
                        return Some(path);
                    }
                }
            }
        }
        None
    }
}

/// Os quadros do vídeo lado a lado, cada um na hora dele. Falso enquanto não há nenhum.
fn film(kit: &Kit, strip: Rect, frames: &[Option<(TextureId, Vec2)>]) -> bool {
    let Some(size) = frames.iter().flatten().map(|(_, size)| *size).next() else { return false };
    // Tantos quantos couberem inteiros. O que sobra de cada um sai dos lados.
    let count = (strip.width() / (strip.height() * size.x / size.y)).ceil().clamp(1.0, frames.len() as f32) as usize;
    let width = strip.width() / count as f32;
    for slot in 0..count {
        let Some((texture, size)) = frames[(2 * slot + 1) * frames.len() / (2 * count)] else { continue };
        let place = Rect::from_min_size(strip.min + vec2(width * slot as f32, 0.0), vec2(width, strip.height()));
        let scale = (place.width() / size.x).max(place.height() / size.y);
        let part = place.size() / (size * scale);
        kit.ui.painter().image(texture, place, Rect::from_center_size(pos2(0.5, 0.5), part), Color32::WHITE);
    }
    true
}

fn milliseconds(tick: Tick) -> u32 {
    u32::try_from(tick / MILLISECOND).unwrap_or(0)
}

fn ticks(milliseconds: u32) -> Tick {
    Tick::from(milliseconds) * MILLISECOND
}

/// Ponta do trecho, do lado de fora dele. Verdadeiro se andou.
fn handle(kit: &mut Kit, area: Rect, strip: Rect, range: &Range, value: &mut u32) -> bool {
    let before = *value;
    let response = kit.range(area, strip, range, value);
    let touched = response.hovered() || response.dragged() || response.has_focus();
    kit.fill(area, if touched { theme::ACCENT.lerp_to_gamma(Color32::WHITE, 0.25) } else { theme::ACCENT });
    let grip = Rect::from_center_size(area.center(), vec2(2.0, 16.0));
    kit.fill(grip, theme::ON_ACCENT);
    kit.ring(&response);
    // Clicar na ponta sem arrastar não a tira do lugar.
    if response.clicked() {
        *value = before;
    }
    *value != before
}
