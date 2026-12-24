//! Critérios 4, 5 e 41: o arquivo que não se perde, com processo morto, disco cheio ou alguém mexendo durante a gravação.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use rewindeck_core::contract::{Config, Error, Event, Notice, Packet, Request, SECOND};
use rewindeck_engine::{
    disk::Storage,
    mp4,
    recording::repair,
    session::{Engine, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, TestEncoder},
    sources::{CodecConfig, Encoder, Frame, Output, PcmEncoder},
};

const SIZE: (u32, u32) = (64, 48);

fn engine_with(encoder: Box<dyn Encoder>, path: &Path) -> Engine {
    let output = path.to_owned();
    let clock = Arc::new(SimClock::default());
    let sound = Sound {
        system: Box::new(SimAudio::new(clock.clone(), AudioScript::new(Signal::Sine { hertz: 440.0 }))),
        microphone: None,
        new_encoder: Box::new(|track| Ok(Box::new(PcmEncoder::new(track)))),
    };
    Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, 60)),
        encoder,
        clock,
        config: Config::default(),
        new_path: Box::new(move || output.clone()),
    })
    .with_sound(sound)
}

fn engine(path: &Path) -> Engine {
    engine_with(Box::new(TestEncoder::new(SIZE, 60)), path)
}

fn record(engine: &mut Engine, seconds: i64) {
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(seconds * SECOND) {
        engine.step().unwrap();
    }
}

/// Uma gravação de 4 segundos em que o processo morreu: 3 estão no disco.
fn interrupted(folder: &Path) -> PathBuf {
    let path = folder.join("interrupted.mp4");
    let mut engine = engine(&path);
    record(&mut engine, 4);
    drop(engine);
    path
}

fn boxes(path: &Path) -> Vec<String> {
    mp4::inspect(path).unwrap().boxes.into_iter().map(|(name, _)| name).collect()
}

fn assert_whole(path: &Path, frames: u32) {
    assert_eq!(boxes(path), ["ftyp", "mdat", "moov"]);
    assert_eq!(mp4::inspect(path).unwrap().frames, u64::from(frames));
    if !support::without_ffprobe() {
        assert_eq!(support::decoded_numbers(path), (0..frames).collect::<Vec<_>>());
        assert!(!support::sound(path, "a:0").is_empty());
    }
}

#[test]
fn an_interrupted_recording_is_finished_with_everything_it_had() {
    let folder = tempfile::tempdir().unwrap();
    let path = interrupted(folder.path());
    let before = mp4::inspect(&path).unwrap();
    assert!(before.fragmented);

    assert!(repair(&path).unwrap());
    assert_whole(&path, 180);
    let after = mp4::inspect(&path).unwrap();
    let places = |summary: &mp4::Summary| summary.tracks[0].samples.iter().map(|sample| (sample.offset, sample.size)).collect::<Vec<_>>();
    assert_eq!(places(&after), places(&before));

    // Quem já está inteiro não é tocado.
    let bytes = fs::read(&path).unwrap();
    assert!(!repair(&path).unwrap());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn a_cut_at_any_byte_is_repaired_or_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let whole = fs::read(interrupted(folder.path())).unwrap();
    let path = folder.path().join("cut.mp4");
    let mut most = 0;
    for length in (0..whole.len()).step_by(997).chain(whole.len() - 40..whole.len()) {
        fs::write(&path, &whole[..length]).unwrap();
        match repair(&path) {
            Ok(repaired) => {
                assert!(repaired);
                let summary = mp4::inspect(&path).unwrap();
                assert!(summary.frames >= most && summary.frames.is_multiple_of(60), "{length}: {} quadros", summary.frames);
                most = summary.frames;
                assert!(!summary.fragmented);
                if summary.frames == 120 && !support::without_ffprobe() && length % 4 == 0 {
                    assert_eq!(support::decoded_numbers(&path).len(), 120);
                }
            }
            // Sem nenhum segundo inteiro não há o que salvar, e o arquivo fica como estava.
            Err(error) => {
                assert_eq!(most, 0, "{length}: {error}");
                assert!(fs::read(&path).unwrap() == whole[..length]);
            }
        }
    }
    assert_eq!(most, 120);
}

#[test]
fn death_between_the_index_and_the_header_loses_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let path = interrupted(folder.path());
    let fragmented = fs::read(&path).unwrap();
    repair(&path).unwrap();
    // O índice já no fim, e o cabeçalho ainda sendo a reserva do começo.
    let mut bytes = fs::read(&path).unwrap();
    bytes[..fragmented.len()].copy_from_slice(&fragmented);
    fs::write(&path, bytes).unwrap();
    assert_eq!(mp4::inspect(&path).unwrap().frames, 180);

    assert!(repair(&path).unwrap());
    assert_whole(&path, 180);
}

