//! O lado de fora de mentira, para os testes: site, computador, assinatura e instalador.

use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::{
    center::World,
    http::{Net, Reply},
    launcher::{Launch, Launcher},
    machine::{Computer, Machine},
    problem::Problem,
    signature::Seal,
    version::Version,
    watcher::Pace,
};

pub(crate) const URL: &str = "https://us.download.nvidia.com/Windows/621.47/621.47-desktop-win10-win11-64bit-international-dch-whql.exe";

const CARDS: &str = r#"<?xml version="1.0"?><LookupValueSearch><LookupValues>
<LookupValue ParentID="107"><Name>GeForce RTX 2060</Name><Value>887</Value></LookupValue>
<LookupValue ParentID="111"><Name>GeForce RTX 2060</Name><Value>888</Value></LookupValue>
<LookupValue ParentID="131"><Name>NVIDIA GeForce RTX 5070 Ti</Name><Value>1068</Value></LookupValue>
<LookupValue ParentID="131"><Name>NVIDIA GeForce RTX 5070</Name><Value>1070</Value></LookupValue>
<LookupValue ParentID="133"><Name>NVIDIA GeForce RTX 5070 Laptop GPU</Name><Value>1077</Value></LookupValue>
</LookupValues></LookupValueSearch>"#;

const SERIES: &str = r#"<?xml version="1.0"?><LookupValueSearch><LookupValues>
<LookupValue RequiresProduct="True" ParentID="1" IsSelectLess="False"><Name>GeForce RTX 20 Series</Name><Value>107</Value></LookupValue>
<LookupValue RequiresProduct="True" ParentID="1" IsSelectLess="False"><Name>GeForce RTX 20 Series (Notebooks)</Name><Value>111</Value></LookupValue>
</LookupValues></LookupValueSearch>"#;

/// A resposta do site para esta versão, com o mesmo formato da verdadeira.
pub(crate) fn answer(version: &str) -> String {
    format!(
        r#"{{ "Success" : "1", "IDS" : [{{ "downloadInfo": {{ "Success" : "1", "Version" : "{version}",
        "ReleaseDateTime" : "2026 dezembro 1", "DownloadURL" : "{URL}", "DownloadURLFileSize" : "1.04 GB",
        "DetailsURL" : "https://www.nvidia.com/pt-br/drivers/details/289065/",
        "ReleaseNotes" : "%3Cb%3EGame%20Ready%3C/b%3E%3Cul%3E%3Cli%3EUm%20%26amp%3B%20dois%3C/li%3E%3C/ul%3E",
        "Messaging" : [{{"MessageCode" : "DownloadIDDetailsFound"}}]}}}}]}}"#
    )
}

pub(crate) fn computer(driver: &str) -> Computer {
    Computer { card: "GeForce RTX 5070 Ti".into(), driver: Version::parse(driver).unwrap(), windows_11: true, notebook: false }
}

pub(crate) fn pace() -> Pace {
    // Nos testes que não ligam a busca automática, só `pause` conta.
    Pace { first: Duration::ZERO, every: Duration::from_millis(20), retry: Duration::from_millis(20), pause: Duration::ZERO }
}

/// O que o servidor faz num pedido do instalador.
#[derive(Clone)]
pub(crate) enum Serve {
    /// Manda a partir de onde foi pedido e cai depois de tantos bytes.
    DropAfter(usize),
    /// Manda até o fim.
    All,
    /// Ignora o pedaço pedido e manda tudo de novo.
    FromZero,
    /// Diz que o arquivo tem este tamanho, mas manda o de sempre.
    Claim(u64),
    /// Não para de mandar, até o pedido ser cancelado.
    Endless,
    Down,
}

/// O site. Clones são o mesmo site.
#[derive(Clone)]
pub(crate) struct FakeNet(Arc<Site>);

pub(crate) struct Site {
    /// `None` é estar sem internet.
    pub answer: Mutex<Option<String>>,
    pub file: Vec<u8>,
    pub serves: Mutex<VecDeque<Serve>>,
    /// De que byte cada pedido do instalador partiu.
    pub opened: Mutex<Vec<u64>>,
    pub searches: AtomicUsize,
}

impl Default for FakeNet {
    fn default() -> Self {
        Self(Arc::new(Site {
            answer: Mutex::new(Some(answer("621.47"))),
            file: (0..1000).map(|index| index as u8).collect(),
            serves: Mutex::default(),
            opened: Mutex::default(),
            searches: AtomicUsize::new(0),
        }))
    }
}

impl std::ops::Deref for FakeNet {
    type Target = Site;

    fn deref(&self) -> &Site {
        &self.0
    }
}

impl FakeNet {
    pub fn publish(&self, version: &str) {
        *self.answer.lock().unwrap() = Some(answer(version));
    }

    pub fn unplug(&self) {
        *self.answer.lock().unwrap() = None;
    }

