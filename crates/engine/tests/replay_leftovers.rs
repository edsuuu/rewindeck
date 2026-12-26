//! Critério 40: a limpeza da abertura olha a trava, nunca o PID, e só leva o que é nosso.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use rewindeck_core::contract::{Request, SECOND};
use rewindeck_engine::replay::clean;
use sha2::{Digest, Sha256};
use studio::Studio;

const HOLD: &str = "REWINDECK_TEST_HOLD";

/// Quando a prova chama este mesmo binário, ele é o outro processo: trava os arquivos e espera a entrada fechar.
#[test]
fn another_process_holding_locks() {
    let Some(paths) = env::var_os(HOLD) else { return };
    let locks: Vec<_> = env::split_paths(&paths).map(|path| File::options().write(true).open(path).unwrap()).collect();
    locks.iter().for_each(|lock| lock.try_lock().unwrap());
    fs::write(env::split_paths(&paths).next().unwrap().with_file_name("ready"), "").unwrap();
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

struct Holder(Child);

impl Holder {
    fn new(paths: &[PathBuf]) -> Self {
        let child = Command::new(env::current_exe().unwrap())
            .args(["another_process_holding_locks", "--exact"])
            .env(HOLD, env::join_paths(paths).unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let holder = Self(child);
        let ready = paths[0].with_file_name("ready");
        let limit = Instant::now() + Duration::from_secs(30);
        while !ready.exists() {
            assert!(Instant::now() < limit, "o outro processo não travou os arquivos");
            thread::sleep(Duration::from_millis(5));
        }
        fs::remove_file(ready).unwrap();
        holder
    }

    fn finish(&mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success());
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Cria um arquivo e as pastas até ele.
fn file(path: &Path) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("conteúdo de {}", path.file_name().unwrap().display())).unwrap();
    path.to_owned()
}

/// Caminho e SHA-256 de tudo que existe. No Windows arquivo travado não pode ser lido, então ele entra só pelo nome.
fn everything(folder: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(everything(&path));
        }
        let hash = fs::read(&path).ok().map(|bytes| Sha256::digest(bytes).to_vec());
        found.insert(path, hash);
    }
    found
}

#[test]
fn only_our_leftovers_without_an_owner_are_removed() {
    let folder = tempfile::tempdir().unwrap();
    let temporary = folder.path().join("temporary");
    let videos = folder.path().join("videos");
    let in_temporary = |name: &str| file(&temporary.join(name));
    let in_videos = |name: &str| file(&videos.join(name));

    // De um processo vivo, que tem a trava. O PID do nome não existe.
    let used = [in_temporary("rewindeck-replay-999999999/lock"), in_videos("Rewindeck 2.mp4.partial")];
    in_temporary("rewindeck-replay-999999999/seg-000007.bin");
    // De outras pessoas e programas.
    in_temporary("outra-pasta/seg-000001.bin");
    in_temporary("rewindeck-replay-9");
    in_videos("Rewindeck 3.mp4");
    in_videos("Rewindeck 3.mkv.partial");
    in_videos("Outro 1.mp4.partial");
    in_videos("Jogo/Outro 2026-01-01 00.00.00.mp4.partial");
    in_videos("Rewindeck.partial");
    in_videos("rewindeck-replay-1/seg-000001.bin");
    #[cfg(unix)]
    std::os::unix::fs::symlink(temporary.join("outra-pasta"), temporary.join("rewindeck-replay-link")).unwrap();
    let notes = "rewindeck-replay-77/anotações.txt";
    in_temporary(notes);
    let kept = everything(folder.path());

    // Sem dono: uma com o PID de um processo bem vivo, uma sem o arquivo da trava, uma com um arquivo alheio no meio.
    let alive = format!("rewindeck-replay-{}", std::process::id());
    in_temporary(&format!("{alive}/lock"));
    in_temporary(&format!("{alive}/seg-000000.bin"));
    in_temporary(&format!("{alive}/seg-000001.bin"));
    in_temporary("rewindeck-replay-5-2/seg-000000.bin");
    in_temporary("rewindeck-replay-77/seg-000000.bin");
    in_videos("Rewindeck 1.mp4.partial");
    in_videos("Jogo/Jogo 2026-01-01 00.00.00.mp4.partial");

    let mut holder = Holder::new(&used);
    clean(&temporary, &videos);
    let left: Vec<_> = everything(folder.path()).into_keys().collect();
    assert_eq!(left, kept.keys().cloned().collect::<Vec<_>>());

    holder.finish();
    assert_eq!(everything(folder.path()), kept);
    // Morto o dono, o que era dele também sai.
    clean(&temporary, &videos);
    assert!(!used[0].parent().unwrap().exists());
    assert!(!used[1].exists());
}

#[test]
fn folders_that_do_not_exist_have_nothing_to_clean() {
    let folder = tempfile::tempdir().unwrap();
    clean(&folder.path().join("nenhuma"), &folder.path().join("nada"));
    assert_eq!(everything(folder.path()).len(), 0);
}

#[test]
fn a_replay_that_is_on_survives_the_cleaning_of_another_opening() {
    let mut studio = Studio::replaying(15);
    studio.run_until(10 * SECOND);
    clean(&studio.temporary(), &studio.folder.path().join("videos"));
    studio.run_until(20 * SECOND);
    let (path, _) = studio.save();
    studio.assert_same_packets(&path, 5 * SECOND, 20 * SECOND);
    studio.ask(Request::ReplayOff);
    studio.step();
    assert_eq!(studio::names(&studio.temporary()), [""; 0]);
}
