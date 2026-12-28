//! Critérios 12, 13 e 43: replay e gravação dividem um codificador, e o que derruba um dos dois não derruba o outro.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/screen.rs"]
mod screen;
#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{collections::VecDeque, fs::File, io, path::Path};

use rewindeck_core::contract::{Error, Method, Notice, Packet, Request, RestartReason, SECOND, Tick};
use rewindeck_engine::{
    capture::Switcher,
    disk::Storage,
    sim::TestEncoder,
    sources::{CodecConfig, Encoder, Frame, Output},
};
use screen::Moment;
use studio::{FPS, SIZE, Setup, Studio, names};

/// Segura 6 quadros antes de entregar o primeiro, como os codificadores de verdade.
struct LateEncoder {
    inner: TestEncoder,
    held: VecDeque<Packet>,
}

impl LateEncoder {
    fn new() -> Self {
        Self { inner: TestEncoder::new(SIZE, FPS), held: VecDeque::new() }
    }
}

impl Encoder for LateEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        self.held.extend(self.inner.encode(frame, index, force_key)?);
        Ok(if self.held.len() > 6 { self.held.pop_front().into_iter().collect() } else { Vec::new() })
    }

    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        Ok(self.held.drain(..).collect())
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

/// Funciona até a hora marcada. Depois se cala ou falha.
struct FaultyEncoder {
    inner: TestEncoder,
    good_until: Tick,
    speaks: bool,
}

impl Encoder for FaultyEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        match self.inner.encode(frame, index, force_key)? {
            packets if packets[0].pts < self.good_until => Ok(packets),
            _ if self.speaks => Err(Error::Encoder("a placa sumiu".into())),
            _ => Ok(Vec::new()),
        }
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

/// Replay e gravação ligados desde o zero, com um codificador que estraga na hora marcada.
fn both_with_a_fault(good_until: Tick, speaks: bool, replaced: bool) -> Studio {
    let encoder = FaultyEncoder { inner: TestEncoder::new(SIZE, FPS), good_until, speaks };
    let mut setup = Setup { encoder: Box::new(encoder), ..Setup::new(15) };
    if replaced {
        setup.new_encoder = Some(Box::new(|| Ok(Box::new(TestEncoder::new(SIZE, FPS)))));
    }
    let mut studio = setup.build();
    studio.ask(Request::ReplayOn);
    studio.ask(Request::StartRecording);
    studio
}

fn assert_video(studio: &Studio, path: &Path, from: Tick, to: Tick) {
    studio.assert_same_packets(path, from, to);
    if support::without_ffprobe() {
        return;
    }
    let first = (from * i64::from(FPS) / SECOND) as u32;
    let frames = ((to - from) * i64::from(FPS) / SECOND) as u32;
    assert_eq!(support::decoded_numbers(path), (first..first + frames).collect::<Vec<_>>());
    support::assert_a_click_every_second(path, from);
}

#[test]
fn one_encoder_feeds_the_replay_and_the_recording() {
    let mut studio = Setup { encoder: Box::new(LateEncoder::new()), ..Setup::new(15) }.build();
    let (start, stop, end) = (10 * SECOND + SECOND / 2, 20 * SECOND + SECOND / 4, 30 * SECOND);
    studio.ask(Request::ReplayOn);
    studio.run_until(start);
    studio.ask(Request::StartRecording);
    studio.run_until(stop);
    studio.ask(Request::StopRecording);
    studio.run_until(end);
    // Um codificador só: cada quadro foi codificado uma vez.
    assert_eq!(studio.engine.snapshot().frames.encoded, 30 * u64::from(FPS));
    // Os 6 quadros que o codificador ainda segura não estão no replay.
    let held = SECOND / 10;
    studio.ask(Request::SaveReplay);
    studio.ask(Request::ReplayOff);
    let (saved, _) = studio.saved();

    assert_eq!(studio.notices[..3], [Notice::ReplayOn, Notice::RecordingStarted, Notice::RecordingSaved { path: studio.video(1) }]);
    assert_video(&studio, &studio.video(1), start, stop);
    assert_video(&studio, &saved, 14 * SECOND, end - held);
    // A gravação pediu o quadro-chave dela, e quem parou deixou o codificador recomeçar numa chave.
    let extra: Vec<_> = studio.seen(0, end).iter().filter(|seen| seen.key && seen.pts % SECOND != 0).map(|seen| seen.pts).collect();
    assert_eq!(extra, [start, stop]);
}

