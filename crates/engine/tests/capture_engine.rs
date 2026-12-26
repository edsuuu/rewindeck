//! O motor inteiro sobre o `Switcher`: aviso sai em `Event`, pedido chega à captura e o MP4 conta de onde veio cada quadro.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/screen.rs"]
mod screen;
mod support;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rewindeck_core::{
    black::Verdict,
    contract::{Config, Event, Method, MethodChoice, Notice, Request, SECOND, Tick},
};
use rewindeck_engine::{
    capture::{Setup, Switcher},
    mp4,
    session::{Engine, Parts},
    sim::{SimClock, TestEncoder},
};
use screen::{DDA_NUMBERS, FPS, Moment, SIZE, good, setup};
use tempfile::TempDir;

struct Studio {
    engine: Engine,
    folder: TempDir,
    notices: Vec<Notice>,
}

impl Studio {
    fn new(setup: Setup) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut paths = (1..).map({
            let folder = folder.path().to_owned();
            move |number| folder.join(format!("{number}.mp4"))
        });
        let engine = Engine::new(Parts {
            source: Box::new(Switcher::new(setup)),
            encoder: Box::new(TestEncoder::new(SIZE, FPS)),
            clock: Arc::new(SimClock::default()),
            config: Config { fps: FPS, ..Config::default() },
            new_path: Box::new(move || paths.next().unwrap()),
        });
        Self { engine, folder, notices: Vec::new() }
    }

    fn step(&mut self) {
        for event in self.engine.step().unwrap() {
            if let Event::Notice(notice) = event {
                self.notices.push(notice);
            }
        }
    }

    fn record_until(&mut self, length: Tick) {
        while self.engine.snapshot().recording < Some(length) {
            self.step();
        }
    }

    fn path(&self, number: u32) -> PathBuf {
        self.folder.path().join(format!("{number}.mp4"))
    }

    fn finish(&mut self, number: u32) -> PathBuf {
        self.engine.handle(Request::StopRecording).unwrap();
        self.step();
        let path = self.path(number);
        assert_eq!(self.notices.pop(), Some(Notice::RecordingSaved { path: path.clone() }));
        path
    }
}

fn switched(from: Method, to: Method) -> Notice {
    Notice::MethodSwitched { monitor: "DISPLAY1".into(), from, to }
}

/// Um arquivo só, terminado, com um quadro por período do relógio.
fn assert_whole(path: &Path, seconds: u64) {
    let summary = mp4::inspect(path).unwrap();
    let boxes: Vec<_> = summary.boxes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!((boxes, summary.frames), (vec!["ftyp", "mdat", "moov"], seconds * u64::from(FPS)));
}

#[test]
fn a_hole_becomes_a_notice_and_leaves_the_video() {
    let (setup, _) = setup(|at| Moment { hole: at >= 3 * SECOND, ..Default::default() }, good);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(6 * SECOND);
    let path = studio.finish(1);

    assert_eq!(studio.notices, [Notice::RecordingStarted, switched(Method::Wgc, Method::Dda)]);
    assert_eq!(studio.engine.snapshot().capture.method, Some(Method::Dda));
    assert!(studio.engine.snapshot().capture.probes.is_some());
    assert_whole(&path, 6);
    if support::without_ffprobe() {
        return;
    }
    // O número de cada quadro diz o método: até a troca é o WGC, depois só o Desktop Duplication, sem buraco no tempo.
    let numbers = support::decoded_numbers(&path);
    let first = numbers.iter().position(|&number| number >= DDA_NUMBERS).unwrap();
    assert!(first <= 5 * FPS as usize, "trocou no quadro {first}");
    let expected: Vec<_> = (0..360).map(|index| if (index as usize) < first { index } else { DDA_NUMBERS + index }).collect();
    assert_eq!(numbers, expected);
}

