//! Critério 6: H.264, HEVC e AV1 com AAC, empacotados por nós a partir de fluxos do ffmpeg.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{path::Path, sync::Arc};

use rewindeck_core::contract::{AudioConfig, Codec, Config, Request, SECOND};
use rewindeck_engine::{
    mp4,
    session::{Engine, NewAudioEncoder, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, StreamEncoder},
};
use support::aac::{self, CLICKS, SINE};

const SIZE: (u32, u32) = (320, 192);
const FPS: u32 = 60;
const SECONDS: u32 = 3;

fn pack(codec: Codec, stream: &[u8], new_encoder: NewAudioEncoder, sound_tracks: usize, stop: bool, path: &Path) {
    let clock = Arc::new(SimClock::default());
    let device = || Box::new(SimAudio::new(clock.clone(), AudioScript::new(Signal::Sine { hertz: 440.0 })));
    let microphone = (sound_tracks == 2).then(|| device() as Box<_>);
    let sound = Sound { system: device(), microphone, new_encoder };
    let output = path.to_owned();
    let mut engine = Engine::new(Parts {
        source: Box::new(NumberedSource::new(SIZE, FPS)),
        encoder: Box::new(StreamEncoder::new(codec, SIZE, FPS, stream).unwrap()),
        clock,
        config: Config { fps: FPS, codec, audio: AudioConfig { separate_tracks: true, ..Default::default() }, ..Default::default() },
        new_path: Box::new(move || output.clone()),
    })
    .with_sound(sound);
    engine.handle(Request::StartRecording).unwrap();
    while engine.snapshot().recording < Some(i64::from(SECONDS) * SECOND) {
        engine.step().unwrap();
    }
    if stop {
        engine.handle(Request::StopRecording).unwrap();
        engine.step().unwrap();
    }
}

fn sine() -> NewAudioEncoder {
    aac::encoder(SINE, SECONDS + 1)
}

fn listed(path: &Path, streams: &str, entries: &str) -> Vec<String> {
    let entries = format!("stream={entries}");
    let arguments = ["-v", "error", "-select_streams", streams, "-show_entries", &entries, "-of", "csv=p=0", path.to_str().unwrap()];
    let listed = String::from_utf8(support::run("ffprobe", &arguments)).unwrap();
    listed.lines().map(|line| line.trim_end_matches(',').to_owned()).collect()
}

#[test]
fn every_codec_opens_with_the_right_facts_and_the_same_images() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    for (codec, name, profile) in
        [(Codec::H264, "h264", "Constrained Baseline"), (Codec::Hevc, "hevc", "Main"), (Codec::Av1, "av1", "Main")]
    {
        let stream = support::encoded_stream(codec, SIZE, FPS, SECONDS);
        let original = folder.path().join(format!("original.{name}"));
        std::fs::write(&original, &stream).unwrap();
        let hashes = support::frame_hashes(&original);
        assert_eq!(hashes.len(), (SECONDS * FPS) as usize);
        for sound_tracks in [1, 2] {
            let path = folder.path().join(format!("{name}-{sound_tracks}.mp4"));
            pack(codec, &stream, sine(), sound_tracks, true, &path);

            let facts = support::probe(&path, "codec_name,width,height,r_frame_rate,duration,nb_read_packets");
            assert_eq!(facts, format!("{name},320,192,60/1,3.000000,180"));
            assert_eq!(support::probe(&path, "profile"), profile);
            assert_eq!(support::key_frames(&path), [0, 60, 120], "{name}");
            assert_eq!(support::frame_hashes(&path), hashes, "{name}");

            let sound = listed(&path, "a", "codec_name,profile,sample_rate,channels,duration");
            assert_eq!(sound, vec!["aac,LC,48000,2,3.000000"; sound_tracks], "{name}");
            // Sem o atraso do codificador, o som começa junto com a imagem e acaba com ela.
            let samples = support::sound(&path, "a:0");
            assert!((samples.len() as i64 - 144_000).abs() <= 1_024, "{name}: {} amostras", samples.len());
            assert!(samples[..960].iter().any(|sample| sample.abs() > 0.05), "{name}: o som começa atrasado");
        }
    }
}

/// O atraso do codificador fica fora do que toca, amostra por amostra, e o som não vai se afastando.
#[test]
fn the_mp4_plays_a_click_on_the_first_sample_at_zero() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let stream = support::encoded_stream(Codec::H264, SIZE, FPS, SECONDS);
    // O atraso acaba na borda de um pacote, no meio, e a uma amostra das duas pontas.
    for silence in [0, 1, 1_024, 1_088, 2_047] {
        let path = folder.path().join(format!("clicks-{silence}.mp4"));
        pack(Codec::H264, &stream, aac::delayed(CLICKS, SECONDS + 1, silence), 1, true, &path);
        assert_eq!(listed(&path, "a", "duration"), ["3.000000"], "atraso com {silence} a mais");
        let samples = support::sound(&path, "a:0");
        let loud = |from: usize| samples[from..].iter().position(|sample| sample.abs() > 0.45).map(|at| from + at);
        // O AAC borra a borda do estalo.
        for (from, click) in [(0, 0_usize), (24_000, 48_000), (72_000, 96_000)] {
            let heard = loud(from).unwrap();
            assert!(heard.abs_diff(click) <= 4, "atraso com {silence} a mais: estalo em {heard} e não em {click}");
        }
    }
}

#[test]
fn the_fragmented_form_says_the_same_as_the_finished_one() {
    if support::without_ffprobe() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        let stream = support::encoded_stream(codec, SIZE, FPS, SECONDS);
        let [finished, interrupted] = ["finished", "interrupted"].map(|name| folder.path().join(format!("{codec:?}-{name}.mp4")));
        pack(codec, &stream, sine(), 2, true, &finished);
        pack(codec, &stream, sine(), 2, false, &interrupted);

        // O último segundo ainda estava na memória quando o processo morreu.
        let hashes = support::frame_hashes(&finished);
        assert_eq!(support::frame_hashes(&interrupted), hashes[..120], "{codec:?}");
        assert!(support::times(&finished, "v").starts_with(&support::times(&interrupted, "v")));

        let [finished, interrupted] = [finished, interrupted].map(|path| mp4::inspect(&path).unwrap());
        assert!(interrupted.fragmented && !finished.fragmented);
        assert_eq!((finished.tracks.len(), interrupted.tracks.len()), (3, 3));
        for (finished, interrupted) in finished.tracks.iter().zip(&interrupted.tracks) {
            assert_eq!((finished.id, finished.timescale), (interrupted.id, interrupted.timescale));
            let timing = |samples: &[mp4::Sample]| samples.iter().map(|sample| (sample.start, sample.size, sample.key)).collect::<Vec<_>>();
            let first = timing(&finished.samples)[0].0;
            let expected: Vec<_> = timing(&interrupted.samples).iter().map(|(start, size, key)| (start - first, *size, *key)).collect();
            assert!(!expected.is_empty() && timing(&finished.samples).starts_with(&expected), "{codec:?}");
        }
    }
}
