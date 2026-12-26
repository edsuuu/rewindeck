//! O caminho dos dois sentidos entre a captura e o resto: pedido chega, aviso sai, estado aparece, e falha não encerra.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use rewindeck_core::{
    black::Verdict,
    contract::{CaptureStatus, Config, Error, Event, Method, MethodChoice, Notice, Request, SECOND, Tick},
    pacing,
};
use rewindeck_engine::{
    mp4,
    session::{Engine, Parts},
    sim::{NumberedSource, SimClock, TestEncoder},
    sources::{Frame, VideoSource},
};

/// Captura falsa: guarda o que pediram e avisa quando troca, como o `Switcher` vai fazer.
struct FakeCapture {
    asked: Arc<Mutex<Vec<MethodChoice>>>,
    status: CaptureStatus,
    notices: Vec<Notice>,
}

impl VideoSource for FakeCapture {
    fn latest(&mut self, _until: Tick) -> Result<Option<Frame>, Error> {
        Ok(None)
    }

    fn size(&self) -> (u32, u32) {
        (64, 48)
    }

    fn select(&mut self, choice: MethodChoice) {
        self.asked.lock().unwrap().push(choice);
        self.status = CaptureStatus { method: Some(Method::Dda), choice, verdict: Verdict::Hole, ..Default::default() };
        self.notices.push(switched());
    }

    fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    fn status(&self) -> CaptureStatus {
        self.status.clone()
    }
}

fn switched() -> Notice {
    Notice::MethodSwitched { monitor: "DISPLAY1".into(), from: Method::Wgc, to: Method::Dda }
}

fn notices(events: &[Event]) -> Vec<Notice> {
    let notice = |event: &Event| match event {
        Event::Notice(notice) => Some(notice.clone()),
        Event::Snapshot(_) => None,
    };
    events.iter().filter_map(notice).collect()
}

#[test]
fn a_method_request_reaches_the_capture_and_its_answer_comes_back() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let source = FakeCapture { asked: asked.clone(), status: CaptureStatus::default(), notices: Vec::new() };
    let mut engine = Engine::new(Parts {
        source: Box::new(source),
        encoder: Box::new(TestEncoder::new((64, 48), 60)),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(|| unreachable!("nada grava neste teste")),
    });

    let before = engine.step().unwrap();
    assert!(notices(&before).is_empty());
    assert_eq!(engine.snapshot().capture, CaptureStatus::default());

    let choice = MethodChoice::Fixed(Method::Dda);
    engine.handle(Request::SwitchMethod(choice)).unwrap();
    let after = engine.step().unwrap();

    assert_eq!(*asked.lock().unwrap(), [choice]);
    assert_eq!(notices(&after), [switched()]);
    let expected = CaptureStatus { method: Some(Method::Dda), choice, verdict: Verdict::Hole, ..Default::default() };
    let Some(Event::Snapshot(snapshot)) = after.last() else { panic!("o passo não trouxe o retrato do motor") };
    assert_eq!(snapshot.capture, expected);
    assert_eq!(snapshot.config.capture.choice, choice);

    // O aviso sai uma vez só.
    assert!(notices(&engine.step().unwrap()).is_empty());
}

/// Falha num intervalo e depois volta, como quando um jogo troca a resolução e sai.
struct FailingCapture {
    inner: NumberedSource,
    fails: Range<Tick>,
}

impl VideoSource for FailingCapture {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        if self.fails.contains(&until) {
            return Err(Error::Capture("falha simulada".into()));
        }
        self.inner.latest(until)
    }

    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
}

#[test]
fn a_capture_failure_never_ends_the_recording() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("failure.mp4");
    let output = path.clone();
    let source = FailingCapture { inner: NumberedSource::new((64, 48), 60), fails: SECOND * 3 / 2..SECOND * 5 / 2 };
    let mut engine = Engine::new(Parts {
        source: Box::new(source),
        encoder: Box::new(TestEncoder::new((64, 48), 60)),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(move || output.clone()),
    });
    let mut seen = Vec::new();
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(4 * SECOND) {
        seen.extend(notices(&engine.step().unwrap()));
    }
    engine.handle(Request::StopRecording).unwrap();
    seen.extend(notices(&engine.step().unwrap()));

    // Um aviso quando falha e um quando volta, não um por quadro.
    let failed = Notice::CaptureFailed { reason: "captura: falha simulada".into() };
    assert_eq!(seen, [Notice::RecordingStarted, failed, Notice::CaptureRecovered, Notice::RecordingSaved { path: path.clone() }]);
    let summary = mp4::inspect(&path).unwrap();
    let boxes: Vec<_> = summary.boxes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!((boxes, summary.frames), (vec!["ftyp", "mdat", "moov"], 240));

    if support::without_ffprobe() {
        return;
    }
    // O tempo não anda para trás nem encolhe: a última imagem boa cobre a falha.
    let expected: Vec<_> = (0..240).map(|number| if (90..150).contains(&number) { 89 } else { number }).collect();
    assert_eq!(support::decoded_numbers(&path), expected);
}

/// Falha, cala e falha de novo por um segundo. Calar não é voltar.
struct FlickeringCapture(NumberedSource);

impl VideoSource for FlickeringCapture {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        match pacing::index_at(until, 60) {
            index @ 60..120 if index % 2 == 0 => Err(Error::Capture("falha simulada".into())),
            60..120 => Ok(None),
            _ => self.0.latest(until),
        }
    }

    fn size(&self) -> (u32, u32) {
        self.0.size()
    }
}

#[test]
fn only_a_picture_proves_that_the_capture_came_back() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("flicker.mp4");
    let mut engine = Engine::new(Parts {
        source: Box::new(FlickeringCapture(NumberedSource::new((64, 48), 60))),
        encoder: Box::new(TestEncoder::new((64, 48), 60)),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(move || path.clone()),
    });
    engine.handle(Request::StartRecording).unwrap();
    let seen: Vec<_> = (0..180).flat_map(|_| notices(&engine.step().unwrap())).collect();

    let failed = Notice::CaptureFailed { reason: "captura: falha simulada".into() };
    assert_eq!(seen, [Notice::RecordingStarted, failed, Notice::CaptureRecovered]);
}
