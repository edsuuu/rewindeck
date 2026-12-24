//! O que a interface muda com o motor ligado: microfone, volumes e a imagem de agora.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use rewindeck_core::{
    audio::PcmBlock,
    contract::{AudioConfig, Config, Error, Request, SECOND, Tick, Track},
    pacing,
};
use rewindeck_engine::{
    session::{Engine, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, TestEncoder},
    sources::{AudioSource, Clock, PcmEncoder},
};
use tempfile::TempDir;

const SIZE: (u32, u32) = (64, 48);
const FPS: u32 = 60;

/// Microfone que conta quantas vezes foi lido e quantas foi solto.
struct Microphone {
    sound: SimAudio,
    reads: Arc<AtomicU32>,
    closes: Arc<AtomicU32>,
}

impl AudioSource for Microphone {
    fn read(&mut self) -> Result<Option<PcmBlock>, Error> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.sound.read()
    }

    fn close(&mut self) {
        self.closes.fetch_add(1, Ordering::SeqCst);
    }
}

struct Room {
    engine: Engine,
    clock: Arc<SimClock>,
    folder: TempDir,
    reads: Arc<AtomicU32>,
    closes: Arc<AtomicU32>,
}

impl Room {
    fn new() -> Self {
        let clock = Arc::new(SimClock::default());
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("1.mp4");
        let sine = || SimAudio::new(clock.clone(), AudioScript::new(Signal::Sine { hertz: 440.0 }));
        let (reads, closes) = (Arc::default(), Arc::default());
        let microphone = Microphone { sound: sine(), reads: Arc::clone(&reads), closes: Arc::clone(&closes) };
        let engine = Engine::new(Parts {
            source: Box::new(NumberedSource::new(SIZE, FPS)),
            encoder: Box::new(TestEncoder::new(SIZE, FPS)),
            clock: clock.clone(),
            config: Config { fps: FPS, audio: AudioConfig { separate_tracks: true, ..Default::default() }, ..Default::default() },
            new_path: Box::new(move || path.clone()),
        })
        .with_sound(Sound {
            system: Box::new(sine()),
            microphone: Some(Box::new(microphone)),
            new_encoder: Box::new(|track: Track| Ok(Box::new(PcmEncoder::new(track)))),
        })
        .with_storage(support::unsynced());
        Self { engine, clock, folder, reads, closes }
    }

    fn ask(&mut self, request: Request) {
        self.engine.handle(request).unwrap();
    }

    fn run_until(&mut self, at: Tick) {
        while self.clock.now() < at {
            self.engine.step().unwrap();
        }
    }

    /// Volume mais alto de cada segundo da trilha.
    fn loudness(&self, stream: &str) -> Vec<f32> {
        let sound = support::sound(&self.folder.path().join("1.mp4"), stream);
        // As bordas do segundo ficam de fora: a troca acontece ali.
        let peak = |second: &[f32]| second.iter().map(|sample| sample.abs()).fold(0.0, f32::max);
        sound.chunks_exact(48_000).map(|second| peak(&second[12_000..36_000])).collect()
    }
}

#[test]
fn the_microphone_goes_on_and_off_in_the_middle_of_a_recording() {
    if support::without_ffprobe() {
        return;
    }
    let mut room = Room::new();
    room.ask(Request::Mic(false));
    assert_eq!(room.closes.load(Ordering::SeqCst), 1);
    room.ask(Request::StartRecording);
    room.run_until(2 * SECOND);
    assert_eq!(room.reads.load(Ordering::SeqCst), 0, "microfone desligado não é lido");
    room.ask(Request::Mic(true));
    room.run_until(4 * SECOND);
    room.ask(Request::Mic(false));
    assert!(!room.engine.snapshot().config.audio.microphone);
    room.run_until(6 * SECOND);
    room.ask(Request::StopRecording);

    let microphone = room.loudness("a:1");
    let on: Vec<_> = microphone.iter().map(|peak| *peak > 0.4).collect();
    assert_eq!(on[..6], [false, false, true, true, false, false], "{microphone:?}");
    assert!(room.loudness("a:0").iter().all(|peak| *peak > 0.4), "o som do sistema não para");
}

