//! O fio de ponta a ponta: quadro numerado, codificador, MP4 e de volta pelo ffmpeg.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{path::Path, sync::Arc};

use rewindeck_core::contract::{Config, Event, Notice, Request, SECOND};
use rewindeck_engine::{
    mp4,
    session::{Engine, Parts},
    sim::{NumberedSource, SimClock, TestEncoder},
};

const SIZE: (u32, u32) = (64, 48);

fn engine(path: &Path) -> Engine {
    let path = path.to_owned();
    let config = Config::default();
    Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, config.fps)),
        encoder: Box::new(TestEncoder::new(SIZE, config.fps)),
        clock: Arc::new(SimClock::default()),
        config,
        new_path: Box::new(move || path.clone()),
    })
}

fn record(engine: &mut Engine, seconds: i64) {
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(seconds * SECOND) {
        engine.step().unwrap();
    }
}

#[test]
fn ten_seconds_become_600_numbered_frames() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thread.mp4");
    let mut engine = engine(&path);
    record(&mut engine, 10);
    engine.handle(Request::StopRecording).unwrap();

    let events = engine.step().unwrap();
    assert!(events.contains(&Event::Notice(Notice::RecordingSaved { path: path.clone() })));
    let summary = mp4::inspect(&path).unwrap();
    let boxes: Vec<_> = summary.boxes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(boxes, ["ftyp", "mdat", "moov"]);
    assert_eq!(summary.frames, 600);

    if support::without_ffprobe() {
        return;
    }
    assert_eq!(support::probe(&path, "codec_name,width,height,r_frame_rate,duration,nb_read_packets"), "h264,64,48,60/1,10.000000,600");
    assert_eq!(support::key_frames(&path), (0..10).map(|second| second * 60).collect::<Vec<_>>());
    assert_eq!(support::decoded_numbers(&path), (0..600).collect::<Vec<_>>());
}

#[test]
fn a_recording_that_never_finished_still_opens() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("interrupted.mp4");
    let mut engine = engine(&path);
    record(&mut engine, 10);
    drop(engine);

    assert_eq!(mp4::inspect(&path).unwrap().frames, 540);
    if support::without_ffprobe() {
        return;
    }
    assert_eq!(support::decoded_numbers(&path), (0..540).collect::<Vec<_>>());
}

#[test]
fn a_recording_never_overwrites_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("family.mp4");
    std::fs::write(&path, "não toque").unwrap();
    let mut engine = engine(&path);
    engine.handle(Request::StartRecording).unwrap();

    assert!(engine.step().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "não toque");
}

#[test]
fn a_size_that_is_not_a_multiple_of_16_is_cropped() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cropped.mp4");
    let output = path.clone();
    let size = (118, 66);
    let mut engine = Engine::new(Parts {
        source: Box::new(NumberedSource::new(size, 60)),
        encoder: Box::new(TestEncoder::new(size, 60)),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(move || output.clone()),
    });
    record(&mut engine, 1);
    engine.handle(Request::StopRecording).unwrap();

    if support::without_ffprobe() {
        return;
    }
    assert_eq!(support::probe(&path, "width,height"), "118,66");
    assert_eq!(support::decoded_numbers(&path), (0..60).collect::<Vec<_>>());
}
