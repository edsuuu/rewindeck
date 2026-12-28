//! Critérios 7 a 11: o replay salvo tem a duração pedida, os mesmos pacotes do codificador e não para nada para ser escrito.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    sync::{Arc, Mutex, atomic::Ordering},
};

use rewindeck_core::contract::{Notice, Request, SECOND, Tick};
use rewindeck_engine::{disk::Storage, sources::Output};
use studio::{FPS, Setup, Studio, names};

fn duration(path: &Path) -> f64 {
    support::probe(path, "duration").parse().unwrap()
}

/// Salva aos `at` e confere tudo que dá para conferir de fora: duração, quadro-chave, numeração e som.
fn assert_saved(studio: &mut Studio, at: Tick, expected_start: Tick) {
    studio.run_until(at);
    let (path, length) = studio.save();
    assert_eq!(length, at - expected_start);
    studio.assert_same_packets(&path, expected_start, at);
    if support::without_ffprobe() {
        return;
    }
    assert!((duration(&path) - length as f64 / SECOND as f64).abs() < 0.001, "{} s", duration(&path));
    assert_eq!(support::key_frames(&path)[0], 0);
    let first = (expected_start / SECOND) as u32 * FPS;
    let frames = (length * i64::from(FPS) / SECOND) as u32;
    assert_eq!(support::decoded_numbers(&path), (first..first + frames).collect::<Vec<_>>());
    support::assert_a_click_every_second(&path, expected_start);
}

#[test]
fn fifteen_seconds_are_saved_from_the_key_frame_before_them() {
    let mut studio = Studio::replaying(15);
    assert_saved(&mut studio, 40 * SECOND + SECOND / 2, 25 * SECOND);
    assert_saved(&mut studio, 61 * SECOND, 46 * SECOND);
}

#[test]
fn before_that_everything_is_saved() {
    let mut studio = Studio::replaying(15);
    assert_eq!(studio.engine.snapshot().replay, Some(0));
    assert_saved(&mut studio, 7 * SECOND + SECOND / 4, 0);
    studio.run_until(30 * SECOND);
    assert_eq!(studio.engine.snapshot().replay, Some(15 * SECOND));
}

#[test]
#[ignore = "sete minutos simulados: roda na prova"]
fn five_minutes_are_saved_the_same_way() {
    let mut studio = Studio::replaying(300);
    assert_saved(&mut studio, 400 * SECOND + SECOND / 2, 100 * SECOND);
}

#[test]
#[ignore = "trinta e dois minutos simulados: roda na prova"]
fn thirty_minutes_are_saved_the_same_way() {
    let mut studio = Studio::replaying(1_800);
    assert_saved(&mut studio, 1_000 * SECOND, 0);
    // O que o primeiro levou não vem de novo.
    assert_saved(&mut studio, 1_900 * SECOND + SECOND / 2, 1_000 * SECOND);
}

/// Mede a pasta de temporários a cada segundo. O teto sai do tamanho dos pacotes dos últimos N + 9 s, vídeo e som.
fn assert_ceiling(window: u32, seconds: i64) {
    let sound = 48_000 * 4;
    let mut studio = Studio::replaying(window);
    let mut fullest = 0;
    for second in 1..=seconds {
        studio.run_until(second * SECOND);
        let since = (second - i64::from(window) - 9) * SECOND;
        let packets: u64 = {
            let mut seen = studio.seen.lock().unwrap();
            let old = seen.partition_point(|packet| packet.pts < since);
            seen.drain(..old);
            seen.iter().map(|packet| packet.size).sum()
        };
        let covered = (i64::from(window) + 9).min(second) as u64;
        let on_disk = studio.on_disk();
        assert!(on_disk <= packets + covered * sound + 1_000_000, "aos {second} s: {on_disk} bytes para {packets} de vídeo");
        fullest = fullest.max(on_disk);
        // Também não pode apagar cedo demais.
        let needed = i64::from(window).min(second - 1) as u64 * sound;
        assert!(on_disk >= needed, "aos {second} s: {on_disk} bytes, e só o som pede {needed}");
    }
    assert!(fullest > 0);
    studio.ask(Request::ReplayOff);
    studio.step();
    assert_eq!(names(&studio.temporary()), [""; 0]);
}

#[test]
fn the_temporary_files_stay_under_the_ceiling() {
    assert_ceiling(15, 120);
}

#[test]
#[ignore = "duas horas simuladas: roda na prova"]
fn the_ceiling_holds_for_two_hours_with_five_minutes() {
    assert_ceiling(300, 7_200);
}

#[test]
#[ignore = "uma hora simulada: roda na prova"]
fn the_ceiling_holds_for_an_hour_with_thirty_minutes() {
    assert_ceiling(1_800, 3_600);
}