#[test]
fn protected_content_does_not_stop_the_recording() {
    let (setup, _) = setup(good, |at| Moment { protected: (3 * SECOND..5 * SECOND).contains(&at), ..Default::default() });
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(4 * SECOND);
    assert_eq!(studio.engine.snapshot().capture.verdict, Verdict::Protected);
    studio.record_until(8 * SECOND);
    let path = studio.finish(1);

    assert_eq!(studio.notices, [Notice::RecordingStarted], "sem janela protegida, o sinal do Windows não vira aviso");
    assert_eq!(studio.engine.snapshot().capture.method, Some(Method::Wgc));
    assert_whole(&path, 8);
}

#[test]
fn asking_for_a_method_changes_the_one_in_use() {
    let (setup, _) = setup(good, good);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(SECOND);
    assert_eq!(studio.engine.snapshot().capture.method, Some(Method::Wgc));

    let choice = MethodChoice::Fixed(Method::Dda);
    studio.engine.handle(Request::SwitchMethod(choice)).unwrap();
    studio.record_until(2 * SECOND);
    let capture = studio.engine.snapshot().capture;
    assert_eq!((capture.method, capture.choice), (Some(Method::Dda), choice));
    assert_eq!(studio.notices, [Notice::RecordingStarted, switched(Method::Wgc, Method::Dda)]);

    let path = studio.finish(1);
    if support::without_ffprobe() {
        return;
    }
    let numbers = support::decoded_numbers(&path);
    assert!(numbers[..60].iter().all(|&number| number < DDA_NUMBERS));
    assert!(numbers[60..].iter().all(|&number| number >= DDA_NUMBERS));
}

/// Critério 43, tudo na mesma gravação: jogo que troca a resolução, tela bloqueada, captura muda e buraco.
#[test]
fn nothing_the_screen_does_ends_the_recording() {
    fn wgc(at: Tick) -> Moment {
        Moment {
            size: (2 * SECOND..4 * SECOND).contains(&at).then_some((128, 64)),
            fails: (5 * SECOND..7 * SECOND).contains(&at),
            silent: at >= 9 * SECOND,
            ..Default::default()
        }
    }
    fn dda(at: Tick) -> Moment {
        Moment { silent: false, hole: at < 8 * SECOND, ..wgc(at.min(8 * SECOND)) }
    }
    let (setup, _) = setup(wgc, dda);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(12 * SECOND);
    let path = studio.finish(1);

    let failed = Notice::CaptureFailed { reason: "captura: falha simulada".into() };
    let expected = [Notice::RecordingStarted, failed, Notice::CaptureRecovered, switched(Method::Wgc, Method::Dda)];
    assert_eq!(studio.notices, expected);
    assert_eq!(studio.engine.snapshot().size, SIZE);
    assert_whole(&path, 12);
    if !support::without_ffprobe() {
        assert_eq!(support::probe(&path, "width,height,duration,nb_read_packets"), "64,48,12.000000,720");
    }
}

#[test]
fn the_next_recording_does_not_open_with_the_picture_of_the_last_one() {
    let (setup, _) = setup(|at| Moment { hole: at >= 5 * SECOND, ..Default::default() }, good);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(2 * SECOND);
    studio.finish(1);
    // Dez segundos sem gravar: ninguém pede quadro à captura.
    for _ in 0..10 * FPS {
        studio.step();
    }
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(2 * SECOND);
    let path = studio.finish(2);

    assert_whole(&path, 2);
    if support::without_ffprobe() {
        return;
    }
    let numbers = support::decoded_numbers(&path);
    assert!(numbers.iter().all(|&number| number >= DDA_NUMBERS), "começou no quadro {}", numbers[0]);
}

