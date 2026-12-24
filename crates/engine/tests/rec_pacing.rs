//! Critério 2: com a captura irregular, cada quadro aparece no arquivo na hora em que foi capturado.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;

use rewindeck_core::{
    contract::{Config, Error, Event, Notice, Packet, Request, SECOND, Tick},
    pacing,
};
use rewindeck_engine::{
    mp4,
    session::{Engine, Parts},
    sim::{ScriptedSource, SimClock, TestEncoder},
    sources::{Clock, CodecConfig, Encoder, Frame},
};

const SIZE: (u32, u32) = (64, 48);

/// Codificador que trava uma vez, como quando a placa está ocupada com o jogo.
struct StallingEncoder {
    inner: TestEncoder,
    clock: Arc<SimClock>,
    stall_at: Option<u64>,
}

impl Encoder for StallingEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        if self.stall_at.take_if(|at| index >= *at).is_some() {
            self.clock.sleep_until(self.clock.now() + SECOND * 3 / 10);
        }
        self.inner.encode(frame, index, force_key)
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

/// Regular, parado por 2 s, uma rajada, 20 quadros por segundo e regular até o fim.
fn irregular_stamps(fps: u32) -> Vec<Tick> {
    let regular = |from: u64, to: u64| (from * u64::from(fps)..to * u64::from(fps)).map(move |index| pacing::tick_of(index, fps) + 7_777);
    let burst = (0..30).map(|frame| 4 * SECOND + 123_456 + frame * 3_000);
    let slow = (0..40).map(|frame| 5 * SECOND + 31_000 + frame * SECOND / 20);
    regular(0, 2).chain(burst).chain(slow).chain(regular(7, 10)).collect()
}

fn record(source: ScriptedSource, stall_at: Option<u64>, fps: u32, seconds: i64, path: &std::path::Path) -> Vec<Notice> {
    let clock = Arc::new(SimClock::default());
    let output = path.to_owned();
    let mut engine = Engine::new(Parts {
        encoder: Box::new(StallingEncoder { inner: TestEncoder::new(SIZE, fps), clock: clock.clone(), stall_at }),
        source: Box::new(source),
        clock,
        config: Config { fps, ..Default::default() },
        new_path: Box::new(move || output.clone()),
    });
    let mut notices = Vec::new();
    let mut step = |engine: &mut Engine| {
        let events = engine.step().unwrap();
        notices.extend(events.into_iter().filter_map(|event| if let Event::Notice(notice) = event { Some(notice) } else { None }));
    };
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(seconds * SECOND) {
        step(&mut engine);
    }
    engine.handle(Request::StopRecording).unwrap();
    step(&mut engine);
    notices
}

#[test]
fn every_frame_is_shown_when_it_was_captured_at_every_rate() {
    if support::without_ffprobe() {
        return;
    }
    for fps in [30, 60, 120] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("irregular.mp4");
        let stamps = irregular_stamps(fps);
        record(ScriptedSource::new(SIZE, stamps.clone()), Some(8 * u64::from(fps)), fps, 10, &path);

        let numbers = support::decoded_numbers(&path);
        let times = support::times(&path, "v");
        assert_eq!(numbers.len(), times.len());
        // O arquivo começa no primeiro tique com imagem.
        let first = pacing::tick_of(pacing::index_at(stamps[0] - 1, fps) + 1, fps) as f64 / SECOND as f64;
        let period = 1.0 / f64::from(fps);
        let mut last = None;
        for (&number, time) in numbers.iter().zip(&times) {
            let shown = first + time;
            let newest = pacing::newest(&stamps, (shown * SECOND as f64).round() as Tick + 1).unwrap() as u32;
            assert_eq!(number, newest, "{fps} quadros: aos {shown:.4} s");
            if last.replace(number) != Some(number) {
                let captured = stamps[number as usize] as f64 / SECOND as f64;
                assert!((0.0..=period + 1e-6).contains(&(shown - captured)), "{fps} quadros: {number} atrasou {}", shown - captured);
            }
        }
        // A travada de 300 ms não encolhe o tempo: a duração é a do relógio.
        let length: f64 = support::probe(&path, "duration").parse().unwrap();
        assert!((length - 10.0).abs() < period, "{fps} quadros: {length} s");
        assert!(times.windows(2).any(|pair| pair[1] - pair[0] > 0.28), "{fps} quadros: a travada não pulou nenhum quadro");
        assert!(numbers.len() < 10 * fps as usize);
    }
}

#[test]
fn a_screen_that_changes_size_keeps_the_last_image_and_the_recording() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("resized.mp4");
    let stamps = (0..240).map(|index| pacing::tick_of(index, 60)).collect();
    let mut source = ScriptedSource::new(SIZE, stamps);
    source.resized = Some((SECOND..2 * SECOND, (128, 96)));
    let seen = record(source, None, 60, 4, &path);

    let failed = Notice::CaptureFailed { reason: "captura: a tela mudou de 64 × 48 para 128 × 96".into() };
    assert_eq!(seen, [Notice::RecordingStarted, failed, Notice::CaptureRecovered, Notice::RecordingSaved { path: path.clone() }]);
    if support::without_ffprobe() {
        return;
    }
    let expected: Vec<_> = (0..240).map(|number| if (60..120).contains(&number) { 59 } else { number }).collect();
    assert_eq!(support::decoded_numbers(&path), expected);
}

#[test]
fn recording_again_right_away_works_on_a_still_screen() {
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().to_owned();
    let mut paths = (1..).map(move |number| output.join(format!("{number}.mp4")));
    let mut engine = Engine::new(Parts {
        source: Box::new(ScriptedSource::new(SIZE, vec![0])),
        encoder: Box::new(TestEncoder::new(SIZE, 60)),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(move || paths.next().unwrap()),
    });
    for number in 1..=2 {
        engine.handle(Request::StartRecording).unwrap();
        (0..60).for_each(|_| drop(engine.step().unwrap()));
        assert_eq!(engine.snapshot().recording, Some(SECOND));
        engine.handle(Request::StopRecording).unwrap();
        engine.step().unwrap();
        assert_eq!(mp4::inspect(&folder.path().join(format!("{number}.mp4"))).unwrap().frames, 60);
    }
}
