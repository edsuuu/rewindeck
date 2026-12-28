//! A thread dona do motor e dos ajustes. A interface manda pedidos, e recebe um retrato e os avisos.
//!
//! O motor só existe enquanto há o que fazer: parado, o programa não segura captura, som nem codificador da placa.

use std::{
    fs, mem,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::ColorImage;
use rewindeck_core::{
    contract::{
        AudioConfig, CaptureConfig, CaptureStatus, Config, Corner, Error, Event, Folders, FrameCount, Indicators, Look, Method,
        MonitorChoice, Notice, Request, SECOND, Snapshot,
    },
    hotkeys::{Action, Hotkeys},
};
use rewindeck_engine::{replay, session::Engine, sources::Frame};

use crate::{
    change::{self, Change},
    library::{self, THUMBNAIL},
    places::{GameFolder, Places, writable},
    settings::Settings,
};

/// Fundo da sobreposição: nítido o bastante debaixo do véu, e barato.
const BACKDROP: (u32, u32) = (960, 540);
const BACKDROP_EVERY: Duration = Duration::from_millis(100);
/// Quanto uma imagem pedida pode esperar pela captura, que compara os dois métodos quando abre.
const THUMBNAIL_LIMIT: Duration = Duration::from_secs(3);
/// Um minuto de insistência para religar o Replay logo que o Windows abre.
const RESUME_TRIES: u32 = 30;
const RESUME_EVERY: Duration = Duration::from_secs(2);
/// De quanto em quanto tempo se confere se o monitor gravado ainda é o mesmo.
const LOOK_EVERY: Duration = Duration::from_millis(700);

pub enum Command {
    Request(Request),
    /// Ajustes mudados numa tela.
    Change(Box<Change>),
    /// O atalho não sabe o que está ligado. Quem sabe é a ponte.
    Toggle(Action),
    /// A tela quer ver a imagem e a comparação dos métodos, mesmo sem gravar.
    Watch(bool),
    /// Aviso de outra thread.
    Tell(Notice),
    Quit,
}

pub type NewPath = Box<dyn FnMut() -> PathBuf + Send>;
/// O nome e o tamanho do monitor a gravar com esta escolha: ele, ou o principal de agora.
pub type Monitor = Box<dyn Fn(Option<&MonitorChoice>) -> Option<(String, (u32, u32))> + Send>;
/// O jogo que está na frente agora.
pub type Game = Arc<dyn Fn() -> Option<String> + Send + Sync>;
/// Monta o motor com estes ajustes. O que ele tiver a avisar fora de hora vai pelo canal.
pub type NewEngine = Box<dyn FnMut(&Config, NewPath, Sender<Command>) -> Result<Engine, Error> + Send>;

pub struct Setup {
    pub places: Places,
    /// Os ajustes já lidos, porque a janela precisa deles para nascer, e o aviso se eles não abriram.
    pub settings: (Config, Option<Notice>),
    pub new_engine: NewEngine,
    pub game: Game,
    pub monitor: Monitor,
    /// Chamada quando o que está na tela mudou.
    pub wake: Box<dyn Fn() + Send>,
}

/// O que a interface leva de cada vez.
#[derive(Default, Clone)]
pub struct Update {
    pub snapshot: Snapshot,
    pub notices: Vec<Notice>,
    pub backdrop: Option<Arc<ColorImage>>,
    /// Quadros novos por segundo que a captura recebeu.
    pub capture_fps: Option<u32>,
}

pub struct Bridge {
    commands: Sender<Command>,
    update: Arc<Mutex<Update>>,
    thread: Option<JoinHandle<()>>,
}

impl Bridge {
    pub fn start(setup: Setup) -> Self {
        let Setup { places, settings: (config, notice), new_engine, game, monitor, wake } = setup;
        let settings = Settings::new(&places.settings);
        let (commands, received) = mpsc::channel();
        let update = Arc::new(Mutex::new(Update {
            snapshot: Snapshot { config: config.clone(), ..Default::default() },
            notices: notice.into_iter().collect(),
            ..Default::default()
        }));
        let worker = Worker {
            places,
            settings,
            config,
            new_engine,
            game,
            monitor,
            filmed: None,
            seen: None,
            looked: Instant::now(),
            beside: Arc::default(),
            engine: None,
            stale: false,
            watching: false,
            thumbnails: Vec::new(),
            trims: Vec::new(),
            named: Arc::default(),
            saving: Vec::new(),
            fell_back: Vec::new(),
            resuming: None,
            capture: CaptureStatus::default(),
            backdrop_at: None,
            counted: None,
            capture_fps: None,
            shown: None,
            sender: commands.clone(),
            update: update.clone(),
            wake,
        };
        let thread = thread::spawn(move || worker.run(&received));
        Self { commands, update, thread: Some(thread) }
    }

    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            tracing::error!("a thread do motor parou");
        }
    }

    /// Para quem pede de fora de `App`.
    pub fn sender(&self) -> Sender<Command> {
        self.commands.clone()
    }

    /// Os avisos saem uma vez só.
    pub fn take(&self) -> Update {
        let mut update = self.update.lock().unwrap_or_else(PoisonError::into_inner);
        let notices = mem::take(&mut update.notices);
        Update { notices, ..update.clone() }
    }

    /// Termina a gravação, espera o disco e volta quando não há mais nada a perder.
    pub fn finish(&mut self) {
        self.send(Command::Quit);
        if self.thread.take().is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("a thread do motor caiu");
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.finish();
        }
    }
}

