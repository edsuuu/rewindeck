//! A sessão roteirizada da demonstração: aperta as teclas, espera o que cada uma causa e guarda os quadros da janela.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::{ColorImage, Context, Event, Key, Modifiers, RawInput};
use rewindeck_core::contract::{Method, Notice, SECOND, Snapshot};
use rewindeck_ui::Page;

use crate::library::save_png;

/// Dez quadros por segundo.
const EVERY: Duration = Duration::from_millis(100);
/// Ritmo de quem conhece o caminho, para o vídeo dar tempo de ler.
const BETWEEN_KEYS: Duration = Duration::from_millis(350);
const LIMIT: Duration = Duration::from_secs(30);

/// O que está na tela: o motor, a página aberta e os avisos desde o começo.
type Seen<'a> = (&'a Snapshot, Option<Page>, &'a [Notice]);

struct Step {
    what: &'static str,
    keys: Vec<(Modifiers, Key)>,
    /// Liga ou desliga o buraco preto da captura simulada.
    hole: Option<bool>,
    done: fn(&Seen) -> bool,
    /// Tempo para olhar o resultado.
    rest: Duration,
}

pub struct Film {
    folder: PathBuf,
    hole: Arc<AtomicBool>,
    steps: std::vec::IntoIter<Step>,
    step: Option<Step>,
    typed: usize,
    since: Instant,
    typed_at: Instant,
    done_at: Option<Instant>,
    shot_at: Instant,
    shots: u32,
    /// `None` encerra: uma imagem pedida e não entregue ainda seguraria o canal aberto.
    frames: Sender<Option<(PathBuf, Arc<ColorImage>)>>,
    writer: Option<JoinHandle<Result<(), String>>>,
}

fn press(modifiers: Modifiers, key: Key, times: usize) -> Vec<(Modifiers, Key)> {
    vec![(modifiers, key); times]
}

fn script() -> Vec<Step> {
    let (none, alt, shift) = (Modifiers::NONE, Modifiers::ALT, Modifiers::SHIFT);
    let step = |what, keys: Vec<Vec<_>>, done: fn(&Seen) -> bool, seconds: f32| Step {
        what,
        keys: keys.concat(),
        hole: None,
        done,
        rest: Duration::from_secs_f32(seconds),
    };
    vec![
        step("abrir pelo atalho", vec![press(alt, Key::Z, 1)], |(_, page, _)| *page == Some(Page::Menu), 1.5),
        step(
            "ligar o Replay pelo menu",
            vec![press(none, Key::Enter, 2)],
            |(now, _, notices)| now.replay.is_some() && notices.contains(&Notice::ReplayOn),
            1.0,
        ),
        step("voltar ao jogo", vec![press(none, Key::Escape, 2)], |(now, page, _)| page.is_none() && now.replay >= Some(6 * SECOND), 0.5),
        step(
            "salvar o Replay pelo atalho",
            vec![press(alt, Key::F10, 1)],
            |(_, _, notices)| notices.iter().any(|notice| matches!(notice, Notice::ReplaySaved { .. })),
            2.0,
        ),
        step(
            "gravar pelo atalho",
            vec![press(alt, Key::F9, 1)],
            |(now, _, notices)| now.recording >= Some(5 * SECOND) && notices.contains(&Notice::RecordingStarted),
            0.0,
        ),
        step(
            "parar pelo atalho",
            vec![press(alt, Key::F9, 1)],
            |(now, _, notices)| now.recording.is_none() && recordings(notices) == 1,
            1.5,
        ),
        step("abrir a sobreposição", vec![press(alt, Key::Z, 1)], |(_, page, _)| *page == Some(Page::Menu), 0.8),
        step(
            "ir para a galeria",
            vec![press(none, Key::Tab, 2), press(none, Key::Enter, 1)],
            |(_, page, _)| *page == Some(Page::Gallery),
            1.5,
        ),
        step(
            "cortar o vídeo",
            vec![
                press(shift, Key::Tab, 3),
                press(none, Key::Enter, 1),
                press(none, Key::Tab, 3),
                press(none, Key::PageUp, 1),
                press(none, Key::Tab, 1),
                press(none, Key::PageDown, 1),
                press(none, Key::Tab, 1),
                press(none, Key::Enter, 1),
            ],
            |(_, _, notices)| recordings(notices) == 2,
            2.0,
        ),
        step("voltar ao menu", vec![press(none, Key::Escape, 1)], |(_, page, _)| *page == Some(Page::Menu), 0.5),
        step(
            "abrir o diagnóstico",
            vec![press(shift, Key::Tab, 3), press(none, Key::Enter, 1)],
            |(now, page, _)| *page == Some(Page::Diagnostics) && now.capture.method == Some(Method::Wgc) && now.capture.probes.is_some(),
            2.0,
        ),
        Step {
            hole: Some(true),
            ..step(
                "um método ganha um buraco preto e a captura troca",
                vec![],
                |(now, _, notices)| {
                    let switched = |notice: &Notice| matches!(notice, Notice::MethodSwitched { from: Method::Wgc, to: Method::Dda, .. });
                    now.capture.method == Some(Method::Dda) && notices.iter().any(switched)
                },
                3.0,
            )
        },
        step("fechar", vec![press(alt, Key::Z, 1)], |(_, page, _)| page.is_none(), 1.0),
        step(
            "desligar o Replay",
            vec![press(alt | shift, Key::F10, 1)],
            |(now, _, notices)| now.replay.is_none() && notices.contains(&Notice::ReplayOff),
            2.0,
        ),
    ]
}