/// Um arquivo que só escreve quando deixam.
struct Gated {
    file: File,
    gate: Arc<Mutex<()>>,
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        drop(self.gate.lock().unwrap());
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Gated {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl Output for Gated {
    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

/// Os vídeos salvos esperam a trava devolvida. Os trechos do replay, não.
fn gated(seconds: u32) -> (Studio, Arc<Mutex<()>>) {
    let gate = Arc::new(Mutex::new(()));
    let shared = gate.clone();
    let open = move |path: &Path| Ok(Box::new(Gated { file: File::create_new(path)?, gate: shared.clone() }) as Box<dyn Output>);
    let storage = Storage { open: Box::new(open), ..Default::default() };
    let mut studio = Setup { storage, ..Setup::new(seconds) }.build();
    studio.ask(Request::ReplayOn);
    (studio, gate)
}

#[test]
fn two_saves_ten_seconds_apart_have_no_hole_between_them() {
    let (mut studio, gate) = gated(15);
    studio.run_until(20 * SECOND);
    let closed = gate.lock().unwrap();
    studio.ask(Request::SaveReplay);
    // O primeiro arquivo está parado no meio, e o replay segue.
    studio.run_until(30 * SECOND);
    studio.ask(Request::SaveReplay);
    studio.step();
    assert_eq!(studio.videos(), ["1.mp4.partial", "2.mp4.partial"]);
    // Quem pediu já sabe, com os dois arquivos ainda parados.
    assert_eq!(studio.notices, [Notice::ReplayOn, Notice::ReplaySaving, Notice::ReplaySaving]);
    drop(closed);

    let (first, second) = (studio.saved(), studio.saved());
    assert_eq!((first, second), ((studio.video(1), 15 * SECOND), (studio.video(2), 10 * SECOND)));
    studio.assert_same_packets(&studio.video(1), 5 * SECOND, 20 * SECOND);
    studio.assert_same_packets(&studio.video(2), 20 * SECOND, 30 * SECOND);
    assert_eq!(studio.videos(), ["1.mp4", "2.mp4"]);
    if !support::without_ffprobe() {
        assert_eq!(support::decoded_numbers(&studio.video(2)), (1_200..1_800).collect::<Vec<_>>());
    }
}

#[test]
fn a_second_press_right_after_a_save_makes_no_other_file() {
    let mut studio = Studio::replaying(15);
    studio.run_until(10 * SECOND);
    studio.save();
    studio.ask(Request::SaveReplay);
    studio.run_until(12 * SECOND);
    assert_eq!(studio.videos(), ["1.mp4"]);
}

#[test]
fn the_counter_starts_again_after_a_save() {
    let (mut studio, gate) = gated(15);
    studio.run_until(20 * SECOND);
    assert_eq!(studio.engine.snapshot().replay, Some(15 * SECOND));
    let closed = gate.lock().unwrap();
    studio.ask(Request::SaveReplay);
    studio.run_until(21 * SECOND);
    assert!(studio.engine.snapshot().replay <= Some(SECOND), "não espera a cópia: {:?}", studio.engine.snapshot().replay);
    drop(closed);
    studio.run_until(40 * SECOND);
    assert_eq!(studio.engine.snapshot().replay, Some(15 * SECOND));
}

/// O segundo arquivo não dá para escrever, e o terceiro leva o que ele levaria.
#[test]
fn a_save_that_fails_gives_its_minutes_back() {
    struct Full(File);
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
    impl Seek for Full {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }
    impl Output for Full {
        fn sync(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut first = true;
    let open = move |path: &Path| {
        let file = File::create_new(path)?;
        Ok(if std::mem::take(&mut first) { Box::new(Full(file)) as Box<dyn Output> } else { Box::new(file) })
    };
    let storage = Storage { open: Box::new(open), ..support::unsynced() };
    let mut studio = Setup { storage, ..Setup::new(15) }.build();
    studio.ask(Request::ReplayOn);
    studio.run_until(10 * SECOND);
    studio.ask(Request::SaveReplay);
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while studio.try_step().is_ok() {
        assert!(std::time::Instant::now() < limit, "a falha não chegou");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    studio.step();
    assert!(studio.engine.snapshot().replay >= Some(10 * SECOND));
    let (_, length) = studio.save();
    assert!(length >= 10 * SECOND, "{length}");
}

#[test]
fn a_save_in_progress_keeps_only_its_own_segments() {
    let (mut studio, gate) = gated(15);
    studio.run_until(20 * SECOND);
    let closed = gate.lock().unwrap();
    studio.ask(Request::SaveReplay);
    studio.run_until(60 * SECOND);
    let segments = |studio: &Studio| {
        let [folder] = &names(&studio.temporary())[..] else { panic!("uma pasta por replay") };
        names(&studio.temporary().join(folder))
    };
    // Dos 5 aos 20 s para o salvamento, e dos 40 s em diante para o anel.
    let kept: Vec<_> = [1, 2, 3, 4, 10, 11, 12, 13, 14].map(|number| format!("seg-{number:06}.bin")).to_vec();
    assert_eq!(segments(&studio), [&["lock".to_owned()][..], &kept].concat());
    drop(closed);
    let (path, _) = studio.saved();
    studio.assert_same_packets(&path, 5 * SECOND, 20 * SECOND);
    assert!(segments(&studio).len() <= 7, "{:?}", segments(&studio));
}

#[test]
fn turning_the_replay_off_does_not_lose_a_save_in_progress() {
    let (mut studio, gate) = gated(15);
    studio.run_until(10 * SECOND);
    let closed = gate.lock().unwrap();
    studio.ask(Request::SaveReplay);
    studio.ask(Request::ReplayOff);
    studio.ask(Request::ReplayOn);
    studio.run_until(12 * SECOND);
    drop(closed);
    // Sair espera o arquivo.
    studio.ask(Request::Quit);
    studio.assert_same_packets(&studio.video(1), 0, 10 * SECOND);
    assert_eq!(studio.videos(), ["1.mp4"]);
    assert_eq!(names(&studio.temporary()), [""; 0]);
}

#[test]
fn without_space_nothing_is_turned_on_or_written() {
    let mut studio = Studio::new(300);
    // 309 s a 50 Mbps, mais 1 MB.
    let needed = 1_932_250_000;
    studio.free.store(needed - 1, Ordering::SeqCst);
    studio.ask(Request::ReplayOn);
    studio.step();
    assert_eq!(studio.notices, [Notice::NoSpace { needed, free: needed - 1 }]);
    assert_eq!(studio.engine.snapshot().replay, None);
    assert_eq!(names(&studio.temporary()), [""; 0]);

    studio.notices.clear();
    studio.free.store(needed, Ordering::SeqCst);
    studio.ask(Request::ReplayOn);
    studio.run_until(10 * SECOND);
    assert_eq!(studio.notices, [Notice::ReplayOn]);
    studio.notices.clear();

    studio.free.store(100_000, Ordering::SeqCst);
    studio.ask(Request::SaveReplay);
    studio.step();
    let [Notice::ReplaySaving, Notice::NoSpace { needed, free: 100_000 }] = studio.notices[..] else { panic!("{:?}", studio.notices) };
    assert_eq!(studio.videos(), [""; 0]);
    // Falta de espaço para um vídeo não desliga o replay, e o aviso não exagera.
    assert!(studio.engine.snapshot().replay >= Some(10 * SECOND));
    studio.notices.clear();
    // Um quadro entrou desde a conta.
    let enough = needed + 10_000;
    studio.free.store(enough, Ordering::SeqCst);
    let (path, _) = studio.save();
    let written = path.metadata().unwrap().len();
    assert!((written..written + 100_000).contains(&enough), "pediu {needed} para {written}");
}

#[test]
fn a_disk_that_fills_up_turns_the_replay_off_and_leaves_nothing_behind() {
    let segment = |path: &Path| {
        if path.ends_with("seg-000002.bin") {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(Box::new(File::create_new(path)?) as Box<dyn Output>)
    };
    let storage = Storage { segment: Box::new(segment), ..support::unsynced() };
    let mut studio = Setup { storage, ..Setup::new(15) }.build();
    studio.ask(Request::ReplayOn);
    studio.run_until(8 * SECOND);
    studio.free.store(7, Ordering::SeqCst);
    studio.run_until(9 * SECOND);
    assert_eq!(studio.notices, [Notice::ReplayOn, Notice::NoSpace { needed: 151_000_000, free: 7 }, Notice::ReplayOff]);
    assert_eq!(studio.engine.snapshot().replay, None);
    assert_eq!(names(&studio.temporary()), [""; 0]);
}

#[test]
fn asking_for_a_save_with_the_replay_off_only_says_so() {
    let mut studio = Studio::new(15);
    studio.ask(Request::SaveReplay);
    studio.step();
    assert_eq!(studio.notices, [Notice::ReplayOff]);
    assert_eq!(studio.videos(), [""; 0]);
}

#[test]
fn a_name_already_in_use_is_never_written_over() {
    let mut studio = Studio::replaying(15);
    std::fs::write(studio.video(1), "não toque").unwrap();
    studio.run_until(3 * SECOND);
    let (path, _) = studio.save();
    assert_eq!(path, studio.folder.path().join("videos/1 (2).mp4"));
    assert_eq!(std::fs::read_to_string(studio.video(1)).unwrap(), "não toque");
    studio.assert_same_packets(&path, 0, 3 * SECOND);
}