struct Worker {
    places: Places,
    settings: Settings,
    config: Config,
    new_engine: NewEngine,
    game: Game,
    monitor: Monitor,
    /// O monitor gravado quando o motor nasceu, e o da última olhada.
    filmed: Option<(String, (u32, u32))>,
    seen: Option<(String, (u32, u32))>,
    looked: Instant,
    /// O vídeo que está sendo cortado: o corte nasce na mesma pasta.
    beside: Arc<Mutex<Option<PathBuf>>>,
    engine: Option<Engine>,
    /// Um ajuste que só vale montando o motor de novo mudou depois que ele nasceu.
    stale: bool,
    watching: bool,
    /// Vídeos salvos que esperam a imagem da miniatura, e desde quando.
    thumbnails: Vec<(PathBuf, Instant)>,
    /// Cortes em curso, com o vídeo de origem: a miniatura é a dele, e não a imagem de agora.
    trims: Vec<(PathBuf, PathBuf)>,
    /// O último nome dado a um vídeo.
    named: Arc<Mutex<PathBuf>>,
    /// Miniaturas sendo gravadas em disco. A saída espera por elas.
    saving: Vec<JoinHandle<()>>,
    /// Quedas de codificador já avisadas. O motor nasce várias vezes por sessão, e a placa é a mesma.
    fell_back: Vec<Notice>,
    /// Tentativas que restam para religar o Replay deixado ligado, e quando é a próxima.
    resuming: Option<(u32, Instant)>,
    capture: CaptureStatus,
    backdrop_at: Option<Instant>,
    counted: Option<(Instant, FrameCount)>,
    capture_fps: Option<u32>,
    /// O último retrato que acordou a interface.
    shown: Option<Snapshot>,
    sender: Sender<Command>,
    update: Arc<Mutex<Update>>,
    wake: Box<dyn Fn() + Send>,
}

impl Worker {
    fn run(mut self, commands: &Receiver<Command>) {
        // O que um processo morto deixou. Só com a trava livre: outro Rewindeck, ou a linha de comando, pode estar gravando agora.
        let videos = self.places.videos(&self.config);
        replay::clean(&self.places.temporary(&self.config), &videos);
        library::repair(&videos);
        self.resuming = self.config.replay_on.then(|| (RESUME_TRIES, Instant::now()));
        self.publish();
        loop {
            self.resume();
            let command = match (&self.engine, self.resuming) {
                (Some(_), _) => commands.try_recv(),
                (None, Some((_, at))) => commands.recv_timeout(at.saturating_duration_since(Instant::now())).map_err(|error| match error {
                    RecvTimeoutError::Timeout => TryRecvError::Empty,
                    RecvTimeoutError::Disconnected => TryRecvError::Disconnected,
                }),
                (None, None) => commands.recv().map_err(|_| TryRecvError::Disconnected),
            };
            match command {
                Ok(Command::Quit) | Err(TryRecvError::Disconnected) => break,
                Ok(command) => self.handle(command),
                Err(TryRecvError::Empty) => {}
            }
            self.step();
            self.follow_monitor();
            self.publish();
        }
        self.close_engine();
        self.publish();
        self.saving.drain(..).for_each(|thread| drop(thread.join()));
    }

    /// Religa o Replay que ficou ligado. Logo que o Windows abre, a placa ou o som podem ainda não responder.
    fn resume(&mut self) {
        let Some((left, at)) = self.resuming else { return };
        if Instant::now() < at {
            return;
        }
        self.resuming = None;
        match self.prepare() {
            Ok(()) => self.forward(Request::ReplayOn),
            Err(error) if left > 1 => {
                tracing::warn!("religar o Replay: {error}");
                self.resuming = Some((left - 1, Instant::now() + RESUME_EVERY));
            }
            Err(error) => self.fail(&error),
        }
    }

    /// O motor é preso a um monitor. Se a pessoa escolheu outro, ou o principal mudou, ele é montado de novo, e o que estava ligado
    /// continua.
    fn follow_monitor(&mut self) {
        if self.engine.is_none() || self.looked.elapsed() < LOOK_EVERY {
            return;
        }
        self.looked = Instant::now();
        // No meio da troca o Windows pode não ter nenhum, ou mostrar um que não fica.
        let Some(now) = (self.monitor)(self.config.monitor.as_ref()) else { return };
        let settled = self.seen.as_ref() == Some(&now);
        self.seen = Some(now.clone());
        let Some(before) = self.filmed.clone().filter(|before| settled && *before != now) else { return };
        tracing::info!("monitor gravado: de {before:?} para {now:?}");
        // As janelas também mudam de lugar.
        (self.wake)();
        self.stale = true;
        self.filmed = Some(now.clone());
        if before.0 == now.0 {
            // Um jogo em tela cheia troca a resolução ao entrar e sair, e a captura se ajusta. O tamanho novo vale no próximo motor.
            return;
        }
        let recording = self.snapshot().recording.is_some();
        self.close_engine();
        self.resuming = self.config.replay_on.then(|| (RESUME_TRIES, Instant::now()));
        if recording {
            self.ask(Request::StartRecording);
        }
    }

    /// Guardado na hora do pedido: o computador pode desligar sem o programa ter como se despedir.
    fn leave_replay(&mut self, on: bool) {
        self.resuming = None;
        if self.config.replay_on != on {
            self.config.replay_on = on;
            self.save();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Request(request) => self.request(request),
            Command::Change(change) => self.apply(change.over(&self.config)),
            Command::Toggle(action) => self.toggle(action),
            Command::Watch(on) => self.watching = on,
            Command::Tell(notice) => self.tell(notice),
            Command::Quit => {}
        }
    }

