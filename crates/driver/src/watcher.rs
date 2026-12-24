//! A busca automática. Só consulta: nunca baixa nem instala.

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    board::Board,
    inspector::{Finding, Inspector},
    news::News,
    shelf::Shelf,
};

/// Tempos de espera, para os testes não esperarem de verdade.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// Da abertura até a primeira busca: na inicialização do Windows todo mundo disputa o disco e a rede.
    pub first: Duration,
    pub every: Duration,
    /// Depois de uma falha, ou se a busca caiu no meio de um download.
    pub retry: Duration,
    /// Entre uma queda do download e a tentativa seguinte.
    pub pause: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(2 * 60),
            every: Duration::from_secs(6 * 60 * 60),
            retry: Duration::from_secs(30 * 60),
            pause: Duration::from_secs(2),
        }
    }
}

/// Encerra as esperas na hora em que o `DriverCenter` é largado.
#[derive(Default)]
pub(crate) struct Closing {
    closed: Mutex<bool>,
    bell: Condvar,
}

impl Closing {
    /// A espera do Windows não conta o tempo suspenso, mas o relógio conta. Olhar o relógio de tempos em tempos
    /// evita que, num PC que vive suspenso, as seis horas virem dias.
    const GLANCE: Duration = Duration::from_secs(5 * 60);

    pub fn close(&self) {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.bell.notify_all();
    }

    /// Verdadeiro se é para encerrar.
    fn wait(&self, time: Duration) -> bool {
        let start = Instant::now();
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let left = time.saturating_sub(start.elapsed());
            if *closed || left.is_zero() {
                return *closed;
            }
            closed = self.bell.wait_timeout(closed, left.min(Self::GLANCE)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

pub(crate) struct Watcher {
    pub board: Arc<Board>,
    pub inspector: Arc<Inspector>,
    pub shelf: Arc<Shelf>,
    pub news: Arc<News>,
    pub closing: Arc<Closing>,
    pub pace: Pace,
}

impl Watcher {
    /// Cada espera começa quando a busca anterior termina: o tempo que o PC passou suspenso rende uma busca, não várias.
    pub fn run(self) {
        let mut time = self.pace.first;
        while !self.closing.wait(time) {
            time = if self.look() { self.pace.every } else { self.pace.retry };
        }
    }

    /// Falso se é para tentar de novo mais cedo.
    fn look(&self) -> bool {
        if !self.board.is_free() {
            return false;
        }
        let finding = match self.inspector.inspect() {
            Ok(finding) => finding,
            Err(problem) => {
                tracing::warn!("busca automática de driver: {problem:?}");
                return false;
            }
        };
        let newer = match &finding {
            Finding::Newer { offer, .. } => Some(offer.clone()),
            _ => None,
        };
        let downloaded = newer.as_ref().is_some_and(|offer| self.shelf.has(offer.version));
        if !self.board.glimpse(finding, downloaded) {
            return false;
        }
        match newer {
            Some(offer) if self.news.offer(&offer) => self.board.wake(),
            Some(_) => {}
            None => self.news.forget(),
        }
        true
    }
}