#[test]
fn a_repair_asked_during_a_recording_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("live.mp4");
    let mut engine = engine(&path);
    record(&mut engine, 2);
    // No Windows a trava também impede a leitura. Lá a prova é só a gravação terminar inteira.
    let before = fs::read(&path).ok();
    assert!(matches!(repair(&path), Err(Error::InUse)));
    assert!(fs::read(&path).ok() == before);

    while engine.snapshot().recording < Some(4 * SECOND) {
        engine.step().unwrap();
    }
    engine.handle(Request::StopRecording).unwrap();
    engine.step().unwrap();
    // Pronto o arquivo, a trava já não existe, mesmo com o motor vivo.
    assert!(!repair(&path).unwrap());
    assert_whole(&path, 240);
}

#[test]
fn a_file_that_is_not_ours_is_never_changed() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("other.mp4");
    let source = ["-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=64x48:rate=30:duration=2", "-c:v", "libx264"];
    support::run("ffmpeg", &[&source[..], &["-movflags", "frag_keyframe+empty_moov", path.to_str().unwrap()]].concat());
    let bytes = fs::read(&path).unwrap();
    assert!(matches!(repair(&path), Err(Error::InvalidFile(_))));
    assert!(fs::read(&path).unwrap() == bytes);
}

/// Disco que enche: escreve só o que cabe, como o de verdade.
struct FullDisk {
    file: File,
    left: usize,
}

impl Write for FullDisk {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let written = self.file.write(&bytes[..bytes.len().min(self.left)])?;
        self.left -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for FullDisk {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl Output for FullDisk {
    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

#[test]
fn a_full_disk_ends_the_recording_with_what_was_already_written() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("full.mp4");
    let open = |path: &Path| Ok(Box::new(FullDisk { file: File::create_new(path)?, left: 700_000 }) as Box<dyn Output>);
    let mut engine = engine(&path).with_storage(Storage { open: Box::new(open), ..Default::default() });
    engine.handle(Request::StartRecording).unwrap();
    let error = (0..600).find_map(|_| engine.step().err()).unwrap();
    assert!(matches!(&error, Error::Io(error) if error.kind() == io::ErrorKind::StorageFull), "{error}");
    assert_eq!(engine.snapshot().recording, None);

    assert_whole(&path, 120);
    // O motor segue vivo depois do erro.
    engine.step().unwrap();
}

/// Falha uma vez, no quadro escolhido.
struct FailingEncoder {
    inner: TestEncoder,
    fail_at: u64,
}

impl Encoder for FailingEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        if index == self.fail_at {
            return Err(Error::Encoder("a placa sumiu".into()));
        }
        self.inner.encode(frame, index, force_key)
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

#[test]
fn an_encoder_that_fails_still_leaves_a_finished_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("encoder.mp4");
    let mut engine = engine_with(Box::new(FailingEncoder { inner: TestEncoder::new(SIZE, 60), fail_at: 150 }), &path);
    engine.handle(Request::StartRecording).unwrap();
    let error = (0..600).find_map(|_| engine.step().err()).unwrap();
    assert!(matches!(error, Error::Encoder(_)), "{error}");
    assert!(engine.step().unwrap().contains(&Event::Notice(Notice::RecordingSaved { path: path.clone() })));
    assert_whole(&path, 150);
}

/// Entrega cada quadro só quando chega o seguinte, como um codificador de verdade.
struct LateEncoder {
    inner: TestEncoder,
    held: Vec<Packet>,
}

impl Encoder for LateEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        let packets = self.inner.encode(frame, index, force_key)?;
        Ok(std::mem::replace(&mut self.held, packets))
    }

    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        Ok(std::mem::take(&mut self.held))
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

#[test]
fn after_a_failure_the_next_recording_starts_clean() {
    let folder = tempfile::tempdir().unwrap();
    let mut names = ["taken.mp4", "next.mp4"].map(|name| folder.path().join(name)).into_iter();
    fs::write(folder.path().join("taken.mp4"), "não toque").unwrap();
    let mut engine = Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, 60)),
        encoder: Box::new(LateEncoder { inner: TestEncoder::new(SIZE, 60), held: Vec::new() }),
        clock: Arc::new(SimClock::default()),
        config: Config::default(),
        new_path: Box::new(move || names.next().unwrap()),
    });
    engine.handle(Request::StartRecording).unwrap();
    assert!((0..5).any(|_| engine.step().is_err()));

    record(&mut engine, 1);
    engine.handle(Request::StopRecording).unwrap();
    let events = engine.step().unwrap();
    let path = folder.path().join("next.mp4");
    assert!(events.contains(&Event::Notice(Notice::RecordingSaved { path: path.clone() })), "{events:?}");
    assert_eq!(boxes(&path), ["ftyp", "mdat", "moov"]);
    assert_eq!(mp4::inspect(&path).unwrap().frames, 60);
}
