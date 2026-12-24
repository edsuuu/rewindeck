//! O motor montado para os testes do replay: imagem numerada, um estalo por segundo e relógio simulado.
#![allow(dead_code)]

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rewindeck_core::contract::{Config, Error, Event, Folders, Notice, Request, SECOND, Tick};
use rewindeck_engine::{
    disk::Storage,
    mp4,
    session::{Engine, NewAudioEncoder, NewEncoder, Parts, Sound},
    sim::{AudioScript, NumberedSource, Signal, SimAudio, SimClock, TestEncoder},
    sources::{Clock, Encoder, PcmEncoder, VideoSource},
};
use tempfile::TempDir;

use crate::support::{
    self,
    witness::{Seen, WitnessedEncoder, hashes_in_file},
};

pub const SIZE: (u32, u32) = (64, 48);
pub const FPS: u32 = 60;

pub struct Studio {
    pub engine: Engine,
    pub clock: Arc<dyn Clock>,
    pub folder: TempDir,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    pub notices: Vec<Notice>,
    pub free: Arc<AtomicU64>,
}

pub struct Setup {
    pub seconds: u32,
    pub size: (u32, u32),
    pub source: Box<dyn VideoSource>,
    pub encoder: Box<dyn Encoder>,
    pub new_encoder: Option<NewEncoder>,
    pub new_audio_encoder: NewAudioEncoder,
    pub clock: Arc<dyn Clock>,
    pub storage: Storage,
}

impl Setup {
    pub fn new(seconds: u32) -> Self {
        Self {
            seconds,
            size: SIZE,
            source: Box::new(NumberedSource::new(SIZE, FPS)),
            encoder: Box::new(TestEncoder::new(SIZE, FPS)),
            new_encoder: None,
            new_audio_encoder: Box::new(|track| Ok(Box::new(PcmEncoder::new(track)))),
            clock: Arc::new(SimClock::default()),
            storage: support::unsynced(),
        }
    }

    pub fn build(self) -> Studio {
        let folder = tempfile::tempdir().unwrap();
        let [temporary, videos] = ["temporary", "videos"].map(|name| folder.path().join(name));
        fs::create_dir(&temporary).unwrap();
        fs::create_dir(&videos).unwrap();
        let mut paths = (1..).map(move |number| videos.join(format!("{number}.mp4")));
        let encoder = WitnessedEncoder::new(self.encoder);
        let seen = encoder.seen.clone();
        let free = Arc::new(AtomicU64::new(u64::MAX));
        let left = free.clone();
        let storage = Storage { free: Box::new(move |_| Ok(left.load(Ordering::SeqCst))), ..self.storage };
        let mut engine = Engine::new(Parts {
            source: self.source,
            encoder: Box::new(encoder),
            clock: self.clock.clone(),
            config: Config {
                fps: FPS,
                replay_seconds: self.seconds,
                folders: Folders { temporary: Some(temporary), videos: None },
                ..Default::default()
            },
            new_path: Box::new(move || paths.next().unwrap()),
        })
        .with_sound(Sound {
            system: Box::new(SimAudio::new(self.clock.clone(), AudioScript::new(Signal::Clicks { every: SECOND }))),
            microphone: None,
            new_encoder: self.new_audio_encoder,
        })
        .with_storage(storage);
        if let Some(mut new_encoder) = self.new_encoder {
            let seen = seen.clone();
            engine = engine.with_new_encoder(Box::new(move || Ok(Box::new(WitnessedEncoder::sharing(new_encoder()?, seen.clone())))));
        }
        Studio { engine, clock: self.clock, folder, seen, notices: Vec::new(), free }
    }
}

impl Studio {
    pub fn new(seconds: u32) -> Self {
        Setup::new(seconds).build()
    }

    /// Com o replay ligado desde o instante zero.
    pub fn replaying(seconds: u32) -> Self {
        let mut studio = Self::new(seconds);
        studio.ask(Request::ReplayOn);
        studio
    }

    pub fn ask(&mut self, request: Request) {
        self.engine.handle(request).unwrap();
    }

    pub fn step(&mut self) {
        self.try_step().unwrap();
    }

    pub fn try_step(&mut self) -> Result<(), Error> {
        let events = self.engine.step()?;
        self.notices.extend(events.into_iter().filter_map(|event| if let Event::Notice(notice) = event { Some(notice) } else { None }));
        Ok(())
    }

    /// Anda até o quadro do instante `at`, sem ele.
    pub fn run_until(&mut self, at: Tick) {
        while self.clock.now() + SECOND / i64::from(FPS) < at {
            self.step();
        }
    }

    /// O que `find` procura nos avisos, andando até ele chegar.
    pub fn wait<T>(&mut self, find: impl Fn(&Notice) -> Option<T>) -> T {
        let limit = Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(position) = self.notices.iter().position(|notice| find(notice).is_some()) {
                return find(&self.notices.remove(position)).unwrap();
            }
            assert!(Instant::now() < limit, "o aviso não chegou: {:?}", self.notices);
            self.step();
            // A cópia corre no relógio da parede. Sem isto, os minutos simulados passariam na frente dela.
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Pede o salvamento e espera o arquivo. Devolve também a duração anunciada.
    pub fn save(&mut self) -> (PathBuf, Tick) {
        self.ask(Request::SaveReplay);
        self.saved()
    }

    pub fn saved(&mut self) -> (PathBuf, Tick) {
        self.wait(|notice| if let Notice::ReplaySaved { path, length } = notice { Some((path.clone(), *length)) } else { None })
    }

    pub fn recorded(&mut self) -> PathBuf {
        self.wait(|notice| if let Notice::RecordingSaved { path } = notice { Some(path.clone()) } else { None })
    }

    pub fn video(&self, number: u32) -> PathBuf {
        self.folder.path().join(format!("videos/{number}.mp4"))
    }

    pub fn videos(&self) -> Vec<String> {
        names(&self.folder.path().join("videos"))
    }

    pub fn temporary(&self) -> PathBuf {
        self.folder.path().join("temporary")
    }

    /// Bytes de tudo que o replay tem em disco agora.
    pub fn on_disk(&self) -> u64 {
        folder_size(&self.temporary()).unwrap()
    }

    /// Pacotes que o codificador entregou com `pts` entre `from` e `to`.
    pub fn seen(&self, from: Tick, to: Tick) -> Vec<Seen> {
        self.seen.lock().unwrap().iter().filter(|packet| (from..to).contains(&packet.pts)).cloned().collect()
    }

    /// O arquivo tem exatamente os pacotes que saíram do codificador entre os dois instantes, na ordem, e começa em quadro-chave.
    pub fn assert_same_packets(&self, path: &Path, from: Tick, to: Tick) {
        let summary = mp4::inspect(path).unwrap();
        let boxes: Vec<_> = summary.boxes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(boxes, ["ftyp", "mdat", "moov"]);
        let seen = self.seen(from, to);
        assert!(seen[0].key);
        assert!(summary.tracks[0].samples[0].key);
        let hashes: Vec<_> = seen.iter().map(|packet| packet.hash).collect();
        assert!(hashes_in_file(path) == hashes, "o arquivo não tem os {} pacotes esperados", hashes.len());
    }
}

/// O apagamento pode acontecer no meio da conta, porque o salvamento solta trechos quando quer.
fn folder_size(folder: &Path) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        total += match fs::metadata(&path) {
            Ok(found) if found.is_dir() => folder_size(&path).unwrap_or(0),
            Ok(found) => found.len(),
            Err(_) => 0,
        };
    }
    Ok(total)
}

pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}
