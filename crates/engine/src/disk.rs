//! A thread dona dos arquivos. O que espera por ela é contado em bytes, e pacote codificado nunca é descartado.
//!
//! Salvar o replay e cortar um vídeo copiam gigabytes: ficam numa segunda thread, que para enquanto a primeira está atrasada.

use std::{
    collections::VecDeque,
    fs::File,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
};

use rewindeck_core::contract::{Error, Packet, Tick, Track};

use crate::{
    partial::Partial,
    recording::{self, Recording, Start},
    replay::{self, Opening, Replay},
    sources::Output,
};

/// Dez segundos de vídeo a 100 Mbps.
const LIMIT: usize = 128 << 20;

pub type OpenFile = Box<dyn FnMut(&Path) -> io::Result<Box<dyn Output>> + Send>;
pub type FreeSpace = Box<dyn FnMut(&Path) -> io::Result<u64> + Send>;

/// Onde os vídeos são escritos, quanto cabe lá e quanto pode esperar na memória.
pub struct Storage {
    /// Abre um vídeo, já com a trava.
    pub open: OpenFile,
    /// Abre um trecho do replay. Sem trava, porque no Windows ela impediria o salvamento de ler.
    pub segment: OpenFile,
    /// Bytes livres no disco de uma pasta.
    pub free: FreeSpace,
    /// Em bytes. Acima de três quartos disto o motor pula quadros; no limite, espera. Acima da metade, as cópias param.
    pub limit: usize,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            open: Box::new(recording::create),
            segment: Box::new(|path| Ok(Box::new(File::create_new(path)?))),
            free: Box::new(|folder| fs4::available_space(folder)),
            limit: LIMIT,
        }
    }
}

pub(crate) enum Job {
    Start(Start),
    Packet {
        packet: Packet,
        recording: bool,
        replay: bool,
    },
    Finish(Tick),
    OpenReplay(Opening),
    CloseReplay,
    /// O instante do começo é o do corte.
    SaveReplay(Start),
    /// Um salvamento não deu certo: o que ele levaria volta a valer.
    ForgetSaved,
    Copy(Copying),
}

/// Trabalho da segunda thread. Recebe a pausa que cede a vez à gravação.
pub(crate) type Copying = Box<dyn FnOnce(&mut dyn FnMut()) -> Outcome + Send>;

pub(crate) enum Outcome {
    Started,
    Saved(PathBuf),
    /// A gravação deste caminho acabou. Sem caminho quando a própria thread de escrita parou.
    Failed(Option<PathBuf>, Error),
    ReplayStarted,
    /// O replay desligou sozinho.
    ReplayEnded,
    ReplaySaved(PathBuf, Tick),
    /// Sem erro quando o motivo já foi contado, como a falta de espaço.
    ReplayNotSaved(Option<Error>),
    NoSpace {
        needed: u64,
        free: u64,
    },
    /// Não deu certo, e o que estava ligado continua.
    Refused(Error),
}

#[derive(Default)]
struct State {
    jobs: VecDeque<Job>,
    /// Pacotes na fila e o que está sendo escrito agora.
    bytes: usize,
    working: bool,
    /// Cópias pedidas que ainda não acabaram.
    copies: usize,
    closed: bool,
    outcomes: Vec<Outcome>,
}

#[derive(Default)]
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

impl Queue {
    /// Nenhum código que possa falhar roda com o estado na mão, então um `Mutex` envenenado continua valendo.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_while(&self, condition: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        self.changed.wait_while(self.lock(), |state| condition(state)).unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    /// O próximo trabalho, ou `None` quando a fila foi fechada e já não tem nada.
    fn next(&self) -> Option<Job> {
        let mut state = self.wait_while(|state| state.jobs.is_empty() && !state.closed);
        let job = state.jobs.pop_front();
        state.working = job.is_some();
        job
    }
}

/// Largar espera a fila e as cópias, sem finalizar a gravação aberta.
pub(crate) struct Disk {
    queue: Arc<Queue>,
    limit: usize,
    threads: Vec<JoinHandle<()>>,
}

