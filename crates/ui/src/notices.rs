//! Avisos com as três medidas e a troca com perspectiva do notifier GeForce.

use std::collections::VecDeque;

use egui::{
    Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, ViewportId, WidgetInfo, accesskit::Role, pos2, text::LayoutJob, vec2,
};
use rewindeck_core::{
    contract::{Look, Notice, RestartReason, SECOND},
    text::Language,
};

use crate::{
    icons,
    text::{self, pick},
    theme::{self, regular},
};

pub const NOTICE: Vec2 = Vec2::new(300.0, 90.0);
const PERSPECTIVE: f32 = 800.0;
const FLIP: f64 = 1.0;
const FLIP_DELAY: f64 = 0.05;
const SWAP_AFTER: f64 = 0.25;
// A projeção cresce além do retângulo plano. A margem fica transparente e não recebe cliques.
const MARGIN: Vec2 = Vec2::new(24.0, 8.0);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoticeLayout {
    #[default]
    Small,
    Large,
    Tall,
}

impl NoticeLayout {
    pub const fn size(self) -> Vec2 {
        match self {
            Self::Small => NOTICE,
            Self::Large => Vec2::new(330.0, 124.0),
            Self::Tall => Vec2::new(330.0, 150.0),
        }
    }

    pub const fn top(self) -> f32 {
        match self {
            Self::Small => 105.0,
            _ => 90.0,
        }
    }

    pub const fn window_size(self) -> Vec2 {
        // Reserva o maior cartão desde o início: resize assíncrono durante o flip cortaria
        // a primeira imagem do aviso maior. O excedente é transparente e passa cliques.
        let size = Self::Tall.size();
        Vec2::new(size.x + MARGIN.x, size.y + MARGIN.y * 2.0)
    }

    /// Janela nativa com folga transparente para o giro; o cartão continua encostado à direita.
    pub fn viewport(self, screen: Rect) -> Rect {
        self.viewport_at(pos2(screen.right(), screen.top() + self.top()))
    }

    pub fn viewport_at(self, body_top_right: Pos2) -> Rect {
        let inset = self.top() - Self::Tall.top();
        Rect::from_min_size(body_top_right - vec2(self.window_size().x, MARGIN.y + inset), self.window_size())
    }

    pub fn body(self, viewport: Rect) -> Rect {
        let inset = self.top() - Self::Tall.top();
        Rect::from_min_size(pos2(viewport.right() - self.size().x, viewport.top() + MARGIN.y + inset), self.size())
    }

    fn for_width(width: f32) -> Self {
        if width > 525.0 {
            Self::Tall
        } else if width > 320.0 {
            Self::Large
        } else {
            Self::Small
        }
    }
}
/// Fim da entrada: faixa em 0,25 s, fundo até 0,5 s, texto até 1 s.
const ENTERED: f64 = 1.0;
const SHOWN: f64 = 5.0;
/// Quanto "Salvando" fica, no mínimo, antes de dar lugar a "Replay salvo".
const SAVING: f64 = 1.5;
const EXIT: f64 = 0.5;
const STRIP: f32 = 5.0;

#[derive(Debug, Default)]
pub struct Notices {
    waiting: VecDeque<Queued>,
    current: Option<(Notice, f64)>,
    flip: Option<Flip>,
    exiting: bool,
    layout: NoticeLayout,
}

#[derive(Debug)]
struct Queued {
    notice: Notice,
    flip: bool,
}

#[derive(Debug)]
struct Flip {
    incoming: Option<Notice>,
    since: f64,
}

impl Notices {
    pub fn push(&mut self, notice: Notice) {
        self.waiting.push_back(Queued { notice, flip: false });
    }

    /// Se houver um aviso aberto, a troca é um giro em vez de saída e nova entrada.
    ///
    /// "Salvando" passa na frente: é a resposta à tecla que a pessoa acabou de apertar.
    pub fn push_flip(&mut self, notice: Notice) {
        let now = notice == Notice::ReplaySaving;
        let queued = Queued { notice, flip: true };
        if now { self.waiting.push_front(queued) } else { self.waiting.push_back(queued) }
    }