/// Com a tela parada a captura não tem nada novo a contar, e mesmo assim o segundo arquivo precisa da imagem atual.
#[test]
fn recording_again_on_a_still_screen_misses_no_frame() {
    let still = |_| Moment { still: true, ..Default::default() };
    for choice in [MethodChoice::Auto, MethodChoice::Fixed(Method::Wgc), MethodChoice::Fixed(Method::Dda)] {
        for pause in 0..=3 {
            let (mut setup, _) = setup(still, still);
            setup.config.choice = choice;
            let mut studio = Studio::new(setup);
            for (number, seconds) in [(1, 2), (2, 5)] {
                studio.engine.handle(Request::StartRecording).unwrap();
                (0..seconds * FPS).for_each(|_| studio.step());
                let recorded = studio.engine.snapshot().recording;
                assert_eq!(recorded, Some(Tick::from(seconds) * SECOND), "{choice:?}, gravação {number}, pausa de {pause} s");
                assert_whole(&studio.finish(number), seconds.into());
                (0..pause * FPS).for_each(|_| studio.step());
            }
        }
    }
}

/// Aconteceu no PC: 5 s sem nenhuma imagem do Desktop Duplication. Não há o que gravar, mas a pessoa precisa saber.
#[test]
fn a_recording_without_any_picture_is_told_right_away() {
    let late = |at| Moment { silent: at < 5 * SECOND, ..Default::default() };
    for choice in [MethodChoice::Auto, MethodChoice::Fixed(Method::Wgc), MethodChoice::Fixed(Method::Dda)] {
        let (mut setup, _) = setup(late, late);
        setup.config.choice = choice;
        let mut studio = Studio::new(setup);
        let failed = Notice::CaptureFailed { reason: "captura: nenhuma imagem chegou ainda".into() };
        // Quem viu o aviso, parou e tentou de novo precisa ser avisado outra vez.
        for _ in 0..2 {
            studio.engine.handle(Request::StartRecording).unwrap();
            (0..FPS).for_each(|_| studio.step());
            assert_eq!(studio.notices, std::slice::from_ref(&failed), "{choice:?}");
            studio.engine.handle(Request::StopRecording).unwrap_err();
            studio.notices.clear();
        }

        studio.engine.handle(Request::StartRecording).unwrap();
        studio.record_until(4 * SECOND);
        assert_whole(&studio.finish(3), 4);
        assert_eq!(studio.notices, [failed, Notice::CaptureRecovered, Notice::RecordingStarted], "{choice:?}");
    }
}

/// O pedido encerra a comparação do começo, que já tinha recebido a única imagem de uma tela parada.
#[test]
fn asking_for_a_method_during_the_first_comparison_keeps_the_picture() {
    let still = |_| Moment { still: true, ..Default::default() };
    let late = |at| Moment { still: true, silent: at < SECOND, ..Default::default() };
    let (setup, _) = setup(still, late);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    (0..6).for_each(|_| studio.step());
    assert_eq!(studio.engine.snapshot().recording, Some(0), "a comparação do começo já tinha acabado");

    studio.engine.handle(Request::SwitchMethod(MethodChoice::Fixed(Method::Wgc))).unwrap();
    (0..FPS).for_each(|_| studio.step());
    assert_eq!(studio.engine.snapshot().recording, Some(SECOND));
    assert_eq!(studio.notices, [Notice::RecordingStarted]);
}

/// Trocar para um método que não entrega nada congelaria o vídeo na última imagem do anterior.
#[test]
fn a_method_without_any_picture_is_told_and_automatic_leaves_it() {
    let mute = |_| Moment { silent: true, ..Default::default() };
    let (setup, _) = setup(good, mute);
    let mut studio = Studio::new(setup);
    studio.engine.handle(Request::StartRecording).unwrap();
    studio.record_until(SECOND);
    studio.engine.handle(Request::SwitchMethod(MethodChoice::Fixed(Method::Dda))).unwrap();
    studio.record_until(2 * SECOND);
    let failed = Notice::CaptureFailed { reason: "captura: nenhuma imagem chegou ainda".into() };
    assert_eq!(studio.notices, [Notice::RecordingStarted, switched(Method::Wgc, Method::Dda), failed]);
    studio.notices.clear();

    studio.engine.handle(Request::SwitchMethod(MethodChoice::Auto)).unwrap();
    studio.record_until(3 * SECOND);
    assert_whole(&studio.finish(1), 3);
    assert_eq!(studio.notices, [Notice::CaptureRecovered, switched(Method::Dda, Method::Wgc)]);
}