#[test]
fn the_replay_can_start_and_stop_during_a_recording() {
    let mut studio = Studio::new(15);
    studio.ask(Request::StartRecording);
    studio.run_until(3 * SECOND + SECOND / 2);
    studio.ask(Request::ReplayOn);
    studio.run_until(9 * SECOND);
    let (saved, length) = studio.save();
    assert_eq!(length, 5 * SECOND + SECOND / 2);
    studio.ask(Request::ReplayOff);
    let end = 12 * SECOND;
    studio.run_until(end);
    studio.ask(Request::StopRecording);
    let recorded = studio.recorded();
    assert_video(&studio, &saved, 3 * SECOND + SECOND / 2, 9 * SECOND);
    assert_video(&studio, &recorded, 0, end);
    assert_eq!(studio.notices, [Notice::RecordingStarted, Notice::ReplayOn, Notice::ReplaySaving, Notice::ReplayOff]);
}

#[test]
fn after_a_suspension_both_start_again_and_nothing_saved_before_is_lost() {
    let mut studio = Studio::replaying(15);
    studio.ask(Request::StartRecording);
    let slept = 20 * SECOND;
    studio.run_until(slept);
    studio.ask(Request::SaveReplay);
    let woke = slept + 3_600 * SECOND;
    studio.clock.sleep_until(woke);
    studio.run_until(woke + 5 * SECOND);
    assert_eq!(studio.engine.snapshot().frames.skipped, 0, "tempo dormindo não é quadro perdido");
    assert_eq!(studio.engine.snapshot().replay, Some(5 * SECOND));
    studio.ask(Request::StopRecording);
    let (before, second) = (studio.saved().0, (studio.recorded(), studio.recorded()).1);
    let after = {
        studio.ask(Request::SaveReplay);
        studio.ask(Request::ReplayOff);
        studio.saved().0
    };

    let restarted = Notice::Restarted { reason: RestartReason::ClockJumped };
    let started = Notice::RecordingStarted;
    let (saving, off) = (Notice::ReplaySaving, Notice::ReplayOff);
    assert_eq!(studio.notices, [Notice::ReplayOn, started.clone(), saving.clone(), restarted, started, saving, off]);
    assert_video(&studio, &before, 5 * SECOND, slept);
    assert_video(&studio, &studio.video(1), 0, slept);
    assert_video(&studio, &second, woke, woke + 5 * SECOND);
    assert!(support::without_ffprobe() || support::key_frames(&after)[0] == 0);
    if !support::without_ffprobe() {
        // O som do arquivo de antes acaba junto com a imagem, sem uma hora de silêncio.
        assert_eq!(support::sound(&studio.video(1), "a:0").len(), 20 * 48_000);
    }
}

#[test]
fn an_encoder_that_stops_answering_is_replaced_after_five_seconds() {
    let good_until = 8 * SECOND;
    let mut studio = both_with_a_fault(good_until, false, true);
    studio.run_until(20 * SECOND);
    studio.ask(Request::StopRecording);
    let (first, second) = (studio.recorded(), studio.recorded());
    let restarted = Notice::Restarted { reason: RestartReason::EncoderStalled };
    assert_eq!(studio.notices, [Notice::ReplayOn, Notice::RecordingStarted, restarted, Notice::RecordingStarted]);

    // O que saiu antes do silêncio está todo lá, e o arquivo acaba na hora em que a troca aconteceu.
    studio.assert_same_packets(&first, 0, good_until);
    let again = studio.seen(good_until, Tick::MAX)[0].pts;
    assert!((13 * SECOND..13 * SECOND + SECOND / 10).contains(&again), "voltou aos {again}");
    studio.assert_same_packets(&second, again, 20 * SECOND);
    let (saved, _) = studio.save();
    assert!(studio.seen(again, Tick::MAX)[0].key);
    if support::without_ffprobe() {
        return;
    }
    let length: f64 = support::probe(&first, "duration").parse().unwrap();
    assert!((length - 13.0).abs() < 0.1, "{length} s");
    assert_eq!(support::decoded_numbers(&saved)[0], (again * i64::from(FPS) / SECOND) as u32);
}

