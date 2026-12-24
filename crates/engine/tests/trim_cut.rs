//! Critério 14: o corte começa no quadro-chave, acaba no quadro pedido, não recodifica e não toca no original.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{
    fs,
    path::{Path, PathBuf},
};

use rewindeck_core::{
    contract::{Codec, Error, Notice, Packet, Request, SECOND, Tick, Track},
    pacing,
};
use rewindeck_engine::{
    mp4::{SoundTrack, Writer},
    sim::{NumberedSource, StreamEncoder, TestEncoder},
    sources::{AudioCodec, Encoder, VideoSource},
    trim::trim,
};
use studio::{FPS, Setup, Studio, names};

fn cut(source: &Path, wanted: &Path, from: Tick, to: Tick) -> Result<PathBuf, Error> {
    trim(source, wanted, from, to, &mut || {})
}

fn recorded(seconds: i64) -> (Studio, PathBuf) {
    let mut studio = Studio::new(15);
    studio.ask(Request::StartRecording);
    studio.run_until(seconds * SECOND);
    studio.ask(Request::StopRecording);
    let path = studio.recorded();
    (studio, path)
}

/// Os quadros de `from` a `to` no relógio da sessão, com os mesmos bytes e o som no lugar.
fn assert_cut(studio: &Studio, path: &Path, from: Tick, to: Tick) {
    studio.assert_same_packets(path, from, to);
    if support::without_ffprobe() {
        return;
    }
    let frame = |at: Tick| (at * i64::from(FPS) / SECOND) as u32;
    assert_eq!(support::decoded_numbers(path), (frame(from)..frame(to)).collect::<Vec<_>>());
    support::assert_a_click_every_second(path, from);
    let length: f64 = support::probe(path, "duration").parse().unwrap();
    assert!((length - (to - from) as f64 / SECOND as f64).abs() < 0.001, "{length} s");
    // A lista de edição acaba com a imagem. O ffmpeg toca até o fim do pacote, que tem até 1024 amostras.
    let heard = support::sound(path, "a:0").len() as f64 / 48_000.0;
    assert!((-0.022..0.05).contains(&(length - heard)), "{heard} s de som em {length} s");
}

#[test]
fn a_cut_goes_from_the_key_frame_before_the_start_to_the_frame_asked() {
    let (studio, source) = recorded(10);
    let original = fs::read(&source).unwrap();
    let wanted = studio.video(9);
    assert_eq!(cut(&source, &wanted, 2 * SECOND + SECOND / 2, 6 * SECOND + SECOND / 4).unwrap(), wanted);
    assert_cut(&studio, &wanted, 2 * SECOND, 6 * SECOND + SECOND / 4);

    // O fim depois do fim é o fim. Um nome em uso ganha número.
    let whole = cut(&source, &wanted, 0, 60 * SECOND).unwrap();
    assert_cut(&studio, &whole, 0, 10 * SECOND);
    assert!(fs::read(&source).unwrap() == original, "o original mudou");
    assert_eq!(studio.videos(), ["1.mp4", "9 (2).mp4", "9.mp4"]);
}

#[test]
fn a_saved_replay_and_a_cut_can_be_cut_again() {
    let mut studio = Studio::replaying(15);
    studio.run_until(20 * SECOND);
    let (source, _) = studio.save();
    // O replay salvo começa aos 5 s, no meio de um bloco de som.
    let first = cut(&source, &studio.video(8), 3 * SECOND + SECOND / 5, 9 * SECOND + SECOND / 2).unwrap();
    assert_cut(&studio, &first, 8 * SECOND, 14 * SECOND + SECOND / 2);
    let second = cut(&first, &studio.video(9), 2 * SECOND, 4 * SECOND).unwrap();
    assert_cut(&studio, &second, 10 * SECOND, 12 * SECOND);
}

/// Vídeo com quadros que dependem do anterior e AAC, que precisa do pacote de antes para tocar o primeiro som certo.
#[test]
fn real_video_and_sound_decode_to_the_same_images_and_samples() {
    if support::without_ffprobe() {
        return;
    }
    let size = (320, 192);
    let stream = support::encoded_stream(Codec::H264, size, FPS, 22);
    let mut studio = Setup {
        source: Box::new(NumberedSource::new(size, FPS)),
        encoder: Box::new(StreamEncoder::new(Codec::H264, size, FPS, &stream).unwrap()),
        new_audio_encoder: support::aac::encoder(support::aac::SINE, 23),
        ..Setup::new(15)
    }
    .build();
    studio.ask(Request::ReplayOn);
    studio.ask(Request::StartRecording);
    studio.run_until(20 * SECOND + SECOND / 2);
    studio.ask(Request::SaveReplay);
    studio.ask(Request::StopRecording);
    let (replay, whole) = (studio.saved().0, studio.recorded());
    let trimmed = cut(&whole, &studio.video(9), 7 * SECOND + SECOND / 3, 11 * SECOND + SECOND / 4).unwrap();
    let (images, sound) = (support::frame_hashes(&whole), support::sound(&whole, "a:0"));

    for (path, from, to) in [(replay, 5 * SECOND, 20 * SECOND + SECOND / 2), (trimmed, 7 * SECOND, 11 * SECOND + SECOND / 4)] {
        let position = |at: Tick, rate: i64| (at * rate / SECOND) as usize;
        let expected = &images[position(from, FPS.into())..position(to, FPS.into())];
        assert!(support::frame_hashes(&path) == expected, "{}", path.display());
        let heard = support::sound(&path, "a:0");
        let missing = position(to - from, 48_000) as i64 - heard.len() as i64;
        assert!((-1_024..=3 * 1_024).contains(&missing), "faltam {missing} amostras no fim");
        let error = heard.iter().zip(&sound[position(from, 48_000)..]).map(|(ours, theirs)| (ours - theirs).abs()).fold(0.0, f32::max);
        assert!(error < 0.001, "{}: o som difere em {error}", path.display());
    }
}