impl Disk {
    pub fn new(storage: Storage) -> Self {
        let limit = storage.limit;
        let queue = Arc::new(Queue::default());
        let (copies, pending) = mpsc::channel();
        let shared = queue.clone();
        let writer = thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| work(&shared, storage, copies)));
            if result.is_err() {
                tracing::error!("a escrita parou por um defeito");
            }
            // Fechada antes da hora, a fila avisa o motor em `outcomes`. Sem isto ele esperaria para sempre.
            shared.update(|state| {
                let outcomes = std::mem::take(&mut state.outcomes);
                *state = State { closed: true, copies: state.copies, outcomes, ..Default::default() };
            });
        });
        let shared = queue.clone();
        let copier = thread::spawn(move || copy(&shared, limit, pending));
        Self { queue, limit, threads: vec![writer, copier] }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Bytes que ainda não chegaram ao arquivo.
    pub fn waiting(&self) -> usize {
        self.queue.lock().bytes
    }

    /// Nada na fila, nada sendo escrito, nenhuma cópia em curso e nenhuma notícia por contar.
    pub fn is_idle(&self) -> bool {
        let state = self.queue.lock();
        state.jobs.is_empty() && !state.working && state.copies == 0 && state.outcomes.is_empty()
    }

    /// Vídeo espera se a fila está no limite. Som e pedidos passam sempre.
    pub fn send(&self, job: Job) {
        let size = size(&job);
        let video = matches!(&job, Job::Packet { packet, .. } if packet.track == Track::Video);
        // Um pacote maior que o limite inteiro ainda passa, sozinho.
        let mut state = self.queue.wait_while(|state| video && !state.closed && state.bytes > 0 && state.bytes + size > self.limit);
        if state.closed {
            return;
        }
        state.bytes += size;
        state.jobs.push_back(job);
        drop(state);
        self.queue.changed.notify_all();
    }

    /// Espera a fila esvaziar.
    pub fn drain(&self) {
        drop(self.queue.wait_while(|state| !state.closed && (state.working || !state.jobs.is_empty())));
    }

    /// Espera a fila esvaziar e as cópias acabarem.
    pub fn finish(&self) {
        self.drain();
        drop(self.queue.wait_while(|state| state.copies > 0));
    }

    /// O que aconteceu desde a última pergunta.
    pub fn outcomes(&self) -> Vec<Outcome> {
        let mut state = self.queue.lock();
        let mut outcomes = std::mem::take(&mut state.outcomes);
        if state.closed {
            outcomes.push(Outcome::Failed(None, io::Error::other("a escrita parou por um defeito").into()));
        }
        outcomes
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        self.queue.update(|state| state.closed = true);
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                tracing::error!("uma thread do disco caiu");
            }
        }
    }
}

fn size(job: &Job) -> usize {
    if let Job::Packet { packet, .. } = job { packet.data.len() } else { 0 }
}

fn work(queue: &Queue, storage: Storage, copies: mpsc::Sender<Copying>) {
    let mut writer = Writer { queue, copies, storage, recording: None, replay: None, outcomes: Vec::new() };
    while let Some(job) = queue.next() {
        let size = size(&job);
        writer.run(job);
        queue.update(|state| {
            state.bytes -= size;
            state.working = false;
            state.outcomes.append(&mut writer.outcomes);
        });
    }
}

/// Uma cópia por vez, e só enquanto a fila de escrita está abaixo da metade do limite.
///
/// ponytail: se o disco nunca dá conta da gravação, a cópia só termina depois dela. A subida é dividir a vez por tempo.
fn copy(queue: &Queue, limit: usize, pending: mpsc::Receiver<Copying>) {
    let mut pause = || drop(queue.wait_while(|state| !state.closed && state.bytes > limit / 2));
    for copying in pending {
        let outcome = catch_unwind(AssertUnwindSafe(|| copying(&mut pause)))
            .unwrap_or_else(|_| Outcome::Refused(io::Error::other("a cópia parou por um defeito").into()));
        queue.update(|state| {
            state.copies -= 1;
            state.outcomes.push(outcome);
        });
    }
}

struct Writer<'a> {
    queue: &'a Queue,
    copies: mpsc::Sender<Copying>,
    storage: Storage,
    recording: Option<Recording>,
    replay: Option<(Opening, Replay)>,
    outcomes: Vec<Outcome>,
}