#[test]
fn a_lost_device_starts_both_again_with_another_encoder() {
    let lost = 8 * SECOND;
    let mut studio = both_with_a_fault(lost, true, true);
    studio.run_until(12 * SECOND);
    studio.ask(Request::StopRecording);
    let (first, second) = (studio.recorded(), studio.recorded());
    let restarted = Notice::Restarted { reason: RestartReason::DeviceLost };
    assert_eq!(studio.notices, [Notice::ReplayOn, Notice::RecordingStarted, restarted, Notice::RecordingStarted]);
    studio.assert_same_packets(&first, 0, lost);
    let again = studio.seen(lost, Tick::MAX)[0].pts;
    assert!(again <= lost + SECOND / 20, "voltou aos {again}");
    studio.assert_same_packets(&second, again, 12 * SECOND);
}

/// Sem outro codificador, ou com um que nunca funcionou, insistir não adianta: tudo é encerrado e o erro aparece uma vez.
#[test]
fn without_a_working_encoder_everything_ends_with_what_was_already_recorded() {
    for (good_until, replaced) in [(4 * SECOND, false), (0, true), (0, false)] {
        let mut studio = both_with_a_fault(good_until, true, replaced);
        let error = loop {
            if let Err(error) = studio.try_step() {
                break error;
            }
        };
        assert_eq!(error.to_string(), "codificador: a placa sumiu");
        studio.step();
        let snapshot = studio.engine.snapshot();
        assert_eq!((snapshot.recording, snapshot.replay), (None, None));
        assert_eq!(names(&studio.temporary()), [""; 0]);
        if good_until > 0 {
            studio.assert_same_packets(&studio.video(1), 0, good_until);
            assert_eq!(studio.notices.iter().filter(|notice| **notice == Notice::ReplayOff).count(), 1);
        }
    }
}

#[test]
fn a_failure_in_one_does_not_stop_the_other() {
    // A gravação não consegue criar o arquivo, e o replay segue.
    let mut studio = Studio::replaying(15);
    std::fs::write(studio.video(1), "não toque").unwrap();
    studio.run_until(2 * SECOND);
    studio.ask(Request::StartRecording);
    assert!(studio.try_step().is_err());
    assert_eq!(studio.engine.snapshot().recording, None);
    studio.run_until(5 * SECOND);
    let (saved, _) = studio.save();
    studio.assert_same_packets(&saved, 0, 5 * SECOND);

    // O replay perde a pasta, e a gravação segue.
    let segment = |path: &Path| {
        if path.ends_with("seg-000001.bin") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Box::new(File::create_new(path)?) as Box<dyn Output>)
    };
    let storage = Storage { segment: Box::new(segment), ..support::unsynced() };
    let mut studio = Setup { storage, ..Setup::new(15) }.build();
    studio.ask(Request::StartRecording);
    studio.ask(Request::ReplayOn);
    let error = loop {
        if let Err(error) = studio.try_step() {
            break error;
        }
    };
    assert_eq!(error.to_string(), "o replay parou: permission denied");
    assert_eq!(studio.engine.snapshot().replay, None);
    studio.run_until(6 * SECOND);
    studio.ask(Request::StopRecording);
    let recorded = studio.recorded();
    assert_eq!(studio.notices, [Notice::ReplayOn, Notice::RecordingStarted, Notice::ReplayOff]);
    studio.assert_same_packets(&recorded, 0, 6 * SECOND);
}

/// O teste que a gravação manual já passava: a captura muda de tamanho, falha e se cala, e o replay é um só do começo ao fim.
#[test]
fn nothing_the_screen_does_starts_the_replay_again() {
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
    let (capture, _) = screen::setup(wgc, dda);
    let mut studio = Setup { source: Box::new(Switcher::new(capture)), ..Setup::new(15) }.build();
    studio.ask(Request::ReplayOn);
    studio.run_until(12 * SECOND);
    let (path, length) = studio.save();

    assert_eq!(length, 12 * SECOND);
    let failed = Notice::CaptureFailed { reason: "captura: falha simulada".into() };
    let switched = Notice::MethodSwitched { monitor: "DISPLAY1".into(), from: Method::Wgc, to: Method::Dda };
    assert_eq!(studio.notices, [Notice::ReplayOn, failed, Notice::CaptureRecovered, switched, Notice::ReplaySaving]);
    studio.assert_same_packets(&path, 0, 12 * SECOND);
    if !support::without_ffprobe() {
        assert_eq!(support::probe(&path, "width,height,duration,nb_read_packets"), "64,48,12.000000,720");
        support::assert_a_click_every_second(&path, 0);
    }
}