    fn toggle(&mut self, action: Action) {
        let snapshot = self.snapshot();
        match action {
            Action::Overlay => {}
            Action::Record if snapshot.recording.is_some() => self.request(Request::StopRecording),
            Action::Record => self.request(Request::StartRecording),
            Action::ToggleReplay if snapshot.replay.is_some() => self.request(Request::ReplayOff),
            Action::ToggleReplay => self.request(Request::ReplayOn),
            Action::SaveReplay => self.request(Request::SaveReplay),
            Action::Microphone => {
                let on = !self.config.audio.microphone;
                self.request(Request::Mic(on));
                self.tell(Notice::Microphone { on });
            }
            Action::FpsCounter => {
                let mut config = self.config.clone();
                config.indicators.fps = if config.indicators.fps.is_some() { None } else { Some(Corner::TopRight) };
                self.request(Request::Apply(Box::new(config)));
            }
        }
    }

    fn request(&mut self, request: Request) {
        match request {
            Request::ReplayOn => self.leave_replay(true),
            Request::ReplayOff => self.leave_replay(false),
            _ => {}
        }
        match request {
            Request::ReplayOn | Request::StartRecording => self.ask(request),
            // ponytail: o corte monta o motor inteiro para usar a thread de cópia dele, que cede a vez à gravação e é esperada na saída.
            Request::Trim { ref source, .. } => {
                let (source, last) = (source.clone(), self.last_name());
                *lock(&self.beside) = Some(source.clone());
                self.ask(request);
                *lock(&self.beside) = None;
                // Corte recusado não chega a ganhar nome.
                let named = self.last_name();
                if named != last {
                    self.trims.push((named, source));
                }
            }
            Request::SaveReplay if self.engine.is_none() => self.tell(Notice::ReplayOff),
            Request::ReplayOff | Request::StopRecording | Request::SaveReplay => self.forward(request),
            Request::Mic(on) => {
                self.config.audio.microphone = on;
                self.save();
                self.forward(request);
            }
            Request::SwitchMethod(choice) => {
                self.config.capture.choice = choice;
                self.save();
                self.forward(request);
            }
            Request::Apply(config) => self.apply(*config),
            Request::Quit => {}
        }
    }