    /// Quanto o aviso da vez fica. O arquivo pronto não espera os cinco segundos do pedido.
    fn shown(&self) -> f64 {
        if self.waiting.front().is_some_and(|queued| queued.notice == Notice::ReplaySaving) {
            return 0.0;
        }
        let saving = self.current.as_ref().is_some_and(|(notice, _)| *notice == Notice::ReplaySaving);
        let saved = self.waiting.front().is_some_and(|queued| matches!(queued.notice, Notice::ReplaySaved { .. }));
        if saving && saved { SAVING } else { SHOWN }
    }

    pub fn layout(&self) -> NoticeLayout {
        self.layout
    }

    /// Atualiza a fila e mede o conteúdo sem abrir nem manipular janelas.
    pub fn prepare(&mut self, ui: &Ui, look: &Look) {
        let now = ui.input(|input| input.time);
        if let Some(flip) = &mut self.flip {
            if (look.reduce_motion || now - flip.since >= SWAP_AFTER)
                && let Some(notice) = flip.incoming.take()
            {
                self.current = Some((notice, flip.since));
            }
            if look.reduce_motion || now - flip.since >= FLIP_DELAY + FLIP {
                self.flip = None;
            }
        }
        if self.flip.is_none() && !self.exiting && self.current.as_ref().is_some_and(|(_, since)| now - since >= self.shown()) {
            if self.waiting.front().is_some_and(|queued| queued.flip) {
                if let Some(queued) = self.waiting.pop_front() {
                    if look.reduce_motion {
                        self.current = Some((queued.notice, now));
                    } else {
                        self.flip = Some(Flip { incoming: Some(queued.notice), since: now });
                    }
                }
            } else {
                self.exiting = true;
            }
        }
        let lifetime = SHOWN + if look.reduce_motion { 0.0 } else { EXIT };
        if self.flip.is_none() && self.current.as_ref().is_some_and(|(_, since)| now - since >= lifetime) {
            self.current = None;
        }
        if self.current.is_none() {
            self.current = self.waiting.pop_front().map(|queued| (queued.notice, now));
            self.exiting = false;
        }
        let measure = |notice: &Notice| {
            let (_, message) = describe(look.language, notice);
            let width = ui.painter().layout_no_wrap(message, regular(16.0), theme::TEXT).size().x;
            NoticeLayout::for_width(width)
        };
        let mut layout = self.current.as_ref().map_or(NoticeLayout::Small, |(notice, _)| measure(notice));
        if let Some(flip) = &self.flip {
            // Mantém o envelope maior durante o giro, inclusive depois da troca de texto.
            layout = layout.max(self.layout);
            if let Some(notice) = &flip.incoming {
                layout = layout.max(measure(notice));
            }
        }
        if self.layout != layout {
            self.layout = layout;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    }

    /// `viewport` inclui a margem transparente de `NoticeLayout::window_size`.
    /// Falso: a fila terminou e a janela pode sumir.
    pub fn draw(&mut self, ui: &mut Ui, viewport: Rect, look: &Look) -> bool {
        self.prepare(ui, look);
        let now = ui.input(|input| input.time);
        let Some((notice, since)) = &self.current else { return false };
        let age = if look.reduce_motion || self.flip.is_some() { ENTERED } else { now - since };
        let angle = self.flip.as_ref().map_or(0.0, |flip| flip_angle(now - flip.since));
        draw(ui, viewport, self.layout.body(viewport), look, notice, age as f32, angle);
        if !look.reduce_motion && (self.flip.is_some() || age < ENTERED || age >= SHOWN) {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after_secs((self.shown() - (now - since)).max(0.0) as f32);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_at(ctx: &egui::Context, notices: &mut Notices, now: f64, reduced: bool) -> bool {
        let look = Look { reduce_motion: reduced, ..Look::default() };
        let mut active = false;
        let input = egui::RawInput {
            time: Some(now),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            notices.prepare(ui, &look);
            active = notices.draw(ui, notices.layout().viewport(ui.max_rect()), &look);
        });
        output.textures_delta.clear();
        active
    }

    #[test]
    fn reference_sizes_thresholds_and_position_are_preserved() {
        assert_eq!(NoticeLayout::for_width(320.0), NoticeLayout::Small);
        assert_eq!(NoticeLayout::for_width(320.1), NoticeLayout::Large);
        assert_eq!(NoticeLayout::for_width(525.0), NoticeLayout::Large);
        assert_eq!(NoticeLayout::for_width(525.1), NoticeLayout::Tall);
        let screen = Rect::from_min_size(pos2(40.0, 30.0), vec2(1920.0, 1080.0));
        for (layout, size, top) in [
            (NoticeLayout::Small, NOTICE, 105.0),
            (NoticeLayout::Large, vec2(330.0, 124.0), 90.0),
            (NoticeLayout::Tall, vec2(330.0, 150.0), 90.0),
        ] {
            let viewport = layout.viewport(screen);
            assert_eq!(viewport, NoticeLayout::Tall.viewport(screen), "o canvas não deve redimensionar no meio da troca");
            let body = layout.body(viewport);
            assert_eq!(body.size(), size);
            assert_eq!(body.right(), screen.right());
            assert_eq!(body.top(), screen.top() + top);
            // A perspectiva pode passar da direita da tela, mas não da margem interna da janela.
            for step in 0..=180 {
                let angle = (step as f32).to_radians();
                for point in [body.left_top(), body.right_top(), body.right_bottom(), body.left_bottom()] {
                    let projected = project(point, body.center(), angle);
                    assert!(projected.x >= viewport.left());
                    assert!(projected.y >= viewport.top() && projected.y <= viewport.bottom());
                }
            }
        }
    }

    #[test]
    fn rotation_has_perspective_and_reference_delay() {
        let body = Rect::from_min_size(Pos2::ZERO, vec2(330.0, 150.0));
        let angle = std::f32::consts::FRAC_PI_4;
        let top = project(body.right_top(), body.center(), angle).x - project(body.left_top(), body.center(), angle).x;
        let bottom = project(body.right_bottom(), body.center(), angle).x - project(body.left_bottom(), body.center(), angle).x;
        assert!(top < body.width() && bottom > body.width(), "as bordas têm profundidades diferentes");
        assert_eq!(flip_angle(FLIP_DELAY), 0.0);
        assert_eq!(flip_angle(FLIP_DELAY + FLIP), std::f32::consts::PI);
        let edge = project(body.left_top(), body.center(), std::f32::consts::FRAC_PI_2);
        assert!((edge.y - body.center().y).abs() < 0.001);
    }

    #[test]
    fn flip_swaps_at_250ms_and_keeps_fifo_without_hiding() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut notices = Notices::default();
        notices.push(Notice::ReplayOn);
        assert!(draw_at(&ctx, &mut notices, 0.0, false));
        notices.push_flip(Notice::ReplayOff);
        notices.push_flip(Notice::RecordingStarted);
        for now in [4.99, 5.0, 5.249, 5.25, 6.051, 10.0, 10.25, 11.051] {
            assert!(draw_at(&ctx, &mut notices, now, false));
            let expected = if now < 5.25 {
                Notice::ReplayOn
            } else if now < 10.25 {
                Notice::ReplayOff
            } else {
                Notice::RecordingStarted
            };
            assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&expected));
            if now == 5.0 || now == 10.0 {
                assert!(notices.flip.is_some());
            }
            if now == 6.051 || now == 11.051 {
                assert!(notices.flip.is_none());
            }
        }
        assert!(!draw_at(&ctx, &mut notices, 15.5, false));
    }

    #[test]
    fn saving_shows_at_once_and_gives_way_to_saved() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut notices = Notices::default();
        let saved = || Notice::ReplaySaved { path: "a.mp4".into(), length: SECOND };
        notices.push_flip(Notice::ReplaySaving);
        draw_at(&ctx, &mut notices, 0.0, false);
        assert_eq!(notices.current, Some((Notice::ReplaySaving, 0.0)));
        notices.push_flip(saved());
        draw_at(&ctx, &mut notices, 1.4, false);
        assert!(notices.flip.is_none(), "dá tempo de ler");
        draw_at(&ctx, &mut notices, 1.5, false);
        draw_at(&ctx, &mut notices, 1.8, false);
        assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&saved()));
        assert!(draw_at(&ctx, &mut notices, 6.0, false), "o salvo fica os cinco segundos dele");
    }

    #[test]
    fn saving_does_not_wait_for_the_notices_before_it() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut notices = Notices::default();
        notices.push(Notice::ReplayOn);
        notices.push_flip(Notice::RecordingStarted);
        draw_at(&ctx, &mut notices, 0.0, false);
        notices.push_flip(Notice::ReplaySaving);
        draw_at(&ctx, &mut notices, 0.1, false);
        draw_at(&ctx, &mut notices, 0.4, false);
        assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&Notice::ReplaySaving));
        assert_eq!(notices.waiting.len(), 1, "o outro ainda aparece depois");
    }

    #[test]
    fn large_envelope_survives_flip_and_reduced_motion_snaps_to_incoming() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut notices = Notices::default();
        notices.push(Notice::Failed {
            reason: "A gravação encontrou uma falha no dispositivo durante o processamento dos quadros e precisa reiniciar o codificador"
                .into(),
        });
        draw_at(&ctx, &mut notices, 0.0, false);
        assert_eq!(notices.layout(), NoticeLayout::Tall);
        notices.push_flip(Notice::ReplayOn);
        draw_at(&ctx, &mut notices, 5.0, false);
        draw_at(&ctx, &mut notices, 5.25, false);
        assert_eq!(notices.layout(), NoticeLayout::Tall);
        draw_at(&ctx, &mut notices, 6.051, false);
        assert_eq!(notices.layout(), NoticeLayout::Small);
        notices.push_flip(Notice::ReplayOff);
        draw_at(&ctx, &mut notices, 10.0, false);
        draw_at(&ctx, &mut notices, 10.1, true);
        assert!(notices.flip.is_none());
        assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&Notice::ReplayOff));
        notices.push_flip(Notice::RecordingStarted);
        draw_at(&ctx, &mut notices, 15.0, true);
        assert!(notices.flip.is_none());
        assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&Notice::RecordingStarted));
    }

    #[test]
    fn flip_arriving_after_exit_started_waits_for_the_next_entry() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut notices = Notices::default();
        notices.push(Notice::ReplayOn);
        draw_at(&ctx, &mut notices, 0.0, false);
        draw_at(&ctx, &mut notices, 5.0, false);
        notices.push_flip(Notice::ReplayOff);
        draw_at(&ctx, &mut notices, 5.1, false);
        assert!(notices.flip.is_none());
        assert_eq!(notices.current.as_ref().map(|(notice, _)| notice), Some(&Notice::ReplayOn));
        draw_at(&ctx, &mut notices, 5.5, false);
        assert_eq!(notices.current, Some((Notice::ReplayOff, 5.5)));
    }

    #[test]
    fn queued_notice_waits_for_exit_and_reduced_motion_skips_it() {
        for reduced in [false, true] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut notices = Notices::default();
            notices.push(Notice::ReplayOn);
            notices.push(Notice::ReplayOff);
            let look = Look { reduce_motion: reduced, ..Look::default() };
            for now in [0.0, 5.0, 5.25, 5.5, 11.0] {
                let mut active = false;
                let input = egui::RawInput { time: Some(now), ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    active = notices.draw(ui, Rect::from_min_size(pos2(0.0, 0.0), NOTICE), &look);
                });
                output.textures_delta.clear();
                if now == 11.0 {
                    assert!(!active);
                } else {
                    assert!(active);
                    let off = reduced && now >= SHOWN || now >= SHOWN + EXIT;
                    assert_eq!(
                        notices.current.as_ref().map(|(notice, _)| notice),
                        Some(if off { &Notice::ReplayOff } else { &Notice::ReplayOn })
                    );
                }
            }
        }
    }
}

