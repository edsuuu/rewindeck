//! A busca, numa thread só dela, e o estado que a tela enxerga.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    folder::Folder,
    net::{Curl, Net},
    problem::Problem,
    release::{LATEST, Offer},
    version::Version,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Ainda não procurou, ou não há mais nova.
    Nothing,
    /// Há, mas esta cópia não veio do instalador e não se atualiza sozinha.
    Found(Version),
    Downloading(Version),
    /// Baixada e conferida.
    Ready(Version),
    /// O programa vai fechar para o instalador trocar o arquivo dele.
    Installing(Version),
}

/// Tempos de espera, para os testes não esperarem de verdade.
#[derive(Clone, Copy)]
struct Pace {
    /// Da abertura até a primeira busca: quando o Windows liga, todo mundo disputa o disco e a rede.
    first: Duration,
    every: Duration,
}

const PACE: Pace = Pace { first: Duration::from_secs(60), every: Duration::from_secs(60 * 60) };
/// A espera do sistema não conta o tempo suspenso, mas o relógio conta. Olhar o relógio de vez em quando evita que uma hora
/// vire um dia.
const GLANCE: Duration = Duration::from_secs(5 * 60);

struct Shared {
    mine: Version,
    net: Box<dyn Net>,
    folder: Option<Folder>,
    state: Mutex<State>,
    closed: Mutex<bool>,
    bell: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// Nenhum método espera a rede.
pub struct Updater(Arc<Shared>);

impl Updater {
    /// O que se baixa vai para `folder` e roda como administrador: só um administrador pode escrever nela. Sem ela, ele só avisa.
    /// `wake` é chamado, de outra thread, quando `state()` muda.
    pub fn new(folder: Option<PathBuf>, curl: Curl, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with(Version::current(), folder, Box::new(curl), PACE, Box::new(wake))
    }

    fn with(mine: Version, folder: Option<PathBuf>, net: Box<dyn Net>, pace: Pace, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        let shared = Arc::new(Shared {
            mine,
            net,
            folder: folder.map(Folder::new),
            state: Mutex::new(State::Nothing),
            closed: Mutex::new(false),
            bell: Condvar::new(),
            wake,
        });
        let watcher = shared.clone();
        thread::spawn(move || {
            let mut time = pace.first;
            while watcher.wait(time) {
                watcher.look();
                time = pace.every;
            }
        });
        Self(shared)
    }

    pub fn state(&self) -> State {
        *lock(&self.0.state)
    }

    /// Só vale em `Ready`. `open` recebe o instalador, e quem chama fecha o programa em seguida.
    pub fn install(&self, open: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
        let (State::Ready(version), Some(folder)) = (self.state(), &self.0.folder) else {
            return Err("A atualização ainda não está pronta.".into());
        };
        open(&folder.installer(version))?;
        self.0.put(State::Installing(version));
        Ok(())
    }
}

impl Drop for Updater {
    /// Não espera a thread: ela pode estar no meio de um download.
    fn drop(&mut self) {
        *lock(&self.0.closed) = true;
        self.0.bell.notify_all();
    }
}

impl Shared {
    /// Volta quando é hora de procurar. Falso se é para encerrar.
    fn wait(&self, time: Duration) -> bool {
        let start = Instant::now();
        let mut closed = lock(&self.closed);
        loop {
            let left = time.saturating_sub(start.elapsed());
            if *closed || left.is_zero() {
                return !*closed;
            }
            closed = self.bell.wait_timeout(closed, left.min(GLANCE)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn look(&self) {
        let before = *lock(&self.state);
        match self.search() {
            Ok(state) => self.put(state),
            Err(problem) => {
                tracing::warn!("procurar atualização: {problem}");
                // Uma que já estava pronta continua valendo, a não ser que a pasta tenha sido limpa para outra.
                let now = *lock(&self.state);
                self.put(if now == before { before } else { State::Nothing });
            }
        }
    }

    fn search(&self) -> Result<State, Problem> {
        let offer = Offer::read(&self.net.text(LATEST)?)?;
        let Some(offer) = offer.filter(|offer| offer.version > self.mine) else {
            if let Some(Err(error)) = self.folder.as_ref().map(Folder::clear) {
                tracing::warn!("limpar as atualizações: {error}");
            }
            return Ok(State::Nothing);
        };
        let version = offer.version;
        let Some(folder) = &self.folder else { return Ok(State::Found(version)) };
        if !folder.has(&offer) {
            tracing::info!("versão {version} publicada, baixando");
            self.put(State::Downloading(version));
            self.net.save(&offer.url(), &folder.start()?, offer.bytes)?;
            folder.publish(&offer)?;
        }
        Ok(State::Ready(version))
    }

    fn put(&self, state: State) {
        let mut now = lock(&self.state);
        if *now == state || matches!(*now, State::Installing(_)) {
            return;
        }
        *now = state;
        drop(now);
        (self.wake)();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
