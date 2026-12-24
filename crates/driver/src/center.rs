//! A porta de entrada: quem faz a tela só fala com este tipo.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread,
};

use crate::{
    board::Board,
    http::{Http, Net},
    inspector::Inspector,
    launcher::{Launcher, ShellLauncher},
    machine::{Machine, ThisMachine},
    news::News,
    shelf::Shelf,
    signature::{NvidiaSeal, Seal},
    state::{Release, State},
    watcher::{Closing, Pace, Watcher},
    worker::{Job, Worker},
};

/// Procura, baixa e abre o instalador do driver NVIDIA. Nenhum método espera a rede ou o instalador, e um pedido
/// fora de hora é ignorado.
pub struct DriverCenter {
    board: Arc<Board>,
    inspector: Arc<Inspector>,
    shelf: Arc<Shelf>,
    news: Arc<News>,
    closing: Arc<Closing>,
    pace: Pace,
    jobs: Sender<Job>,
    watching: AtomicBool,
}

/// O que há do lado de fora: rede, computador, assinatura e instalador.
pub(crate) struct World {
    pub net: Box<dyn Net>,
    pub machine: Box<dyn Machine>,
    pub seal: Box<dyn Seal>,
    pub launcher: Box<dyn Launcher>,
    pub pace: Pace,
}

impl DriverCenter {
    /// `folder` guarda o instalador e a última versão avisada; é criada quando precisar. `wake` é chamado, de qualquer
    /// thread, quando há algo novo em `state()` ou `take_news()`.
    pub fn new(folder: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let world = World {
            net: Box::new(Http),
            machine: Box::new(ThisMachine),
            seal: Box::new(NvidiaSeal),
            launcher: Box::new(ShellLauncher),
            pace: Pace::default(),
        };
        Self::with(world, folder, Box::new(wake))
    }

    pub(crate) fn with(world: World, folder: PathBuf, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        let folder = std::path::absolute(&folder).unwrap_or(folder);
        let board = Arc::new(Board::new(wake));
        let inspector = Arc::new(Inspector { net: world.net, machine: world.machine });
        let news = Arc::new(News::open(&folder));
        let shelf = Arc::new(Shelf::new(folder));
        let worker = Worker {
            board: board.clone(),
            inspector: inspector.clone(),
            shelf: shelf.clone(),
            news: news.clone(),
            seal: world.seal,
            launcher: world.launcher,
            pause: world.pace.pause,
        };
        let (jobs, receiver) = mpsc::channel();
        thread::spawn(move || worker.run(receiver));
        Self { board, inspector, shelf, news, closing: Arc::default(), pace: world.pace, jobs, watching: AtomicBool::new(false) }
    }

    pub fn state(&self) -> State {
        self.board.state()
    }

    /// Procura agora. Se a versão mais nova já estiver baixada, vai direto para `Ready`.
    pub fn check(&self) {
        if let Some(ticket) = self.board.begin_check() {
            self.send(Job::Check(ticket));
        }
    }

    /// Só vale em `Available`. Continua de onde um download anterior parou.
    pub fn download(&self) {
        if let Some((ticket, offer)) = self.board.begin_download() {
            self.send(Job::Download(ticket, offer));
        }
    }

    /// Para a busca, o download ou a conferência e volta ao estado de antes. O pedaço baixado fica para depois.
    pub fn cancel(&self) {
        self.board.cancel();
    }

    /// Só vale em `Ready`. Confere a assinatura de novo e abre o instalador oficial, com a tela dele.
    pub fn install(&self) {
        if let Some((ticket, offer)) = self.board.begin_install() {
            self.send(Job::Install(ticket, offer));
        }
    }

    /// Liga a busca automática. Chamar de novo não faz nada.
    pub fn watch(&self) {
        if self.watching.swap(true, Ordering::Relaxed) {
            return;
        }
        let watcher = Watcher {
            board: self.board.clone(),
            inspector: self.inspector.clone(),
            shelf: self.shelf.clone(),
            news: self.news.clone(),
            closing: self.closing.clone(),
            pace: self.pace,
        };
        thread::spawn(move || watcher.run());
    }

    /// A versão nova que a busca automática encontrou, uma vez só cada uma, mesmo depois de reabrir o programa.
    pub fn take_news(&self) -> Option<Release> {
        self.news.take()
    }

    /// A thread só acaba depois deste tipo, então sempre há quem receba.
    fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

impl Drop for DriverCenter {
    /// Não espera as threads: uma leitura de rede parada seguraria o programa. Elas acabam sozinhas.
    fn drop(&mut self) {
        self.board.close();
        self.closing.close();
    }
}

#[cfg(test)]
mod tests;
