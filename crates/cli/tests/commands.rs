//! O binário de verdade: o que cada comando devolve para quem chama por script.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

fn exit_code(folder: &Path, arguments: &[&str]) -> Option<i32> {
    let output = Command::new(env!("CARGO_BIN_EXE_rewindeck-cli")).current_dir(folder).args(arguments).output().unwrap();
    output.status.code()
}

#[test]
fn a_simulated_recording_is_written_checked_and_never_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let record = ["record", "--source", "sim", "--seconds", "2", "--fps", "30", "--out", "video.mp4"];

    assert_eq!(exit_code(folder.path(), &record), Some(0));
    assert_eq!(exit_code(folder.path(), &["check", "video.mp4", "--frames", "60"]), Some(0));
    assert_eq!(exit_code(folder.path(), &["check", "video.mp4", "--frames", "61"]), Some(1));
    assert_eq!(exit_code(folder.path(), &record), Some(1));
}

#[test]
fn a_repair_answers_for_a_whole_file_and_for_one_that_is_not_a_video() {
    let folder = tempfile::tempdir().unwrap();
    let record = ["record", "--source", "sim", "--audio", "sim", "--seconds", "2", "--out", "video.mp4"];
    assert_eq!(exit_code(folder.path(), &record), Some(0));
    assert_eq!(exit_code(folder.path(), &["check", "video.mp4", "--repair", "--frames", "120"]), Some(0));

    std::fs::write(folder.path().join("notes.txt"), "não toque").unwrap();
    assert_eq!(exit_code(folder.path(), &["check", "notes.txt", "--repair"]), Some(1));
    assert_eq!(std::fs::read_to_string(folder.path().join("notes.txt")).unwrap(), "não toque");
    assert_eq!(exit_code(folder.path(), &["check", "missing.mp4", "--repair"]), Some(1));
}

#[test]
fn a_cut_is_a_new_file_and_never_replaces_another() {
    let folder = tempfile::tempdir().unwrap();
    let record = ["record", "--source", "sim", "--audio", "sim", "--seconds", "4", "--out", "video.mp4"];
    assert_eq!(exit_code(folder.path(), &record), Some(0));
    let original = std::fs::read(folder.path().join("video.mp4")).unwrap();

    let trim = ["trim", "video.mp4", "--from", "1.5", "--to", "2.75", "--out", "cut.mp4"];
    assert_eq!(exit_code(folder.path(), &trim), Some(0));
    assert_eq!(exit_code(folder.path(), &["check", "cut.mp4", "--frames", "105"]), Some(0));
    assert_eq!(exit_code(folder.path(), &trim), Some(1));
    for (from, to) in [("3", "2"), ("-1", "2"), ("nan", "2"), ("9", "10")] {
        let (from, to) = (format!("--from={from}"), format!("--to={to}"));
        assert_ne!(exit_code(folder.path(), &["trim", "video.mp4", &from, &to, "--out", "other.mp4"]), Some(0), "{from} {to}");
    }
    assert!(std::fs::read(folder.path().join("video.mp4")).unwrap() == original);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
}

/// Entrada, saída e arquivos de uma sessão inteira. O conteúdo dos vídeos é conferido em `scripts/replay.sh`.
#[test]
fn the_replay_obeys_the_commands_and_cleans_up() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["temporary/rewindeck-replay-1", "videos"] {
        std::fs::create_dir_all(folder.path().join(name)).unwrap();
    }
    std::fs::write(folder.path().join("temporary/rewindeck-replay-1/seg-000000.bin"), "sobra").unwrap();
    std::fs::write(folder.path().join("videos/Rewindeck 1.mp4"), "não toque").unwrap();
    let mut replay = Command::new(env!("CARGO_BIN_EXE_rewindeck-cli"))
        .current_dir(folder.path())
        .args(["replay", "--source", "sim", "--audio", "sim", "--seconds", "15", "--temporary", "temporary", "--videos", "videos"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut commands = replay.stdin.take().unwrap();
    for command in ["gravar", "pausa", "salvar", "parar"] {
        thread::sleep(Duration::from_millis(700));
        writeln!(commands, "{command}").unwrap();
    }
    // A entrada que fecha vale como `sair`.
    drop(commands);
    let output = replay.wait_with_output().unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{said}");
    for expected in ["replay ligado", "gravando", "replay de ", "Rewindeck 2.mp4", "Rewindeck 3.mp4"] {
        assert!(said.contains(expected), "faltou \"{expected}\" em:\n{said}");
    }
    let mut videos: Vec<_> = std::fs::read_dir(folder.path().join("videos")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    videos.sort();
    assert_eq!(videos, ["Rewindeck 1.mp4", "Rewindeck 2.mp4", "Rewindeck 3.mp4"]);
    assert_eq!(std::fs::read_to_string(folder.path().join("videos/Rewindeck 1.mp4")).unwrap(), "não toque");
    assert_eq!(std::fs::read_dir(folder.path().join("temporary")).unwrap().count(), 0);
}

#[test]
fn a_replay_that_cannot_turn_on_ends_with_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let replay = ["replay", "--source", "sim", "--temporary", "não existe"];
    assert_eq!(exit_code(folder.path(), &replay), Some(1));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn options_that_do_not_go_together_are_refused_before_anything_is_written() {
    let folder = tempfile::tempdir().unwrap();
    for options in [&["--audio", "system"][..], &["--audio", "sim", "--tracks", "2"], &["--encoder", "test", "--codec", "hevc"]] {
        let arguments = [&["record", "--source", "sim", "--seconds", "1"], options].concat();
        assert_eq!(exit_code(folder.path(), &arguments), Some(1), "{options:?}");
    }
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn thresholds_that_overlap_are_refused_before_anything_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let record = ["record", "--source", "sim", "--seconds", "1", "--black-max", "12", "--lit-min", "12"];
    assert_eq!(exit_code(folder.path(), &record), Some(1));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[cfg(not(windows))]
#[test]
fn outside_windows_the_screen_commands_fail_without_leaving_files() {
    let folder = tempfile::tempdir().unwrap();
    let screen = &["record", "--method", "dda", "--monitor", "DISPLAY2"];
    let sound = &["record", "--source", "sim", "--realtime", "--audio", "system+mic", "--tracks", "2"];
    for arguments in [&["diagnose", "--out", "relatorio"][..], &["replay"], &["sync-test"], screen, sound] {
        assert_eq!(exit_code(folder.path(), arguments), Some(1), "{arguments:?}");
    }
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}