#[test]
fn what_cannot_be_cut_is_refused_and_leaves_nothing() {
    let (mut studio, source) = recorded(4);
    let wanted = studio.video(9);
    let refused = |source: &Path, from: Tick, to: Tick| cut(source, &wanted, from, to).unwrap_err().to_string();
    assert_eq!(refused(&source, 2 * SECOND, 2 * SECOND), "arquivo inválido: o corte precisa acabar depois de começar");
    assert_eq!(refused(&source, 4 * SECOND, 5 * SECOND), "arquivo inválido: o corte começa depois do fim do vídeo");
    let other = studio.folder.path().join("texto.mp4");
    fs::write(&other, "isto não é um vídeo").unwrap();
    assert!(refused(&other, 0, SECOND).starts_with("arquivo inválido"));

    // No Windows a trava responde antes, com o erro do sistema.
    studio.ask(Request::StartRecording);
    studio.run_until(studio.clock.now() + 3 * SECOND);
    let unfinished = refused(&studio.video(2), 0, SECOND);
    assert!(cfg!(windows) || unfinished == "arquivo inválido: a gravação deste vídeo não terminou", "{unfinished}");
    assert_eq!(names(&studio.folder.path().join("videos")), ["1.mp4", "2.mp4"]);

    if support::without_ffprobe() {
        return;
    }
    let reordered = studio.folder.path().join("reordenado.mp4");
    let input = ["-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=64x64:rate=30:duration=2,format=yuv420p"];
    support::run("ffmpeg", &[&input[..], &["-c:v", "libx264", "-bf", "2", reordered.to_str().unwrap()]].concat());
    assert_eq!(refused(&reordered, 0, SECOND), "arquivo inválido: só dá para cortar vídeos gravados pelo Rewindeck");
}

#[test]
fn the_engine_cuts_while_it_records() {
    let (mut studio, source) = recorded(5);
    studio.ask(Request::StartRecording);
    studio.run_until(8 * SECOND);
    studio.ask(Request::Trim { source: source.clone(), from: SECOND, to: 3 * SECOND });
    let trimmed = studio.recorded();
    assert_eq!(trimmed, studio.video(3));
    assert_cut(&studio, &trimmed, SECOND, 3 * SECOND);

    // Um corte recusado conta o motivo e não mexe com a gravação.
    studio.ask(Request::Trim { source, from: SECOND, to: 0 });
    let error = loop {
        if let Err(error) = studio.try_step() {
            break error;
        }
    };
    assert_eq!(error.to_string(), "arquivo inválido: o corte precisa acabar depois de começar");
    assert!(studio.engine.snapshot().recording.is_some());
    studio.ask(Request::Quit);
    assert_eq!(studio.videos(), ["1.mp4", "2.mp4", "3.mp4"]);
    assert_eq!(studio.notices, [Notice::RecordingStarted, Notice::RecordingStarted]);
}

/// Nenhuma gravação nossa começa com som atrasado, mas o formato permite, e o corte não pode adiantá-lo.
#[test]
fn sound_that_starts_late_stays_late() {
    let folder = tempfile::tempdir().unwrap();
    let [source, wanted] = ["source.mp4", "cut.mp4"].map(|name| folder.path().join(name));
    let mut encoder = TestEncoder::new(studio::SIZE, FPS);
    let mut frames = NumberedSource::new(studio::SIZE, FPS);
    let mut picture = |index: u64| {
        let frame = frames.latest(pacing::tick_of(index, FPS)).unwrap().unwrap();
        encoder.encode(&frame, index, index.is_multiple_of(60)).unwrap().remove(0)
    };
    let first = picture(0);
    let sound = SoundTrack { track: Track::System, codec: AudioCodec::Pcm, delay: 0 };
    let video = TestEncoder::new(studio::SIZE, FPS).codec();
    let mut writer = Writer::new(Box::new(fs::File::create_new(&source).unwrap()), &video, FPS, &[sound], 0).unwrap();
    writer.push(&first).unwrap();
    // O som só começa em 1,5 s, com uma amostra alta.
    let mut click = [0; 48_000];
    click[..4].fill(0x7F);
    writer.push(&Packet { track: Track::System, pts: SECOND * 3 / 2, duration: SECOND / 4, key: true, data: click.to_vec() }).unwrap();
    (1..120).for_each(|index| writer.push(&picture(index)).unwrap());
    writer.finish(2 * SECOND).unwrap();
    drop(writer);

    cut(&source, &wanted, SECOND, 2 * SECOND).unwrap();
    if !support::without_ffprobe() {
        assert_eq!(support::times(&wanted, "a:0")[0], 0.5);
    }
}
