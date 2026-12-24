//! O trecho com a imagem refeita: começa no quadro pedido, mesmo fora do quadro-chave, e o som copiado continua no lugar.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{
    fs,
    path::{Path, PathBuf},
};

use rewindeck_core::{
    contract::{Error, Packet, Request, SECOND, Tick},
    pacing,
};
use rewindeck_engine::{
    excerpt::{Excerpt, Rewrite},
    sim::{NumberedSource, TestEncoder},
    sources::{Encoder, VideoSource},
};
use studio::{FPS, SIZE, Setup, Studio, names};

fn recorded(studio: &mut Studio, seconds: i64) -> PathBuf {
    studio.ask(Request::StartRecording);
    studio.run_until(seconds * SECOND);
    studio.ask(Request::StopRecording);
    studio.recorded()
}

/// Codifica de novo os quadros do trecho, com o número que cada um tinha.
fn rewrite(excerpt: &Excerpt, wanted: &Path) -> Rewrite {
    let (mut encoder, mut source) = (TestEncoder::new(SIZE, FPS), NumberedSource::new(SIZE, FPS));
    let mut rewrite = excerpt.rewrite(wanted, &encoder.codec()).unwrap();
    let pictures = excerpt.pictures();
    for (index, picture) in (0..).zip(&pictures) {
        let frame = source.latest(picture.start).unwrap().unwrap();
        let packet = encoder.encode(&frame, index, index.is_multiple_of(60)).unwrap().remove(0);
        rewrite.push(&Packet { pts: picture.start - pictures[0].start, ..packet }).unwrap();
    }
    rewrite
}

#[test]
fn the_new_file_starts_on_the_frame_asked_with_the_sound_of_that_moment() {
    let mut studio = Studio::new(15);
    let source = recorded(&mut studio, 6);
    let original = fs::read(&source).unwrap();
    // Do meio do quadro 96, que começa em 1,6 s exatos, até o fim do 262.
    let (from, to) = (pacing::tick_of(96, FPS), pacing::tick_of(263, FPS));
    let excerpt = Excerpt::open(&source, from + 50_000, to, true).unwrap();
    assert!(!excerpt.starts_on_key() && excerpt.fps() == FPS && excerpt.size() == SIZE);
    assert_eq!((excerpt.key_at(), excerpt.pictures().len()), (SECOND, 167));

    let path = rewrite(&excerpt, &studio.video(9)).finish().unwrap();
    assert_eq!(path, studio.video(9));
    assert!(fs::read(&source).unwrap() == original, "o original mudou");
    if support::without_ffprobe() {
        return;
    }
    assert_eq!(support::decoded_numbers(&path), (96..263).collect::<Vec<_>>());
    support::assert_a_click_every_second(&path, from);
    let length: f64 = support::probe(&path, "duration").parse().unwrap();
    assert!((length - (to - from) as f64 / SECOND as f64).abs() < 0.001, "{length} s");
}

/// O AAC precisa do pacote de antes, que vai junto e não toca.
#[test]
fn compressed_sound_is_the_same_from_the_first_sample() {
    if support::without_ffprobe() {
        return;
    }
    let mut studio = Setup { new_audio_encoder: support::aac::encoder(support::aac::SINE, 8), ..Setup::new(15) }.build();
    let source = recorded(&mut studio, 6);
    let from = pacing::tick_of(97, FPS);
    let excerpt = Excerpt::open(&source, from, 5 * SECOND, true).unwrap();
    let path = rewrite(&excerpt, &studio.video(9)).finish().unwrap();
    let (heard, whole) = (support::sound(&path, "a:0"), support::sound(&source, "a:0"));
    let position = |at: Tick| (at * 48_000 / SECOND) as usize;
    let missing = position(5 * SECOND - from) as i64 - heard.len() as i64;
    assert!((-1_024..=1_024).contains(&missing), "faltam {missing} amostras no fim");
    let error = heard.iter().zip(&whole[position(from)..]).map(|(ours, theirs)| (ours - theirs).abs()).fold(0.0, f32::max);
    assert!(error < 0.001, "o som difere em {error}");
}

#[test]
fn giving_up_leaves_nothing_and_the_sound_can_stay_out() {
    let mut studio = Studio::new(15);
    let source = recorded(&mut studio, 3);
    let folder = studio.folder.path().join("videos");
    let excerpt = Excerpt::open(&source, SECOND / 2, 2 * SECOND, false).unwrap();
    let unfinished = rewrite(&excerpt, &studio.video(9));
    assert_eq!(names(&folder), ["1.mp4", "9.mp4.partial"]);
    drop(unfinished);
    assert_eq!(names(&folder), ["1.mp4"]);

    let copied = Excerpt::open(&source, 0, 2 * SECOND, false).unwrap().copy(&studio.video(9), &mut |_| Ok(())).unwrap();
    for path in [copied, rewrite(&excerpt, &studio.video(9)).finish().unwrap()] {
        assert_eq!(rewindeck_engine::mp4::inspect(&path).unwrap().tracks.len(), 1);
    }
    let stopped = Excerpt::open(&source, 0, 2 * SECOND, true).unwrap().copy(&studio.video(9), &mut |_| Err(Error::Cancelled));
    assert!(matches!(stopped, Err(Error::Cancelled)));
    assert_eq!(names(&folder), ["1.mp4", "9 (2).mp4", "9.mp4"]);
}
