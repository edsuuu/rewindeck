//! A thread que faz o que a pessoa pede, uma coisa por vez.

use std::{
    fs::File,
    path::Path,
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};

use crate::{
    board::Board,
    catalog::PAGE,
    download::{Download, Ticket},
    inspector::{Finding, Inspector},
    launcher::{Launch, Launcher},
    news::News,
    problem::Problem,
    shelf::Shelf,
    signature::Seal,
    state::{Offer, State},
};

pub(crate) enum Job {
    Check(Ticket),
    Download(Ticket, Offer),
    Install(Ticket, Offer),
}

pub(crate) struct Worker {
    pub board: Arc<Board>,
    pub inspector: Arc<Inspector>,
    pub shelf: Arc<Shelf>,
    pub news: Arc<News>,
    pub seal: Box<dyn Seal>,
    pub launcher: Box<dyn Launcher>,
    pub pause: Duration,
}

impl Worker {
    /// Até o `DriverCenter` ser largado.
    pub fn run(self, jobs: Receiver<Job>) {
        for job in jobs {
            let (ticket, page, result) = match &job {
                Job::Check(ticket) => (ticket, PAGE, self.check(ticket)),
                Job::Download(ticket, offer) => (ticket, &*offer.release.page, self.download(ticket, offer)),
                Job::Install(ticket, offer) => (ticket, &*offer.release.page, self.install(ticket, offer)),
            };
            match result {
                Ok(()) | Err(Problem::Canceled) => {}
                Err(problem) => {
                    tracing::warn!("driver: {problem:?}");
                    self.board.put(ticket, State::Failed { reason: problem.to_string(), page: page.into() });
                }
            }
        }
    }

    fn check(&self, ticket: &Ticket) -> Result<(), Problem> {
        if ticket.is_canceled() {
            return Err(Problem::Canceled);
        }
        let finding = self.inspector.inspect()?;
        if matches!(finding, Finding::Current { .. }) {
            self.news.forget();
            self.shelf.clear();
        }
        let downloaded = matches!(&finding, Finding::Newer { offer, .. } if self.shelf.has(offer.version));
        self.board.answer(ticket, finding, downloaded);
        Ok(())
    }

    fn download(&self, ticket: &Ticket, offer: &Offer) -> Result<(), Problem> {
        if ticket.is_canceled() {
            return Err(Problem::Canceled);
        }
        let partial = self.shelf.partial(offer.version);
        let mut file = self.shelf.start(offer.version)?;
        let download = Download { net: &*self.inspector.net, url: &offer.url, ticket, pause: self.pause };
        let result = download.run(&mut file, |received, total| self.board.progress(ticket, offer, received, total));
        drop(file);
        if matches!(result, Err(Problem::WrongSize)) {
            Shelf::discard(&partial);
        }
        result?;

        if !self.board.put(ticket, State::Verifying { release: offer.release.clone() }) {
            return Err(Problem::Canceled);
        }
        // Solta o arquivo antes de trocar o nome: aberto assim, nem este programa consegue.
        drop(self.verify(&partial)?);
        if ticket.is_canceled() {
            return Err(Problem::Canceled);
        }
        self.shelf.publish(offer.version)?;
        self.board.put(ticket, State::Ready { release: offer.release.clone() });
        Ok(())
    }

    fn install(&self, ticket: &Ticket, offer: &Offer) -> Result<(), Problem> {
        let installer = self.shelf.installer(offer.version);
        // Fica aberto até o Windows abrir o instalador: o que roda é o que foi conferido.
        let _lock = self.verify(&installer)?;
        if !self.board.put(ticket, State::Installing { release: offer.release.clone() }) {
            return Err(Problem::Canceled);
        }
        if self.launcher.launch(&installer)? == Launch::Refused {
            self.board.put(ticket, State::Ready { release: offer.release.clone() });
        }
        Ok(())
    }

    /// Devolve o arquivo ainda trancado. Sem a assinatura da NVIDIA, ele é apagado.
    fn verify(&self, path: &Path) -> Result<File, Problem> {
        let file = Shelf::lock(path)?;
        match self.seal.check(path, &file) {
            Ok(()) => Ok(file),
            Err(problem) => {
                drop(file);
                if matches!(problem, Problem::Signature(_)) {
                    Shelf::discard(path);
                }
                Err(problem)
            }
        }
    }
}