impl Writer<'_> {
    fn run(&mut self, job: Job) {
        match job {
            Job::Start(start) => self.start(start),
            Job::Packet { packet, recording, replay } => {
                if recording {
                    self.record(&packet);
                }
                if replay {
                    self.keep(&packet);
                }
            }
            Job::Finish(end) => match self.recording.as_mut().map(|recording| recording.finish(end)) {
                Some(Ok(())) => self.outcomes.extend(self.recording.take().map(|recording| Outcome::Saved(recording.path().to_owned()))),
                Some(Err(error)) => self.fail(error),
                None => {}
            },
            Job::OpenReplay(opening) => self.open_replay(opening),
            Job::CloseReplay => self.replay = None,
            Job::SaveReplay(start) => match self.save(start) {
                Ok(Some(copying)) => self.copy(copying),
                Ok(None) => {}
                Err(error) => self.outcomes.push(Outcome::ReplayNotSaved(Some(context("salvar o replay", error)))),
            },
            Job::ForgetSaved => {
                if let Some((_, replay)) = &mut self.replay {
                    replay.forget_saved();
                }
            }
            Job::Copy(copying) => self.copy(copying),
        }
    }

    fn start(&mut self, start: Start) {
        let path = start.path.clone();
        let opened = (self.storage.open)(&path).map_err(Error::from).and_then(|output| Recording::create(start, output));
        self.outcomes.push(match opened {
            Ok(recording) => {
                self.recording = Some(recording);
                Outcome::Started
            }
            Err(error) => Outcome::Failed(Some(path), error),
        });
    }

    fn record(&mut self, packet: &Packet) {
        if let Some(Err(error)) = self.recording.as_mut().map(|recording| recording.push(packet)) {
            self.fail(error);
        }
    }

    /// A gravação acaba aqui, com o que já estava no disco. O resto da fila dela é ignorado.
    fn fail(&mut self, error: Error) {
        let Some(recording) = self.recording.take() else { return };
        let path = recording.path().to_owned();
        if let Err(second) = recording.rescue() {
            tracing::error!("a gravação ficou interrompida: {second}");
        }
        self.outcomes.push(Outcome::Failed(Some(path), error));
    }

    fn open_replay(&mut self, opening: Opening) {
        // O anterior devolve o espaço antes da conta.
        self.replay = None;
        let opened = match (self.storage.free)(&opening.temporary) {
            Ok(free) if free < opening.needed => {
                self.outcomes.extend([Outcome::NoSpace { needed: opening.needed, free }, Outcome::ReplayEnded]);
                return;
            }
            Ok(_) => Replay::open(&opening),
            Err(error) => Err(error),
        };
        match opened {
            Ok(replay) => {
                self.replay = Some((opening, replay));
                self.outcomes.push(Outcome::ReplayStarted);
            }
            Err(error) => self.outcomes.extend([Outcome::Refused(context("ligar o replay", error.into())), Outcome::ReplayEnded]),
        }
    }

    fn keep(&mut self, packet: &Packet) {
        let Some((opening, replay)) = &mut self.replay else { return };
        let Err(error) = replay.push(packet, &mut self.storage.segment) else { return };
        let (needed, temporary) = (opening.needed, opening.temporary.clone());
        // Os trechos saem do disco antes da conta que vai para o aviso.
        self.replay = None;
        let full = matches!(&error, Error::Io(error) if error.kind() == io::ErrorKind::StorageFull);
        let free = if full { (self.storage.free)(&temporary).ok() } else { None };
        let reason = match free {
            Some(free) => Outcome::NoSpace { needed, free },
            None => Outcome::Refused(context("o replay parou", error)),
        };
        self.outcomes.extend([reason, Outcome::ReplayEnded]);
    }

    /// Corta agora e deixa a cópia pronta para a outra thread. O arquivo nasce aqui, então o nome já é dele.
    fn save(&mut self, start: Start) -> Result<Option<Copying>, Error> {
        let cut = self.replay.as_ref().and_then(|(_, replay)| replay.cut());
        let cut = cut.ok_or_else(|| io::Error::other("ainda não há nada gravado"))?;
        let needed = replay::space(&cut);
        let folder = start.path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let free = (self.storage.free)(folder)?;
        if free < needed {
            self.outcomes.extend([Outcome::NoSpace { needed, free }, Outcome::ReplayNotSaved(None)]);
            return Ok(None);
        }
        let partial = Partial::create(&start.path, &mut self.storage.open)?;
        if let Some((_, replay)) = &mut self.replay {
            replay.mark_saved(cut.start + cut.length);
        }
        Ok(Some(Box::new(move |pause| match replay::save(&cut, &start, partial, pause) {
            Ok(path) => Outcome::ReplaySaved(path, cut.length),
            Err(error) => Outcome::ReplayNotSaved(Some(context("salvar o replay", error))),
        })))
    }

    fn copy(&self, copying: Copying) {
        self.queue.update(|state| state.copies += 1);
        // A outra thread só acaba depois desta, então o envio não falha.
        let _ = self.copies.send(copying);
    }
}

