//! Critério 39: o disco para por 3 segundos, em tempo real. Nenhum pacote codificado some; o que se perde é tique, antes de codificar.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
    thread,
    time::Duration,
};

use rewindeck_core::contract::{Codec, Config, Event, FrameCount, Notice, Request, SECOND};
use rewindeck_engine::{
    disk::Storage,
    session::{Engine, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, StreamEncoder, TestEncoder, WallClock},
    sources::{Clock, Encoder, Output, PcmEncoder},
};
use support::witness::{Hash, WitnessedEncoder, hashes_in_file};

const SIZE: (u32, u32) = (320, 192);
const FPS: u32 = 60;
const SECONDS: i64 = 8;

/// Para por 3 segundos na quarta escrita, que é o terceiro segundo da gravação.
struct StalledDisk {
    file: File,
    writes: u32,
}

impl Write for StalledDisk {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        if self.writes == 4 {
            thread::sleep(Duration::from_secs(3));
        }
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for StalledDisk {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl Output for StalledDisk {
    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

struct Recorded {
    encoded: Vec<Hash>,
    frames: FrameCount,
    notices: Vec<Notice>,
    seconds: f64,
}

/// `limit` é o teto da fila em bytes.
fn record(encoder: Box<dyn Encoder>, limit: usize, path: &Path) -> Recorded {
    let encoder = WitnessedEncoder::new(encoder);
    let seen = encoder.seen.clone();
    let clock = Arc::new(WallClock::start());
    let output = path.to_owned();
    let open = |path: &Path| Ok(Box::new(StalledDisk { file: File::create_new(path)?, writes: 0 }) as Box<dyn Output>);
    let mut engine = Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, FPS)),
        encoder: Box::new(encoder),
        clock: clock.clone(),
        config: Config { fps: FPS, ..Default::default() },
        new_path: Box::new(move || output.clone()),
    })
    .with_sound(Sound {
        system: Box::new(SimAudio::new(clock.clone(), AudioScript::new(Signal::Clicks { every: SECOND }))),
        microphone: None,
        new_encoder: Box::new(|track| Ok(Box::new(PcmEncoder::new(track)))),
    })
    .with_storage(Storage { open: Box::new(open), limit, ..Default::default() });

    let mut notices = Vec::new();
    let mut step = |engine: &mut Engine| {
        let events = engine.step().unwrap();
        notices.extend(events.into_iter().filter_map(|event| if let Event::Notice(notice) = event { Some(notice) } else { None }));
        matches!(notices.last(), Some(Notice::RecordingSaved { .. }))
    };
    engine.handle(Request::StartRecording).unwrap();
    let start = clock.now();
    while engine.snapshot().recording < Some(SECONDS * SECOND) {
        step(&mut engine);
    }
    engine.handle(Request::StopRecording).unwrap();
    let seconds = (clock.now() - start) as f64 / SECOND as f64;
    while !step(&mut engine) {
        assert!(clock.now() < 60 * SECOND, "a gravação não terminou");
    }
    let encoded = seen.lock().unwrap().iter().map(|packet| packet.hash).collect();
    Recorded { encoded, frames: engine.snapshot().frames, notices, seconds }
}

fn assert_nothing_was_lost(recorded: &Recorded, path: &Path) {
    assert!(recorded.frames.skipped > 0, "a fila nunca encheu: o teste não provou nada");
    assert_eq!(recorded.frames.encoded, recorded.encoded.len() as u64);
    assert!(hashes_in_file(path) == recorded.encoded, "o arquivo não tem os mesmos pacotes que saíram do codificador");
    let dropped: u64 = recorded.notices.iter().map(|notice| if let Notice::FramesDropped { count } = notice { *count } else { 0 }).sum();
    assert!((1..=recorded.frames.skipped).contains(&dropped), "{dropped} avisados de {}", recorded.frames.skipped);

    if support::without_ffprobe() {
        return;
    }
    let length: f64 = support::probe(path, "duration").parse().unwrap();
    assert!((length - recorded.seconds).abs() < 0.1, "arquivo de {length} s para {} s de relógio", recorded.seconds);
    // O som não foi pulado: há um estalo por segundo, na hora, inclusive com o disco parado.
    let sound = support::sound(path, "a:0");
    assert!((sound.len() as f64 / 48_000.0 - length).abs() < 0.05);
    for second in 1..SECONDS as usize {
        let around = &sound[second * 48_000 - 960..second * 48_000 + 960];
        assert!(around.iter().any(|sample| sample.abs() > 0.4), "sem estalo aos {second} s");
    }
}

#[test]
fn every_packet_of_the_test_encoder_reaches_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("slow.mp4");
    let recorded = record(Box::new(TestEncoder::new(SIZE, FPS)), 500_000, &path);
    assert_nothing_was_lost(&recorded, &path);
    if support::without_ffprobe() {
        return;
    }
    // O número de cada quadro continua sendo o da hora em que ele aparece.
    let times = support::times(&path, "v");
    let first = support::decoded_numbers(&path)[0];
    for (number, time) in support::decoded_numbers(&path).iter().zip(times) {
        assert_eq!(f64::from(number - first), (time * f64::from(FPS)).round());
    }
}

#[test]
fn a_real_stream_decodes_to_the_same_images() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("original.h264");
    let stream = support::encoded_stream(Codec::H264, SIZE, FPS, SECONDS as u32 + 1);
    std::fs::write(&original, &stream).unwrap();
    let path = folder.path().join("slow.mp4");
    let recorded = record(Box::new(StreamEncoder::new(Codec::H264, SIZE, FPS, &stream).unwrap()), 500_000, &path);
    assert_nothing_was_lost(&recorded, &path);
    let decoded = support::frame_hashes(&path);
    assert_eq!(decoded.len(), recorded.encoded.len());
    assert!(support::frame_hashes(&original).starts_with(&decoded));
}
