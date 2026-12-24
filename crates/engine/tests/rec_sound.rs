//! Critério 3: o som não se afasta da imagem, não estala e não some, com dispositivo adiantado, atrasado, mudo ou trocado.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{f64::consts::TAU, path::Path, sync::Arc};

use rewindeck_core::contract::{AudioConfig, Config, Request, SECOND, Tick, Track};
use rewindeck_engine::{
    session::{Engine, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, TestEncoder},
    sources::{AudioSource, PcmEncoder},
};

const SIZE: (u32, u32) = (64, 48);
const FPS: u32 = 60;
const RATE: f64 = 48_000.0;

fn record(system: AudioScript, microphone: Option<AudioScript>, separate_tracks: bool, seconds: i64, path: &Path) {
    let clock = Arc::new(SimClock::default());
    let device = |script| -> Box<dyn AudioSource> { Box::new(SimAudio::new(clock.clone(), script)) };
    let sound = Sound {
        system: device(system),
        microphone: microphone.map(device),
        new_encoder: Box::new(|track: Track| Ok(Box::new(PcmEncoder::new(track)))),
    };
    let output = path.to_owned();
    let mut engine = Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, FPS)),
        encoder: Box::new(TestEncoder::new(SIZE, FPS)),
        clock,
        config: Config { fps: FPS, audio: AudioConfig { separate_tracks, ..Default::default() }, ..Default::default() },
        new_path: Box::new(move || output.clone()),
    })
    .with_sound(sound)
    .with_storage(support::unsynced());
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(seconds * SECOND) {
        engine.step().unwrap();
    }
    engine.handle(Request::StopRecording).unwrap();
    engine.step().unwrap();
}

/// Começo de cada estalo, em segundos do arquivo.
fn clicks(path: &Path) -> Vec<f64> {
    let first = support::times(path, "a:0")[0];
    let samples = support::sound(path, "a:0");
    let mut quiet = usize::MAX / 2;
    let mut clicks = Vec::new();
    for (position, sample) in samples.iter().enumerate() {
        if sample.abs() < 0.4 {
            quiet += 1;
            continue;
        }
        if quiet > 480 {
            clicks.push(first + position as f64 / RATE);
        }
        quiet = 0;
    }
    clicks
}

/// O estalo de cada múltiplo de `every` toca junto com o quadro marcado daquele instante, a menos de 10 ms.
fn assert_in_sync(path: &Path, seconds: i64, every: i64, silent: impl Fn(Tick) -> bool) {
    let numbers = support::decoded_numbers(path);
    let times = support::times(path, "v");
    assert_eq!(numbers, (0..(seconds * i64::from(FPS)) as u32).collect::<Vec<_>>());
    let clicks = clicks(path);
    let expected: Vec<_> = (0..seconds).step_by(every as usize).filter(|second| !silent(second * SECOND)).collect();
    assert_eq!(clicks.len(), expected.len(), "{clicks:?}");
    for (click, second) in clicks.iter().zip(expected) {
        let marked = times[(second * i64::from(FPS)) as usize];
        assert!((click - marked).abs() <= 0.010, "aos {second} s: estalo em {click:.4}, quadro em {marked:.4}");
    }
}

fn largest_jump(samples: &[f32]) -> f64 {
    samples.windows(2).map(|pair| f64::from((pair[1] - pair[0]).abs())).fold(0.0, f64::max)
}

#[test]
fn clicks_and_marked_frames_stay_together() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sync.mp4");
    let silence = 10 * SECOND + SECOND / 2..15 * SECOND + SECOND / 2;
    let mut script = AudioScript::new(Signal::Clicks { every: SECOND });
    script.drift = 0.001;
    script.silences = vec![silence.clone()];
    script.swap = Some((20 * SECOND + SECOND / 2, -0.001));
    record(script, None, false, 30, &path);
    assert_in_sync(&path, 30, 1, |at| silence.contains(&at));
    let length: f64 = support::probe(&path, "duration").parse().unwrap();
    assert!((length - 30.0).abs() < 1.0 / f64::from(FPS));
}

#[test]
#[ignore = "30 minutos simulados: roda na prova"]
fn thirty_minutes_later_they_are_still_together() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("long.mp4");
    let minute = 60 * SECOND;
    let silence = 7 * minute + SECOND / 2..7 * minute + 20 * SECOND + SECOND / 2;
    let mut script = AudioScript::new(Signal::Clicks { every: 5 * SECOND });
    script.drift = 0.001;
    script.silences = vec![silence.clone()];
    script.swap = Some((15 * minute + SECOND / 2, 0.001));
    record(script, None, false, 30 * 60, &path);
    assert_in_sync(&path, 30 * 60, 5, |at| silence.contains(&at));
}

#[test]
fn a_continuous_sine_never_clicks_in_the_file() {
    if support::without_ffprobe() {
        return;
    }
    let hertz = 440.0;
    let own_jump = 0.5 * TAU * hertz / RATE;
    for drift in [0.001, -0.001] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sine.mp4");
        let script = AudioScript { drift, ..AudioScript::new(Signal::Sine { hertz }) };
        record(script, None, false, 120, &path);
        let samples = support::sound(&path, "a:0");
        assert!((samples.len() as f64 / RATE - 120.0).abs() < 0.02, "{drift}: {} amostras", samples.len());
        assert!(largest_jump(&samples) <= own_jump * 1.01, "{drift}: salto de {} contra {own_jump}", largest_jump(&samples));
        // Sem salto porque há som, e não porque sumiu.
        assert!(samples.chunks(480).all(|part| part.iter().any(|sample| sample.abs() > 0.4)), "{drift}: buraco no som");
    }
}

#[test]
fn system_and_microphone_can_be_two_tracks_or_one() {
    if support::without_ffprobe() {
        return;
    }
    for (separate, streams) in [(true, 2), (false, 1)] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("tracks.mp4");
        let system = AudioScript::new(Signal::Sine { hertz: 440.0 });
        let microphone = AudioScript { drift: 0.001, ..AudioScript::new(Signal::Clicks { every: SECOND }) };
        record(system, Some(microphone), separate, 5, &path);
        let arguments = ["-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_name,channels,duration", "-of", "csv=p=0"];
        let listed = support::run("ffprobe", &[&arguments[..], &[path.to_str().unwrap()]].concat());
        let listed = String::from_utf8(listed).unwrap();
        assert_eq!(listed.lines().count(), streams, "{listed}");
        assert!(listed.lines().all(|line| line.starts_with("pcm_s16le,2,5.0") || line.starts_with("pcm_s16le,2,4.99")), "{listed}");
        let loud = |stream| support::sound(&path, stream).iter().filter(|sample| sample.abs() > 0.4).count();
        if separate {
            assert!(loud("a:0") > 50_000);
            assert!((200..300).contains(&loud("a:1")), "{}", loud("a:1"));
        }
    }
}
