#![allow(clippy::unwrap_used)]

use std::{fs, sync::mpsc};

use sha2::{Digest, Sha256};

use super::*;
use crate::release::file_name;

const HOUR: Duration = Duration::from_secs(3600);
const FILE: &[u8] = b"um instalador de mentira";

/// Um GitHub de mentira: a resposta da busca e o arquivo que ele entrega.
#[derive(Clone)]
struct Fake {
    answer: Arc<Mutex<Option<String>>>,
    file: Vec<u8>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn new(version: &str) -> Self {
        Self { answer: Arc::new(Mutex::new(Some(answer(version)))), file: FILE.into(), asked: Arc::default() }
    }

    fn wait_for(&self, more: usize) {
        let wanted = lock(&self.asked).len() + more;
        while lock(&self.asked).len() < wanted {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Net for Fake {
    fn text(&self, url: &str) -> Result<String, Problem> {
        lock(&self.asked).push(url.into());
        lock(&self.answer).clone().ok_or_else(|| Problem::Network("sem rede".into()))
    }

    fn save(&self, url: &str, path: &Path, _: u64) -> Result<(), Problem> {
        lock(&self.asked).push(url.into());
        Ok(fs::write(path, &self.file)?)
    }
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn answer(number: &str) -> String {
    let digest: String = Sha256::digest(FILE).iter().map(|byte| format!("{byte:02x}")).collect();
    let name = file_name(version(number));
    let size = FILE.len();
    format!(r#"{{"tag_name":"v{number}","assets":[{{"name":"outro.txt"}},{{"name":"{name}","size":{size},"digest":"sha256:{digest}"}}]}}"#)
}

struct Desk {
    updater: Updater,
    changes: mpsc::Receiver<()>,
    folder: tempfile::TempDir,
}

impl Desk {
    fn new(net: &Fake, installed: bool, every: Duration) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (sender, changes) = mpsc::channel();
        let place = installed.then(|| folder.path().join("update"));
        let wake = Box::new(move || sender.send(()).unwrap_or_default());
        let pace = Pace { first: Duration::ZERO, every };
        Self { updater: Updater::with(version("0.9.1"), place, Box::new(net.clone()), pace, wake), changes, folder }
    }

    fn wait(&self, wanted: impl Fn(&State) -> bool) -> State {
        loop {
            let state = self.updater.state();
            if wanted(&state) {
                return state;
            }
            self.changes.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }

    fn settled(&self) -> State {
        self.wait(|state| !matches!(state, State::Nothing | State::Downloading(_)))
    }
}

#[test]
fn a_new_version_is_downloaded_checked_and_opened_on_request() {
    let net = Fake::new("0.10.0");
    let desk = Desk::new(&net, true, HOUR);
    assert_eq!(desk.settled(), State::Ready(version("0.10.0")));
    let expected = format!("https://github.com/edsuuu/rewindeck/releases/download/v0.10.0/{}", file_name(version("0.10.0")));
    assert_eq!(*lock(&net.asked), [LATEST.to_owned(), expected]);

    // Se o Windows não abre o instalador, o aviso continua valendo.
    assert_eq!(desk.updater.install(|_| Err("não".into())), Err("não".into()));
    assert_eq!(desk.updater.state(), State::Ready(version("0.10.0")));
    desk.updater.install(|path| (fs::read(path).unwrap() == FILE).then_some(()).ok_or("outro arquivo".into())).unwrap();
    assert_eq!(desk.updater.state(), State::Installing(version("0.10.0")));
}

#[test]
fn a_file_that_is_not_the_published_one_is_erased() {
    let net = Fake { file: b"um instalador trocado!!!".into(), ..Fake::new("0.10.0") };
    assert_eq!(net.file.len(), FILE.len());
    let desk = Desk::new(&net, true, HOUR);
    while desk.updater.state() != State::Nothing || lock(&net.asked).len() < 2 {
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(fs::read_dir(desk.folder.path().join("update")).unwrap().count(), 0);
    assert!(desk.updater.install(|_| panic!("abriu")).is_err());
}

#[test]
fn the_same_or_an_older_version_is_not_news() {
    for number in ["0.9.1", "0.8.0"] {
        let net = Fake::new(number);
        let desk = Desk::new(&net, true, Duration::from_millis(1));
        net.wait_for(3);
        assert_eq!((desk.updater.state(), lock(&net.asked).iter().all(|url| url == LATEST)), (State::Nothing, true));
    }
}

#[test]
fn a_copy_without_installer_only_tells() {
    let net = Fake::new("0.9.2");
    assert_eq!(Desk::new(&net, false, HOUR).settled(), State::Found(version("0.9.2")));
    assert_eq!(lock(&net.asked).len(), 1);
}

#[test]
fn a_failed_search_does_not_take_back_what_is_ready() {
    let net = Fake::new("0.9.2");
    let desk = Desk::new(&net, true, Duration::from_millis(1));
    desk.settled();
    *lock(&net.answer) = None;
    net.wait_for(6);
    assert_eq!(desk.updater.state(), State::Ready(version("0.9.2")));
}

#[test]
fn strange_answers_are_refused() {
    let good = answer("0.9.2");
    assert!(Offer::read(&good).unwrap().is_some());
    assert_eq!(Offer::read(&good.replace("Rewindeck-", "Outro-")).unwrap(), None);
    for (from, to) in [("v0.9.2", "v0.9.2/../x"), ("sha256:", "md5:"), ("\"size\":", "\"size\":-"), ("tag_name", "nome"), ("{", "")] {
        assert!(Offer::read(&good.replacen(from, to, 1)).is_err(), "{from} -> {to}");
    }
}

/// Procura e baixa de verdade a versão publicada.
#[test]
#[ignore = "usa a internet: baixa o instalador publicado, de 6 MB"]
fn the_published_version_is_downloaded_from_github() {
    let folder = tempfile::tempdir().unwrap();
    let curl = std::env::var_os("SystemRoot").map_or_else(Curl::from_path, |root| Curl::windows(&Path::new(&root).join("System32")));
    let (sender, changes) = mpsc::channel();
    let place = cfg!(windows).then(|| folder.path().join("update"));
    let wake = Box::new(move || sender.send(()).unwrap_or_default());
    let updater = Updater::with(version("0.0.1"), place, Box::new(curl), Pace { first: Duration::ZERO, ..PACE }, wake);
    let last = loop {
        changes.recv_timeout(Duration::from_secs(120)).unwrap();
        let state = updater.state();
        println!("{state:?}");
        if !matches!(state, State::Downloading(_)) {
            break state;
        }
    };
    // No Linux ainda não há arquivo publicado.
    assert!(if cfg!(windows) { matches!(last, State::Ready(_)) } else { matches!(last, State::Found(_)) });
}
