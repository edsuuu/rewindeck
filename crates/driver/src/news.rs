//! Avisar de cada versão nova uma vez só, mesmo depois de fechar e abrir o programa.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{
    state::{Offer, Release},
    version::Version,
};

const FILE: &str = "avisado.txt";

pub(crate) struct News {
    file: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    /// A última versão avisada.
    told: Option<Version>,
    waiting: Option<Offer>,
}

impl News {
    /// Arquivo ausente ou estragado é o mesmo que nunca ter avisado.
    pub fn open(folder: &Path) -> Self {
        let file = folder.join(FILE);
        let told = fs::read_to_string(&file).ok().and_then(|text| Version::parse(&text));
        Self { file, inner: Mutex::new(Inner { told, waiting: None }) }
    }

    /// Verdadeiro se isto é novidade para a pessoa.
    pub fn offer(&self, offer: &Offer) -> bool {
        let mut inner = self.lock();
        let known = inner.told.max(inner.waiting.as_ref().map(|waiting| waiting.version));
        let is_news = known.is_none_or(|known| offer.version > known);
        if is_news {
            inner.waiting = Some(offer.clone());
        }
        is_news
    }

    /// O driver já foi instalado: não há mais o que avisar.
    pub fn forget(&self) {
        self.lock().waiting = None;
    }

    /// Grava só aqui, na entrega: se o programa fechar antes, o aviso volta na próxima vez.
    pub fn take(&self) -> Option<Release> {
        let mut inner = self.lock();
        let offer = inner.waiting.take()?;
        inner.told = Some(offer.version);
        drop(inner);
        let folder = self.file.parent().map_or(Ok(()), fs::create_dir_all);
        if let Err(error) = folder.and_then(|()| fs::write(&self.file, &offer.release.version)) {
            tracing::warn!("não deu para gravar que o driver {} já foi avisado: {error}", offer.release.version);
        }
        Some(offer.release)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