#[test]
fn volumes_change_in_the_middle_of_a_recording() {
    if support::without_ffprobe() {
        return;
    }
    let mut room = Room::new();
    room.ask(Request::StartRecording);
    room.run_until(2 * SECOND);
    let mut config = room.engine.snapshot().config;
    config.audio.system_volume = 0.5;
    config.audio.microphone_volume = 0.0;
    // Só vale para a próxima gravação, e quem cuida disso é quem monta o motor.
    config.fps = 30;
    room.ask(Request::Apply(Box::new(config)));
    assert_eq!(room.engine.snapshot().config.fps, FPS);
    room.run_until(4 * SECOND);
    room.ask(Request::StopRecording);

    let (system, microphone) = (room.loudness("a:0"), room.loudness("a:1"));
    assert!(system[0] > 0.45 && (0.2..0.3).contains(&system[3]), "{system:?}");
    assert!(microphone[0] > 0.4 && microphone[3] == 0.0, "{microphone:?}");
}

/// O limite do filtro fica acima do som do microfone: só ele cala, e só enquanto o filtro está ligado.
#[test]
fn the_voice_filter_changes_in_the_middle_of_a_recording() {
    if support::without_ffprobe() {
        return;
    }
    let mut room = Room::new();
    room.ask(Request::StartRecording);
    for (second, gate) in [(2, true), (4, false)] {
        room.run_until(second * SECOND);
        let mut config = room.engine.snapshot().config;
        config.audio.voice.gate = gate;
        config.audio.voice.gate_db = 0.0;
        room.ask(Request::Apply(Box::new(config)));
    }
    room.run_until(6 * SECOND);
    room.ask(Request::StopRecording);

    let on: Vec<_> = room.loudness("a:1").iter().map(|peak| *peak > 0.4).collect();
    assert_eq!(on[..6], [true, true, false, false, true, true]);
    assert!(room.loudness("a:0").iter().all(|peak| *peak > 0.4), "o som do sistema não passa pelo filtro");
}

#[test]
fn the_current_picture_does_not_need_a_recording() {
    let mut room = Room::new();
    assert!(room.engine.is_idle());
    let picture = room.engine.picture().unwrap().unwrap();
    assert_eq!((picture.width, picture.height), SIZE);
    assert!(room.engine.is_idle());

    room.ask(Request::StartRecording);
    assert!(!room.engine.is_idle());
    room.run_until(SECOND);
    let last = room.engine.snapshot().frames.encoded - 1;
    assert_eq!(room.engine.picture().unwrap().unwrap().at, pacing::tick_of(last, FPS), "é a imagem que acabou de ser gravada");
    room.run_until(2 * SECOND);
    room.ask(Request::StopRecording);
    let closes = room.closes.load(Ordering::SeqCst);
    room.engine.step().unwrap();
    assert!(room.engine.is_idle());
    assert!(room.closes.load(Ordering::SeqCst) > closes, "sem gravação, o microfone fica solto");
    if support::without_ffprobe() {
        return;
    }
    let frames = support::decoded_numbers(&room.folder.path().join("1.mp4"));
    assert_eq!(frames, (0..frames.len() as u32).collect::<Vec<_>>(), "pedir a imagem não tira quadro da gravação");
}

/// Entre uma gravação e outra ninguém filma, e esse tempo não é quadro perdido.
#[test]
fn time_without_recording_is_not_dropped_frames() {
    let mut room = Room::new();
    room.engine.step().unwrap();
    room.clock.sleep_until(5 * SECOND);
    room.ask(Request::StartRecording);
    room.run_until(6 * SECOND);
    assert_eq!(room.engine.snapshot().frames.skipped, 0);
}