fn flip_angle(elapsed: f64) -> f32 {
    std::f32::consts::PI * crate::motion::ease(((elapsed - FLIP_DELAY) / FLIP) as f32)
}

fn project(point: Pos2, center: Pos2, angle: f32) -> Pos2 {
    let local = point - center;
    let depth = local.y * angle.sin();
    let scale = PERSPECTIVE / (PERSPECTIVE - depth);
    center + vec2(local.x, local.y * angle.cos()) * scale
}

fn plate(painter: &Painter, rect: Rect, center: Pos2, angle: f32, color: Color32) {
    if angle == 0.0 {
        painter.rect_filled(rect, 0.0, color);
    } else {
        let mut points = vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        points.iter_mut().for_each(|point| *point = project(*point, center, angle));
        if angle.cos() < 0.0 {
            points.reverse();
        }
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

fn draw(ui: &mut Ui, viewport: Rect, rect: Rect, look: &Look, notice: &Notice, age: f32, angle: f32) {
    let (icon, message) = describe(look.language, notice);
    let accent = theme::ACCENT;
    let warning = icon == icons::WARNING;
    // `right:-330px` na referência: na saída o fundo vai antes da faixa.
    let leaving = age >= SHOWN as f32;
    let slide = |enter: f32, exit: f32| {
        let progress =
            if leaving { crate::motion::ease((age - SHOWN as f32 - exit) / 0.25) } else { 1.0 - crate::motion::ease((age - enter) / 0.25) };
        // O offset CSS é 330 px para os três tamanhos.
        progress * 330.0
    };
    let painter = ui.painter_at(viewport);
    plate(&painter, rect.translate(vec2(slide(0.0, 0.25), 0.0)), rect.center(), angle, if warning { theme::WARN } else { accent });
    let mut body = rect;
    body.min.x += STRIP;
    plate(&painter, body.translate(vec2(slide(0.25, 0.0), 0.0)), rect.center(), angle, theme::SELECTED);

    // O filho recebe rotateX(-180deg): a rotação inversa cancela a da placa.
    // Ícone e texto permanecem legíveis no plano frontal durante todo o giro.
    let mut painter = painter.with_clip_rect(rect.intersect(viewport));
    painter.set_opacity(if leaving { 0.0 } else { crate::motion::ease((age - 0.5) / 0.5) });
    let place = Rect::from_center_size(pos2(rect.left() + STRIP + 44.0, rect.center().y), Vec2::splat(48.0));
    match notice {
        Notice::ReplayOn | Notice::ReplaySaving | Notice::ReplaySaved { .. } => icons::replay(&painter, place.expand(5.0), accent, false),
        Notice::ReplayOff => icons::replay(&painter, place.expand(5.0), theme::MUTED, false),
        Notice::RecordingStarted => icons::record(&painter, place.expand(5.0), accent, true),
        _ => {
            let color = if warning { theme::WARN } else { accent };
            icons::paint(&painter, place.center(), icon, 48.0, color);
        }
    }
    let area = Rect::from_min_max(pos2(rect.left() + STRIP + 88.0, rect.top() + 4.0), rect.max - vec2(15.0, 4.0));
    let mut job = LayoutJob::simple(message.clone(), regular(16.0), theme::TEXT, area.width());
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&regular(16.0)));
    job.wrap.max_rows = (area.height() / row_height).floor().max(1.0) as usize;
    let galley = ui.painter().layout_job(job);
    painter.galley(pos2(area.left(), area.center().y - galley.size().y / 2.0), galley, theme::TEXT);

    let response = ui.allocate_rect(rect, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Alert, true, &message));
}

