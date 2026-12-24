//! O estado mostrado na tela e o que cada pedido pode fazer com ele.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    download::Ticket,
    inspector::Finding,
    state::{Offer, State},
};

/// No download, a tela é chamada no máximo dez vezes por segundo.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) struct Board {
    inner: Mutex<Inner>,
    wake: Box<dyn Fn() + Send + Sync>,
}

struct Inner {
    state: State,
    /// Para onde voltar se a pessoa cancelar.
    before: State,
    /// A última versão encontrada, com o endereço que a tela não vê.
    offer: Option<Offer>,
    /// O pedido em curso. O que vier de um pedido cancelado é ignorado.
    ticket: Ticket,
    last_progress: Option<Instant>,
    closed: bool,
}

impl Inner {
    fn is_busy(&self) -> bool {
        matches!(self.state, State::Checking | State::Downloading { .. } | State::Verifying { .. })
    }

    /// `state` já é o que a pessoa vê, antes mesmo de o trabalho começar.
    fn begin(&mut self, state: State) -> Ticket {
        // Um instalador à espera da pessoa ainda pode responder: a resposta não vale mais.
        self.ticket.cancel();
        self.before = std::mem::replace(&mut self.state, state);
        self.ticket = Ticket::default();
        self.last_progress = None;
        self.ticket.clone()
    }

    fn show(&mut self, finding: Finding, downloaded: bool) {
        self.state = match finding {
            Finding::NoCard => State::Unsupported,
            Finding::Current { installed, offer } => {
                let release = offer.release.clone();
                self.offer = Some(offer);
                State::UpToDate { installed, release }
            }
            Finding::Newer { installed, offer } => {
                let release = offer.release.clone();
                self.offer = Some(offer);
                if downloaded { State::Ready { release } } else { State::Available { installed, release } }
            }
        };
    }
}

impl Board {
    pub fn new(wake: Box<dyn Fn() + Send + Sync>) -> Self {
        let inner =
            Inner { state: State::Idle, before: State::Idle, offer: None, ticket: Ticket::default(), last_progress: None, closed: false };
        Self { inner: Mutex::new(inner), wake }
    }

    pub fn state(&self) -> State {
        self.lock().state.clone()
    }

    pub fn wake(&self) {
        let closed = self.lock().closed;
        // Fora da trava: quem é chamado pode ler o estado na hora.
        if !closed {
            (self.wake)();
        }
    }

    pub fn begin_check(&self) -> Option<Ticket> {
        self.change(|inner| (!inner.is_busy()).then(|| inner.begin(State::Checking)))
    }

    pub fn begin_download(&self) -> Option<(Ticket, Offer)> {
        self.change(|inner| {
            let State::Available { release, .. } = &inner.state else { return None };
            let (release, offer) = (release.clone(), inner.offer.clone()?);
            let total = release.bytes.unwrap_or(0);
            Some((inner.begin(State::Downloading { release, received: 0, total }), offer))
        })
    }

    pub fn begin_install(&self) -> Option<(Ticket, Offer)> {
        self.change(|inner| {
            let State::Ready { release } = &inner.state else { return None };
            let (release, offer) = (release.clone(), inner.offer.clone()?);
            Some((inner.begin(State::Verifying { release }), offer))
        })
    }

    /// Com o instalador aberto não há mais o que cancelar.
    pub fn cancel(&self) {
        self.change(|inner| {
            inner.is_busy().then(|| {
                inner.ticket.cancel();
                inner.state = inner.before.clone();
            })
        });
    }

    /// Falso se o pedido foi cancelado, e aí nada muda.
    pub fn put(&self, ticket: &Ticket, state: State) -> bool {
        self.change(|inner| (!ticket.is_canceled()).then(|| inner.state = state)).is_some()
    }

    pub fn progress(&self, ticket: &Ticket, offer: &Offer, received: u64, total: u64) {
        let mut inner = self.lock();
        if ticket.is_canceled() {
            return;
        }
        inner.state = State::Downloading { release: offer.release.clone(), received, total };
        let is_time = inner.last_progress.is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL);
        if is_time {
            inner.last_progress = Some(Instant::now());
        }
        drop(inner);
        if is_time {
            self.wake();
        }
    }

    /// O resultado de uma busca pedida pela pessoa.
    pub fn answer(&self, ticket: &Ticket, finding: Finding, downloaded: bool) {
        self.change(|inner| (!ticket.is_canceled()).then(|| inner.show(finding, downloaded)));
    }

    /// Se a busca automática pode começar agora.
    pub fn is_free(&self) -> bool {
        !self.lock().is_busy()
    }

    /// O resultado de uma busca automática. Falso se chegou em má hora: nada muda.
    pub fn glimpse(&self, finding: Finding, downloaded: bool) -> bool {
        let mut inner = self.lock();
        // Com o instalador aberto, a única notícia que interessa é que ele terminou.
        let installing = matches!(inner.state, State::Installing { .. });
        if inner.closed || inner.is_busy() || installing && !matches!(finding, Finding::Current { .. }) {
            return false;
        }
        let before = inner.state.clone();
        inner.show(finding, downloaded);
        let changed = inner.state != before;
        drop(inner);
        if changed {
            self.wake();
        }
        true
    }

    /// Daqui em diante ninguém mais é chamado.
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.ticket.cancel();
    }

    /// Aplica e avisa a tela, se `change` tiver o que fazer.
    fn change<T>(&self, change: impl FnOnce(&mut Inner) -> Option<T>) -> Option<T> {
        let result = {
            let mut inner = self.lock();
            if inner.closed { None } else { change(&mut inner) }
        };
        if result.is_some() {
            self.wake();
        }
        result
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