    fn last_name(&self) -> PathBuf {
        self.named.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn apply(&mut self, mut config: Config) {
        // A tela partiu de um retrato que pode ser de antes da última troca de método, ou de ligar o Replay.
        config.capture.last_good.clone_from(&self.config.capture.last_good);
        config.replay_on = self.config.replay_on;
        let before = mem::replace(&mut self.config, config.clone());
        change::log_hotkeys(&before.hotkeys, &config.hotkeys);
        self.save();
        self.stale |= built_from(&before) != built_from(&config);
        self.forward(Request::Apply(Box::new(config)));
    }

    /// Pedido que precisa do motor: ele nasce agora, se for o caso.
    fn ask(&mut self, request: Request) {
        match self.prepare() {
            Ok(()) => self.forward(request),
            Err(error) => self.fail(&error),
        }
    }

    fn forward(&mut self, request: Request) {
        let Some(engine) = &mut self.engine else { return };
        if let Err(error) = engine.handle(request) {
            self.fail(&error);
        }
    }

    /// Deixa um motor com os ajustes de agora.
    fn prepare(&mut self) -> Result<(), Error> {
        if self.stale && self.engine.as_ref().is_some_and(|engine| !is_filming(engine)) {
            // ponytail: espera a cópia em curso antes de montar outro. Se incomodar, a subida é dois motores ao mesmo tempo.
            self.close_engine();
        }
        if self.engine.is_some() {
            return Ok(());
        }
        let temporary = self.places.temporary(&self.config);
        writable(&temporary)?;
        self.places.usable_videos(&self.config)?;
        let folders = Folders { temporary: Some(temporary), videos: None };
        let config = Config { folders, ..self.config.clone() };
        let new_path = self.new_path();
        let mut engine = (self.new_engine)(&config, new_path, self.sender.clone())?;
        engine.handle(Request::Mic(config.audio.microphone))?;
        (self.engine, self.stale) = (Some(engine), false);
        self.filmed = (self.monitor)(self.config.monitor.as_ref());
        Ok(())
    }

    /// A pasta é conferida a cada arquivo: num replay de horas o pendrive pode sair no meio.
    fn new_path(&self) -> NewPath {
        let (places, config, sender, named) = (self.places.clone(), self.config.clone(), self.sender.clone(), self.named.clone());
        let (game, beside) = (self.game.clone(), self.beside.clone());
        Box::new(move || {
            let (folder, chosen) = places.usable_videos(&config).unwrap_or_else(|_| (places.videos(&config), true));
            if !chosen {
                // Quem recebe é esta mesma thread, e ela só sai depois do motor.
                let _ = sender.send(Command::Tell(Notice::VideosFolderUnavailable));
            }
            let place = match lock(&beside).take() {
                Some(source) if chosen => GameFolder::of(&source, &folder),
                _ => GameFolder::open(&folder, game().as_deref(), config.look.language),
            };
            let path = place.new_file();
            lock(&named).clone_from(&path);
            path
        })
    }

    fn close_engine(&mut self) {
        let Some(mut engine) = self.engine.take() else { return };
        if let Err(error) = engine.handle(Request::Quit) {
            self.fail(&error);
        }
        engine.take_notices().into_iter().for_each(|notice| self.tell(notice));
        self.capture = engine.snapshot().capture;
        self.engine = Some(engine);
        self.take_thumbnails();
        self.engine = None;
        // A miniatura do que acabou de ser salvo não vale abrir a captura outra vez.
        self.thumbnails.clear();
    }

    fn step(&mut self) {
        let wanted = self.watching || !self.thumbnails.is_empty();
        if wanted && let Err(error) = self.prepare() {
            (self.watching, self.thumbnails) = (false, Vec::new());
            return self.fail(&error);
        }
        let Some(engine) = &mut self.engine else { return };
        match engine.step() {
            Ok(events) => self.hear(events),
            Err(error) => {
                let filming = is_filming(engine);
                self.fail(&error);
                if !filming {
                    return self.close_engine();
                }
            }
        }
        self.take_thumbnails();
        self.take_backdrop();
        self.count_frames();
        let keeps = self.watching && !self.stale || !self.thumbnails.is_empty();
        if self.engine.as_ref().is_some_and(Engine::is_idle) && !keeps {
            self.engine = None;
        }
    }

    fn hear(&mut self, events: Vec<Event>) {
        for event in events {
            match event {
                Event::Snapshot(snapshot) => self.capture = snapshot.capture,
                Event::Notice(notice) => self.tell(notice),
            }
        }
    }

    fn tell(&mut self, notice: Notice) {
        match &notice {
            Notice::MethodSwitched { monitor, from, to } => {
                tracing::info!("captura: de {from:?} para {to:?}");
                // A volta ao NvFBC é o esperado, e não apaga qual dos dois do Windows é a melhor reserva.
                if *to == Method::NvFbc {
                    return;
                }
                self.config.capture.last_good.insert(monitor.clone(), *to);
                self.save();
                // Ele cede a vez a cada janela protegida que aparece: diz isso uma vez só.
                if *from == Method::NvFbc {
                    // Desligado no driver, o aviso é outro, e diz o que fazer.
                    if self.fell_back.contains(&Notice::NvFbcOff) || self.fell_back.contains(&notice) {
                        return;
                    }
                    self.fell_back.push(notice.clone());
                }
            }
            Notice::ReplaySaved { path, .. } | Notice::RecordingSaved { path } => {
                match self.trims.iter().position(|(trimmed, _)| trimmed == path) {
                    Some(trim) => {
                        let (_, source) = self.trims.remove(trim);
                        // Quem não tem miniatura passa a falta adiante.
                        let _ = fs::copy(self.places.thumbnail(&source), self.places.thumbnail(path));
                    }
                    None => self.thumbnails.push((path.clone(), Instant::now())),
                }
            }
            Notice::EncoderFallback { .. } | Notice::NvFbcOff if self.fell_back.contains(&notice) => return,
            Notice::EncoderFallback { .. } | Notice::NvFbcOff => self.fell_back.push(notice.clone()),
            _ => {}
        }
        let mut update = self.update.lock().unwrap_or_else(PoisonError::into_inner);
        if update.notices.last() != Some(&notice) {
            update.notices.push(notice);
        }
        drop(update);
        (self.wake)();
    }

    fn fail(&mut self, error: &Error) {
        tracing::error!("{error}");
        self.tell(Notice::Failed { reason: error.to_string() });
    }

    fn save(&mut self) {
        if let Err(error) = self.settings.save(&self.config) {
            self.fail(&error.into());
        }
    }

    /// O PNG é feito em outra thread: ele demora mais que um quadro, e a gravação não espera.
    fn take_thumbnails(&mut self) {
        let (Some(engine), false) = (&mut self.engine, self.thumbnails.is_empty()) else { return };
        match engine.picture() {
            Ok(Some(frame)) => {
                for (video, _) in mem::take(&mut self.thumbnails) {
                    let (frame, places) = (frame.clone(), self.places.clone());
                    self.saving.retain(|thread| !thread.is_finished());
                    self.saving.push(thread::spawn(move || keep_thumbnail(&video, &frame, &places)));
                }
            }
            _ => self.thumbnails.retain(|(_, asked)| asked.elapsed() <= THUMBNAIL_LIMIT),
        }
    }

    fn take_backdrop(&mut self) {
        let due = self.backdrop_at.is_none_or(|at| at.elapsed() >= BACKDROP_EVERY);
        let (Some(engine), true) = (&mut self.engine, self.watching && due) else { return };
        self.backdrop_at = Some(Instant::now());
        let image = engine.picture().and_then(|frame| frame.map(|frame| library::picture(&frame, BACKDROP)).transpose());
        match image {
            Ok(Some(image)) => {
                self.update.lock().unwrap_or_else(PoisonError::into_inner).backdrop = Some(Arc::new(image));
                (self.wake)();
            }
            Ok(None) => {}
            Err(error) => tracing::debug!("fundo da sobreposição: {error}"),
        }
    }

    fn count_frames(&mut self) {
        let Some(engine) = self.engine.as_ref().filter(|engine| is_filming(engine)) else {
            (self.counted, self.capture_fps) = (None, None);
            return;
        };
        let frames = engine.snapshot().frames;
        let (since, before) = *self.counted.get_or_insert((Instant::now(), frames));
        let passed = since.elapsed();
        if passed >= Duration::from_secs(1) {
            // Quadro repetido que o codificador recusou conta como repetido e não como codificado.
            let fresh = |frames: FrameCount| frames.encoded.saturating_sub(frames.repeated);
            self.capture_fps = Some((fresh(frames).saturating_sub(fresh(before)) as f64 / passed.as_secs_f64()).round() as u32);
            self.counted = Some((Instant::now(), frames));
        }
    }

    fn snapshot(&self) -> Snapshot {
        let snapshot = self.engine.as_ref().map(Engine::snapshot);
        let mut snapshot = snapshot.unwrap_or_else(|| Snapshot { capture: self.capture.clone(), ..Default::default() });
        snapshot.capture.choice = self.config.capture.choice;
        snapshot.config = self.config.clone();
        snapshot
    }

    fn publish(&mut self) {
        let snapshot = self.snapshot();
        // Quadro codificado e fração de segundo não aparecem em lugar nenhum: não acordam a interface 60 vezes por segundo.
        let whole = |tick: Option<i64>| tick.map(|tick| tick / SECOND);
        let visible = Snapshot {
            replay: whole(snapshot.replay),
            recording: whole(snapshot.recording),
            frames: FrameCount::default(),
            ..snapshot.clone()
        };
        {
            let mut update = self.update.lock().unwrap_or_else(PoisonError::into_inner);
            update.snapshot = snapshot;
            update.capture_fps = self.capture_fps;
        }
        if self.shown.as_ref() != Some(&visible) {
            self.shown = Some(visible);
            (self.wake)();
        }
    }
}

fn is_filming(engine: &Engine) -> bool {
    let snapshot = engine.snapshot();
    snapshot.replay.is_some() || snapshot.recording.is_some()
}

/// Os ajustes que só valem montando o motor de novo. O resto fica igual nos dois lados da comparação.
fn built_from(config: &Config) -> Config {
    Config {
        capture: CaptureConfig::default(),
        replay_on: false,
        audio: AudioConfig { separate_tracks: config.audio.separate_tracks, ..Default::default() },
        hotkeys: Hotkeys::new(),
        indicators: Indicators::default(),
        look: Look::default(),
        ..config.clone()
    }
}

/// Sem miniatura a galeria mostra um ícone. Não vale um aviso no meio do jogo.
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep_thumbnail(video: &Path, frame: &Frame, places: &Places) {
    let saved = library::picture(frame, THUMBNAIL).and_then(|image| library::save_png(&places.thumbnail(video), &image));
    saved.unwrap_or_else(|error| tracing::warn!("miniatura: {error}"));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{
        path::Path,
        sync::atomic::{AtomicBool, AtomicU32, Ordering},
    };

    use rewindeck_core::contract::{Method, MethodChoice, RestartReason};
    use rewindeck_engine::{
        mp4, recording,
        sim::TestEncoder,
        sources::{Encoder, Image},
    };
    use tempfile::TempDir;

    use super::*;
    use crate::demo::{self, MONITOR};

    const LIMIT: Duration = Duration::from_secs(60);

    /// O aplicativo sem janela: a ponte, o motor de verdade e a captura simulada.
    struct Desk {
        bridge: Bridge,
        folder: Arc<TempDir>,
        hole: Arc<AtomicBool>,
        /// A thread do motor para por mais que o salto de relógio, que é o que ela sente quando o computador dorme.
        nap: Arc<AtomicBool>,
        /// Quantas vezes o motor nasceu.
        engines: Arc<AtomicU32>,
        /// O nome do monitor principal. O escolhido, na simulação, tem o nome do aparelho.
        monitor: Arc<Mutex<String>>,
        notices: Vec<Notice>,
    }

    impl Desk {
        fn new(change: impl FnOnce(&mut Config)) -> Self {
            let folder = Arc::new(tempfile::tempdir().unwrap());
            let mut config = Config { fps: 30, replay_seconds: 15, ..Default::default() };
            change(&mut config);
            Settings::new(&Places::inside(folder.path()).settings).save(&config).unwrap();
            Self::open(folder)
        }

        /// Outra abertura do programa na mesma pasta.
        fn open(folder: Arc<TempDir>) -> Self {
            let (hole, nap, engines) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
            let sleepy = nap.clone();
            let monitor = Arc::new(Mutex::new(MONITOR.to_owned()));
            let plugged = monitor.clone();
            let (mut new_engine, born) = (demo::new_engine((64, 48), hole.clone()), engines.clone());
            let bridge = Bridge::start(Setup {
                settings: Settings::new(&Places::inside(folder.path()).settings).load(),
                places: Places::inside(folder.path()),
                new_engine: Box::new(move |config, new_path, sender| {
                    born.fetch_add(1, Ordering::SeqCst);
                    new_engine(config, new_path, sender)
                }),
                game: Arc::new(|| Some("Estrada: Infinita".into())),
                monitor: Box::new(move |choice| {
                    let name = choice.map_or_else(|| lock(&plugged).clone(), |choice| choice.id.clone());
                    Some((name, (64, 48)))
                }),
                wake: Box::new(move || {
                    if sleepy.swap(false, Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(2_500));
                    }
                }),
            });
            Self { bridge, folder, hole, nap, engines, monitor, notices: Vec::new() }
        }

        fn ask(&self, request: Request) {
            self.bridge.send(Command::Request(request));
        }

        fn places(&self) -> Places {
            Places::inside(self.folder.path())
        }

        fn saved_config(&self) -> Config {
            Settings::new(&self.places().settings).load().0
        }

        fn wait<T>(&mut self, what: &str, mut find: impl FnMut(&mut Vec<Notice>, &Update) -> Option<T>) -> T {
            let since = Instant::now();
            loop {
                let update = self.bridge.take();
                self.notices.extend(update.notices.iter().cloned());
                if let Some(found) = find(&mut self.notices, &update) {
                    return found;
                }
                assert!(since.elapsed() < LIMIT, "não chegou: {what}. Avisos: {:?}, estado: {:?}", self.notices, update.snapshot);
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn wait_for(&mut self, notice: &Notice) {
            self.wait(&format!("{notice:?}"), |notices, _| notices.iter().position(|seen| seen == notice).map(|at| notices.remove(at)));
        }

        fn video(&mut self) -> PathBuf {
            self.wait("vídeo", |notices, _| {
                let at = notices.iter().position(|notice| matches!(notice, Notice::RecordingSaved { .. } | Notice::ReplaySaved { .. }))?;
                let (Notice::RecordingSaved { path } | Notice::ReplaySaved { path, .. }) = notices.remove(at) else { return None };
                Some(path)
            })
        }

        fn wait_recording(&mut self, ticks: i64) {
            self.wait("tempo de gravação", |_, update| (update.snapshot.recording >= Some(ticks)).then_some(()));
        }
    }

    fn length(path: &Path) -> f64 {
        let summary = mp4::inspect(path).unwrap();
        assert!(!summary.fragmented, "{}", path.display());
        summary.length().unwrap() as f64 / SECOND as f64
    }

    /// O que um processo morto deixa: três segundos gravados, sem terminar o arquivo e sem a trava.
    fn interrupted(path: &Path) {
        let mut encoder = TestEncoder::new((64, 48), 30);
        let mut writer = mp4::Writer::new(recording::create(path).unwrap(), &encoder.codec(), 30, &[], 0).unwrap();
        let frame = Frame { width: 64, height: 48, at: 0, image: Image::Nv12(vec![128; 64 * 48 * 3 / 2].into()) };
        for index in 0..90 {
            for packet in encoder.encode(&frame, index, index % 30 == 0).unwrap() {
                writer.push(&packet).unwrap();
            }
        }
    }

    #[test]
    fn a_shortcut_survives_a_change_made_on_an_old_picture_and_the_next_opening() {
        let desk = Desk::new(|_| ());
        let seen = desk.bridge.take().snapshot.config;
        let mut wanted = seen.clone();
        let end = rewindeck_core::hotkeys::Combo { control: false, alt: false, shift: false, key: "End".into() };
        wanted.hotkeys.insert(Action::SaveReplay, end.clone());
        for wanted in [wanted, Config { bitrate_mbps: 77, ..seen.clone() }] {
            desk.bridge.send(Change::command(&seen, Request::Apply(Box::new(wanted))));
        }
        let folder = desk.folder.clone();
        drop(desk);
        let saved = Desk::open(folder).saved_config();
        assert_eq!((saved.bitrate_mbps, &saved.hotkeys[&Action::SaveReplay]), (77, &end));
    }

    #[test]
    fn the_replay_left_on_comes_back_and_the_one_turned_off_does_not() {
        let mut desk = Desk::new(|_| ());
        let stale = desk.bridge.take().snapshot.config;
        desk.ask(Request::ReplayOn);
        desk.wait_for(&Notice::ReplayOn);
        // Um ajuste que partiu de um retrato antigo não desfaz a escolha.
        desk.ask(Request::Apply(Box::new(stale)));
        let folder = desk.folder.clone();
        drop(desk);

        let mut desk = Desk::open(folder.clone());
        desk.wait_for(&Notice::ReplayOn);
        assert!(desk.saved_config().replay_on, "sair com ele ligado não é desligar");
        desk.ask(Request::ReplayOff);
        desk.wait_for(&Notice::ReplayOff);
        drop(desk);

        let desk = Desk::open(folder);
        assert!(!desk.saved_config().replay_on);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(desk.engines.load(Ordering::SeqCst), 0, "o motor nem nasce");
    }

    #[test]
    fn coming_back_insists_while_the_computer_is_still_starting() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let config = Config { fps: 30, replay_seconds: 15, replay_on: true, ..Default::default() };
        let (tries, mut new_engine) = (Arc::new(AtomicU32::new(0)), demo::new_engine((64, 48), Arc::default()));
        let count = tries.clone();
        let bridge = Bridge::start(Setup {
            settings: (config, None),
            places,
            new_engine: Box::new(move |config, new_path, sender| {
                if count.fetch_add(1, Ordering::SeqCst) < 2 {
                    return Err(Error::Encoder("a placa ainda não respondeu".into()));
                }
                new_engine(config, new_path, sender)
            }),
            game: Arc::new(|| None),
            monitor: Box::new(|_| None),
            wake: Box::new(|| ()),
        });
        let (since, mut notices) = (Instant::now(), Vec::new());
        while !notices.contains(&Notice::ReplayOn) {
            assert!(since.elapsed() < LIMIT, "{notices:?}");
            notices.extend(bridge.take().notices);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        assert_eq!(notices, [Notice::ReplayOn], "as tentativas não viram aviso");
    }

    #[test]
    fn every_request_reaches_the_engine_and_every_answer_comes_back() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::SaveReplay);
        desk.wait_for(&Notice::ReplayOff);
        assert_eq!(desk.engines.load(Ordering::SeqCst), 0);

        desk.ask(Request::ReplayOn);
        desk.wait_for(&Notice::ReplayOn);
        desk.bridge.send(Command::Toggle(Action::Record));
        desk.wait_for(&Notice::RecordingStarted);
        desk.wait_recording(2 * SECOND);
        desk.ask(Request::SaveReplay);
        let replay = desk.video();
        desk.bridge.send(Command::Toggle(Action::Record));
        let recording = desk.video();
        desk.ask(Request::Trim { source: recording.clone(), from: SECOND, to: 2 * SECOND });
        let trimmed = desk.video();
        desk.bridge.send(Command::Toggle(Action::Microphone));
        desk.wait_for(&Notice::Microphone { on: true });
        desk.bridge.send(Command::Toggle(Action::FpsCounter));
        desk.wait("contador", |_, update| (update.snapshot.config.indicators.fps == Some(Corner::TopRight)).then_some(()));
        let fps = desk.wait("quadros da captura", |_, update| update.capture_fps);
        assert!((1..=31).contains(&fps), "{fps}");
        desk.ask(Request::ReplayOff);
        desk.wait_for(&Notice::ReplayOff);
        assert_eq!(desk.engines.load(Ordering::SeqCst), 1);
        desk.bridge.finish();

        assert!(length(&replay) >= 1.0 && length(&recording) >= 2.0);
        // Do quadro-chave anterior, que está a menos de um segundo do começo pedido.
        assert!((0.9..2.1).contains(&length(&trimmed)), "{}", length(&trimmed));
        let videos = desk.places().videos(&Config::default());
        let listed = library::list(&videos, &desk.places()).unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|video| video.game.as_deref() == Some("Estrada Infinita")), "{listed:?}");
        for path in [&replay, &recording, &trimmed] {
            let video = listed.iter().find(|video| video.path == *path).unwrap();
            assert!(video.state == rewindeck_ui::VideoState::Ready && video.thumbnail.is_some(), "{video:?}");
        }
        let thumbnail = |path: &Path| fs::read(desk.places().thumbnail(path)).unwrap();
        assert!(thumbnail(&trimmed) == thumbnail(&recording), "o corte tem a cara do vídeo de origem");
        let saved = desk.saved_config();
        assert!(saved.audio.microphone && saved.indicators.fps.is_some());
        assert_eq!(fs::read_dir(desk.places().temporary(&saved)).unwrap().count(), 0, "o replay não deixa sobra");
    }

    #[test]
    fn another_main_monitor_gets_a_new_engine_and_nothing_is_turned_off() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::ReplayOn);
        desk.wait_for(&Notice::ReplayOn);
        desk.ask(Request::StartRecording);
        desk.wait_for(&Notice::RecordingStarted);
        desk.wait_recording(SECOND);
        *lock(&desk.monitor) = "OUTRO".into();
        let first = desk.video();
        desk.wait_for(&Notice::RecordingStarted);
        desk.wait_for(&Notice::ReplayOn);
        desk.wait_recording(SECOND);
        desk.ask(Request::StopRecording);
        let second = desk.video();
        assert!(first != second && length(&first) >= 1.0 && length(&second) >= 1.0);
        assert_eq!(desk.engines.load(Ordering::SeqCst), 2);
        assert!(desk.saved_config().replay_on);
    }

    #[test]
    fn choosing_a_monitor_moves_the_replay_to_it() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::ReplayOn);
        desk.wait_for(&Notice::ReplayOn);
        let choice = MonitorChoice { id: "SALA".into(), name: "Sala".into() };
        let config = Config { monitor: Some(choice.clone()), ..desk.saved_config() };
        desk.ask(Request::Apply(Box::new(config)));
        desk.wait_for(&Notice::ReplayOn);
        assert_eq!(desk.engines.load(Ordering::SeqCst), 2);
        let saved = desk.saved_config();
        assert_eq!((saved.monitor, saved.replay_on), (Some(choice), true));
    }

    #[test]
    fn the_diagnostics_button_switches_the_method_of_the_engine() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::StartRecording);
        let method =
            |method: Method| move |_: &mut Vec<Notice>, update: &Update| (update.snapshot.capture.method == Some(method)).then_some(());
        desk.wait("começo no WGC", method(Method::Wgc));
        desk.ask(Request::SwitchMethod(MethodChoice::Fixed(Method::Dda)));
        desk.wait("troca", method(Method::Dda));
        desk.wait_for(&Notice::MethodSwitched { monitor: MONITOR.into(), from: Method::Wgc, to: Method::Dda });
        assert_eq!(desk.saved_config().capture.choice, MethodChoice::Fixed(Method::Dda));
        desk.ask(Request::SwitchMethod(MethodChoice::Fixed(Method::Wgc)));
        desk.wait("volta", method(Method::Wgc));
        desk.ask(Request::SwitchMethod(MethodChoice::Auto));
        desk.wait("automático", |_, update| (update.snapshot.capture.choice == MethodChoice::Auto).then_some(()));
        desk.ask(Request::StopRecording);
        desk.video();
    }

    /// Critério 13 no aplicativo.
    #[test]
    fn a_computer_that_slept_closes_the_video_and_goes_on_in_another() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::ReplayOn);
        desk.ask(Request::StartRecording);
        desk.wait_recording(SECOND);
        desk.nap.store(true, Ordering::SeqCst);
        desk.wait_for(&Notice::Restarted { reason: RestartReason::ClockJumped });
        let before = desk.video();
        desk.wait_recording(SECOND);
        desk.ask(Request::SaveReplay);
        let replay = desk.video();
        desk.ask(Request::StopRecording);
        let after = desk.video();
        assert_ne!(before, after);
        for path in [&before, &replay, &after] {
            assert!((0.5..4.0).contains(&length(path)), "{} s em {}", length(path), path.display());
        }
        assert_eq!(desk.engines.load(Ordering::SeqCst), 1);
    }

    /// Critério 15h no aplicativo.
    #[test]
    fn the_method_that_worked_is_the_first_one_next_time() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::StartRecording);
        desk.wait_recording(SECOND);
        desk.hole.store(true, Ordering::SeqCst);
        let switched = Notice::MethodSwitched { monitor: MONITOR.into(), from: Method::Wgc, to: Method::Dda };
        desk.wait_for(&switched);
        // Um ajuste feito com o retrato de antes da troca não pode apagar o que ela ensinou.
        desk.ask(Request::Apply(Box::new(Config { fps: 30, ..Default::default() })));
        desk.ask(Request::StopRecording);
        desk.video();
        desk.bridge.finish();
        assert_eq!(desk.saved_config().capture.last_good.get(MONITOR), Some(&Method::Dda));

        let mut again = Desk::open(desk.folder.clone());
        again.ask(Request::StartRecording);
        again.wait_recording(SECOND);
        assert_eq!(again.bridge.take().snapshot.capture.method, Some(Method::Dda));
        assert!(!again.notices.contains(&switched), "já começa no método bom, sem trocar");
    }

    /// Critérios 40 e 41 no aplicativo.
    #[test]
    fn opening_repairs_what_died_and_leaves_alone_who_still_records() {
        let mut other = Desk::new(|_| ());
        other.ask(Request::ReplayOn);
        other.ask(Request::StartRecording);
        other.wait_for(&Notice::ReplayOn);
        other.wait_recording(3 * SECOND);
        let videos = other.places().videos(&Config::default());
        let recording = fs::read_dir(videos.join("Estrada Infinita")).unwrap().next().unwrap().unwrap().path();
        // No Windows a trava não deixa copiar a gravação viva, então a do processo morto é escrita à parte.
        let dead = videos.join("Rewindeck 2026-01-01 00.00.00.mp4");
        interrupted(&dead);
        assert!(mp4::inspect(&dead).unwrap().fragmented);
        let foreign = videos.join("Férias.mp4");
        fs::copy(&dead, &foreign).unwrap();
        let before = fs::read(&foreign).unwrap();
        let temporary = other.places().temporary(&Config::default());
        let live = fs::read_dir(&temporary).unwrap().next().unwrap().unwrap().path();

        let mut desk = Desk::open(other.folder.clone());
        desk.wait("conserto", |_, _| mp4::inspect(&dead).is_ok_and(|summary| !summary.fragmented).then_some(()));
        assert!(length(&dead) > 1.0);
        assert!(fs::read(&foreign).unwrap() == before, "arquivo com outro nome não é nosso");
        assert!(live.exists(), "o replay de quem está vivo fica");
        let state =
            |path: &Path| library::list(&videos, &desk.places()).unwrap().into_iter().find(|video| video.path == *path).unwrap().state;
        assert_eq!(state(&recording), rewindeck_ui::VideoState::Recording);

        other.wait_recording(5 * SECOND);
        other.ask(Request::StopRecording);
        assert_eq!(other.video(), recording);
        let summary = mp4::inspect(&recording).unwrap();
        assert!(length(&recording) >= 5.0);
        let skipped = other.bridge.take().snapshot.frames.skipped;
        assert!(summary.frames + skipped >= 150, "{} quadros e {skipped} pulados", summary.frames);
    }

    #[test]
    fn a_missing_videos_folder_sends_the_video_to_the_default_one() {
        let blocked = tempfile::tempdir().unwrap();
        let file = blocked.path().join("arquivo");
        fs::write(&file, "").unwrap();
        let mut desk = Desk::new(|config| config.folders.videos = Some(file.join("clipes")));
        desk.ask(Request::StartRecording);
        desk.wait_for(&Notice::VideosFolderUnavailable);
        desk.wait_recording(SECOND / 2);
        desk.ask(Request::StopRecording);
        assert_eq!(desk.video().parent(), Some(desk.places().videos(&Config::default()).join("Estrada Infinita").as_path()));
    }

    /// Mudar a qualidade com o motor parado vale na gravação seguinte.
    #[test]
    fn new_settings_are_in_the_next_recording() {
        let mut desk = Desk::new(|_| ());
        desk.ask(Request::StartRecording);
        desk.wait_recording(SECOND);
        desk.ask(Request::StopRecording);
        let first = desk.video();
        let config = Config { fps: 10, ..desk.bridge.take().snapshot.config };
        desk.ask(Request::Apply(Box::new(config)));
        desk.ask(Request::StartRecording);
        desk.wait_recording(SECOND);
        desk.ask(Request::StopRecording);
        let second = desk.video();
        let rate = |path: &Path| mp4::inspect(path).unwrap().frames as f64 / length(path);
        assert!((rate(&first), rate(&second)).0 > 15.0 && (9.0..11.0).contains(&rate(&second)), "{} e {}", rate(&first), rate(&second));
    }

    #[test]
    fn a_picture_for_the_overlay_does_not_need_a_recording() {
        let mut desk = Desk::new(|_| ());
        desk.bridge.send(Command::Watch(true));
        desk.wait("fundo e comparação", |_, update| {
            (update.backdrop.is_some() && update.snapshot.capture.probes.is_some() && update.snapshot.replay.is_none()).then_some(())
        });
        desk.bridge.send(Command::Watch(false));
        desk.bridge.finish();
        assert!(
            !desk.places().videos(&Config::default()).exists()
                || library::list(&desk.places().videos(&Config::default()), &desk.places()).unwrap().is_empty()
        );
    }
}