/// A frase do aviso, para quem não a desenha.
pub fn notice_text(language: Language, notice: &Notice) -> String {
    describe(language, notice).1
}

fn describe(language: Language, notice: &Notice) -> (&'static str, String) {
    let t = |portuguese, english| pick(language, portuguese, english);
    let plain = |icon, portuguese, english| (icon, pick(language, portuguese, english).to_owned());
    match notice {
        Notice::Started { combo } => {
            let combo = text::combo(combo);
            (icons::KEYBOARD, format!("{} {combo} {}", t("Aperte", "Press"), t("para abrir o Rewindeck", "to open Rewindeck")))
        }
        Notice::ReplayOn => plain(icons::CHECK, "Replay ligado", "Replay on"),
        Notice::ReplayOff => plain(icons::CHECK, "Replay desligado", "Replay off"),
        Notice::ReplaySaving => plain(icons::SAVE, "Salvando o Replay", "Saving Replay"),
        Notice::ReplaySaved { length, .. } => {
            // O corte cai num quadro-chave e passa um pouco do pedido.
            let length = text::duration(language, (length / SECOND) as u32);
            (icons::SAVE, format!("{} {length}", t("Replay salvo:", "Replay saved:")))
        }
        Notice::RecordingStarted => plain(icons::VIDEO, "Gravação iniciada", "Recording started"),
        Notice::RecordingSaved { .. } => plain(icons::SAVE, "Gravação salva", "Recording saved"),
        Notice::NoSpace { needed, free } => {
            let (needed, free) = (text::bytes(language, *needed), text::bytes(language, *free));
            let message = match language {
                Language::Portuguese => format!("Falta espaço: precisa de {needed} e há {free} livres"),
                Language::English => format!("Not enough space: needs {needed}, {free} free"),
            };
            (icons::WARNING, message)
        }
        Notice::HotkeyTaken { combo } => {
            let combo = text::combo(combo);
            (icons::WARNING, format!("{combo} {}", t("já está em uso por outro programa", "is already used by another program")))
        }
        Notice::CaptureFailed { .. } => plain(
            icons::WARNING,
            "A captura falhou. A gravação segue com a última imagem",
            "Capture failed. Recording goes on with the last image",
        ),
        Notice::CaptureRecovered => plain(icons::CHECK, "A captura voltou", "Capture is back"),
        Notice::NvFbcOff => plain(
            icons::WARNING,
            "O NvFBC está desligado no driver. Ligue em Diagnóstico",
            "NvFBC is off in the driver. Turn it on in Diagnostics",
        ),
        Notice::ProtectedContent { window } => {
            // Título de janela não tem limite, e o motivo precisa caber.
            let short: String = window.chars().take(28).collect();
            let window = if short.len() < window.len() { format!("{}…", short.trim_end()) } else { short };
            (icons::WARNING, format!("{} {window}", t("Protegido, sai preto no vídeo:", "Protected, records as black:")))
        }
        Notice::MethodSwitched { to, .. } => {
            (icons::SWAP, format!("{} {}", t("Captura trocada para", "Capture switched to"), text::method(*to)))
        }
        Notice::Restarted { reason } => {
            let reason = match reason {
                RestartReason::SizeChanged => t("a resolução mudou", "the resolution changed"),
                RestartReason::ClockJumped => t("o computador voltou da suspensão", "the computer woke up"),
                RestartReason::EncoderStalled => t("o codificador parou", "the encoder stalled"),
                RestartReason::DeviceLost => t("a placa de vídeo reiniciou", "the graphics card restarted"),
            };
            (icons::WARNING, format!("{} {reason}", t("Replay reiniciado:", "Replay restarted:")))
        }
        Notice::EncoderFallback { wanted, used } => {
            (icons::WARNING, format!("{wanted} {} {used}", t("não abriu. Gravando com", "did not start. Recording with")))
        }
        Notice::FramesDropped { count } => {
            (icons::WARNING, format!("{} {count}", t("O disco não acompanhou. Quadros pulados:", "The disk fell behind. Skipped frames:")))
        }
        Notice::Microphone { on: true } => plain(icons::MIC, "Microfone ligado", "Microphone on"),
        Notice::Microphone { on: false } => plain(icons::MIC_OFF, "Microfone desligado", "Microphone off"),
        Notice::Failed { reason } => (icons::WARNING, format!("{} {reason}", t("Não deu certo:", "It did not work:"))),
        Notice::SettingsReset => plain(
            icons::WARNING,
            "Os ajustes não abriram e voltaram ao padrão. O arquivo antigo foi guardado",
            "Settings could not be read and went back to default. The old file was kept",
        ),
        Notice::VideosFolderUnavailable => plain(
            icons::WARNING,
            "A pasta escolhida não está disponível. Os vídeos vão para a pasta Vídeos",
            "The chosen folder is not available. Videos go to the Videos folder",
        ),
        Notice::NvidiaAppOpen => {
            plain(icons::WARNING, "O NVIDIA App está aberto e usa os mesmos atalhos", "NVIDIA App is open and uses the same shortcuts")
        }
    }
}