fn recordings(notices: &[Notice]) -> usize {
    notices.iter().filter(|notice| matches!(notice, Notice::RecordingSaved { .. })).count()
}

impl Film {
    pub fn new(folder: PathBuf, hole: Arc<AtomicBool>) -> Self {
        let (frames, received) = mpsc::channel::<Option<(PathBuf, Arc<ColorImage>)>>();
        let writer = thread::spawn(move || {
            received
                .into_iter()
                .map_while(|frame| frame)
                .try_for_each(|(path, image)| save_png(&path, &image).map_err(|error| format!("guardar um quadro: {error}")))
        });
        let now = Instant::now();
        let mut steps = script().into_iter();
        let step = steps.next();
        Self {
            folder,
            hole,
            steps,
            step,
            typed: 0,
            since: now,
            typed_at: now,
            done_at: None,
            shot_at: now,
            shots: 0,
            frames,
            writer: Some(writer),
        }
    }

    /// O teclado e o mouse de quem está no computador não entram no filme.
    pub fn type_into(&mut self, input: &mut RawInput) {
        input.events.clear();
        input.focused = true;
        let Some(step) = &self.step else { return };
        if self.typed_at.elapsed() < BETWEEN_KEYS {
            return;
        }
        if let Some(&(modifiers, key)) = step.keys.get(self.typed) {
            (self.typed, self.typed_at) = (self.typed + 1, Instant::now());
            for pressed in [true, false] {
                input.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
        }
    }

    /// Verdadeiro quando o roteiro acabou e os quadros estão no disco.
    pub fn advance(&mut self, ctx: &Context, snapshot: &Snapshot, page: Option<Page>, notices: &[Notice]) -> Result<bool, String> {
        if self.shot_at.elapsed() >= EVERY {
            self.shot_at = Instant::now();
            self.shots += 1;
            self.shoot(ctx);
        }
        let Some(step) = &self.step else { return self.finish().map(|()| true) };
        if let Some(hole) = step.hole {
            self.hole.store(hole, Ordering::SeqCst);
        }
        if self.done_at.is_none() && self.typed == step.keys.len() && (step.done)(&(snapshot, page, notices)) {
            println!("filme: {} em {:.1} s", step.what, self.since.elapsed().as_secs_f32());
            self.done_at = Some(Instant::now());
        }
        if self.done_at.is_some_and(|at| at.elapsed() >= step.rest) {
            self.step = self.steps.next();
            (self.typed, self.since, self.done_at) = (0, Instant::now(), None);
        } else if self.done_at.is_none() && self.since.elapsed() > LIMIT {
            return Err(format!("o roteiro parou em \"{}\", na tela {page:?}. Avisos: {notices:?}", step.what));
        }
        Ok(false)
    }

    fn shoot(&self, ctx: &Context) {
        let (frames, path) = (self.frames.clone(), self.folder.join(format!("quadro-{:04}.png", self.shots)));
        // Se a escrita já falhou, o motivo aparece em `finish`.
        ctx.request_screenshot(move |image| drop(frames.send(Some((path.clone(), image)))));
    }

    fn finish(&mut self) -> Result<(), String> {
        let _ = self.frames.send(None);
        let Some(writer) = self.writer.take() else { return Ok(()) };
        writer.join().map_err(|_| "a escrita dos quadros caiu".to_owned())?
    }
}

/// Confere a pasta antes de abrir a janela.
pub fn prepare(folder: &Path) -> Result<(), String> {
    crate::places::writable(folder).map_err(|error| format!("a pasta do filme não serve: {error}"))
}