/// O que se tentava fazer, para o erro não chegar à pessoa sem assunto.
pub(crate) fn context(doing: &str, error: Error) -> Error {
    match error {
        Error::Io(error) => io::Error::new(error.kind(), format!("{doing}: {error}")).into(),
        error => error,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };

    use rewindeck_core::contract::Codec;

    use super::*;
    use crate::sources::CodecConfig;

    fn start() -> Job {
        let video = CodecConfig { codec: Codec::H264, width: 64, height: 48, parameter_sets: Vec::new() };
        Job::Start(Start { path: "nunca.mp4".into(), video, fps: 60, sound: Vec::new(), at: 0 })
    }

    fn packet(track: Track) -> Job {
        let packet = Packet { track, pts: 0, duration: 0, key: true, data: vec![0; 3_000] };
        Job::Packet { packet, recording: true, replay: false }
    }

    #[test]
    fn at_the_limit_video_waits_and_sound_does_not() {
        let (release, gate) = mpsc::channel::<()>();
        let open = move |_: &Path| {
            let _ = gate.recv();
            Err(io::ErrorKind::PermissionDenied.into())
        };
        let disk = Disk::new(Storage { open: Box::new(open), limit: 10_000, ..Default::default() });
        disk.send(start());
        (0..3).for_each(|_| disk.send(packet(Track::Video)));
        thread::scope(|scope| {
            let blocked = scope.spawn(|| disk.send(packet(Track::Video)));
            disk.send(packet(Track::System));
            thread::sleep(Duration::from_millis(100));
            assert!(!blocked.is_finished());
            assert_eq!(disk.waiting(), 12_000);
            release.send(()).unwrap();
        });
        disk.drain();
        assert_eq!(disk.waiting(), 0);
        assert!(matches!(&disk.outcomes()[..], [Outcome::Failed(Some(_), Error::Io(_))]));
    }

    #[test]
    fn a_copy_stops_while_the_recording_waits_for_the_disk() {
        let (release, gate) = mpsc::channel::<()>();
        let open = move |_: &Path| {
            let _ = gate.recv();
            Err(io::ErrorKind::PermissionDenied.into())
        };
        let disk = Disk::new(Storage { open: Box::new(open), limit: 10_000, ..Default::default() });
        let blocks = Arc::new(AtomicUsize::new(0));
        let written = blocks.clone();
        disk.send(Job::Copy(Box::new(move |pause| {
            for _ in 0..1_000 {
                pause();
                written.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(1));
            }
            Outcome::Saved("copiado.mp4".into())
        })));
        disk.send(start());
        disk.send(packet(Track::Video));
        // Um bloco pode estar no meio quando a fila passa da metade. Depois dele, nenhum.
        disk.send(packet(Track::Video));
        thread::sleep(Duration::from_millis(50));
        let stopped = blocks.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));
        assert!(stopped < 1_000);
        assert_eq!(blocks.load(Ordering::SeqCst), stopped);

        release.send(()).unwrap();
        disk.finish();
        assert_eq!(blocks.load(Ordering::SeqCst), 1_000);
        assert!(matches!(&disk.outcomes()[..], [Outcome::Failed(Some(_), _), Outcome::Saved(_)]));
    }

    #[test]
    fn a_defect_in_a_copy_is_told_and_the_next_one_runs() {
        let disk = Disk::new(Storage::default());
        disk.send(Job::Copy(Box::new(|_| panic!("defeito de propósito"))));
        disk.send(Job::Copy(Box::new(|_| Outcome::Saved("copiado.mp4".into()))));
        disk.finish();
        assert!(matches!(&disk.outcomes()[..], [Outcome::Refused(_), Outcome::Saved(_)]));
    }

    #[test]
    fn a_defect_in_the_writing_thread_is_reported_and_never_hangs() {
        let disk = Disk::new(Storage { open: Box::new(|_| panic!("defeito de propósito")), limit: 1, ..Default::default() });
        disk.send(start());
        disk.drain();
        (0..3).for_each(|_| disk.send(packet(Track::Video)));
        assert!(matches!(&disk.outcomes()[..], [Outcome::Failed(None, _)]));
    }
}