    pub fn serve(&self, serves: impl IntoIterator<Item = Serve>) {
        self.serves.lock().unwrap().extend(serves);
    }

    pub fn searches(&self) -> usize {
        self.searches.load(Ordering::SeqCst)
    }

    /// Quantos ainda usam este site, fora quem pergunta.
    pub fn users(&self) -> usize {
        Arc::strong_count(&self.0) - 1
    }
}

impl Net for FakeNet {
    fn text(&self, url: &str) -> Result<String, Problem> {
        match url {
            _ if url.ends_with("TypeID=2") => return Ok(SERIES.into()),
            _ if url.ends_with("TypeID=3") => return Ok(CARDS.into()),
            _ => assert!(url.contains("AjaxDriverService.php") && url.contains("&psfid=131&pfid=1068&osID=135&"), "{url}"),
        }
        self.searches.fetch_add(1, Ordering::SeqCst);
        self.answer.lock().unwrap().clone().ok_or_else(|| Problem::Network("sem internet".into()))
    }

    fn open(&self, url: &str, from: u64) -> Result<Reply, Problem> {
        assert_eq!(url, URL);
        self.opened.lock().unwrap().push(from);
        let serve = self.serves.lock().unwrap().pop_front().unwrap_or(Serve::All);
        let total = self.file.len() as u64;
        let rest = self.file[from.min(total) as usize..].to_vec();
        let (start, total, body): (u64, u64, Box<dyn Read>) = match serve {
            Serve::DropAfter(count) => (from, total, Box::new(io::Cursor::new(rest).take(count as u64))),
            Serve::All => (from, total, Box::new(io::Cursor::new(rest))),
            Serve::FromZero => (0, total, Box::new(io::Cursor::new(self.file.clone()))),
            Serve::Claim(claimed) => (from, claimed, Box::new(io::Cursor::new(rest))),
            Serve::Endless => (0, 1_000_000_000, Box::new(Drip)),
            Serve::Down => return Err(Problem::Network("sem internet".into())),
        };
        Ok(Reply { start, total, body })
    }
}

/// Dez bytes por milissegundo.
struct Drip;

impl Read for Drip {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(1));
        buffer[..10].fill(7);
        Ok(10)
    }
}

/// `None` é um computador sem placa NVIDIA. Clones são o mesmo computador.
#[derive(Clone)]
pub(crate) struct FakeMachine(pub Arc<Mutex<Option<Computer>>>);

impl FakeMachine {
    pub fn install(&self, driver: &str) {
        *self.0.lock().unwrap() = Some(computer(driver));
    }
}

impl Machine for FakeMachine {
    fn look(&self) -> Result<Option<Computer>, Problem> {
        Ok(self.0.lock().unwrap().clone())
    }
}

/// Aceita só o arquivo que o site de mentira publica, e só enquanto mandarem.
#[derive(Clone)]
pub(crate) struct FakeSeal {
    pub accepts: Arc<Mutex<bool>>,
    pub expected: Vec<u8>,
}

impl Seal for FakeSeal {
    fn check(&self, path: &Path, _: &File) -> Result<(), Problem> {
        let is_good = *self.accepts.lock().unwrap() && fs::read(path)? == self.expected;
        if is_good { Ok(()) } else { Err(Problem::Signature("de mentira".into())) }
    }
}

/// Anota o que abriria, sem abrir nada.
#[derive(Clone, Default)]
pub(crate) struct FakeLauncher {
    pub refuses: Arc<Mutex<bool>>,
    pub launched: Arc<Mutex<Vec<PathBuf>>>,
}

impl Launcher for FakeLauncher {
    fn launch(&self, installer: &Path) -> Result<Launch, Problem> {
        // Quem confere tem de manter o arquivo trancado até aqui.
        assert!(fs::OpenOptions::new().write(true).open(installer).is_err());
        self.launched.lock().unwrap().push(installer.into());
        Ok(if *self.refuses.lock().unwrap() { Launch::Refused } else { Launch::Opened })
    }
}

/// Tudo junto, com um cabo para cada parte.
#[derive(Clone)]
pub(crate) struct FakeWorld {
    pub net: FakeNet,
    pub machine: FakeMachine,
    pub seal: FakeSeal,
    pub launcher: FakeLauncher,
}

impl FakeWorld {
    /// O site publica a 621.47.
    pub fn new(driver: &str) -> Self {
        let net = FakeNet::default();
        let seal = FakeSeal { accepts: Arc::new(Mutex::new(true)), expected: net.file.clone() };
        Self { net, machine: FakeMachine(Arc::new(Mutex::new(Some(computer(driver))))), seal, launcher: FakeLauncher::default() }
    }

    pub fn world(&self, pace: Pace) -> World {
        World {
            net: Box::new(self.net.clone()),
            machine: Box::new(self.machine.clone()),
            seal: Box::new(self.seal.clone()),
            launcher: Box::new(self.launcher.clone()),
            pace,
        }
    }
}
