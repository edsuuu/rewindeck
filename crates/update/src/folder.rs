//! A pasta das atualizações baixadas. Guarda no máximo uma.
//!
//! O que está nela roda como administrador, então ela tem de ficar onde só um administrador escreve.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{
    problem::Problem,
    release::{Offer, file_name},
    version::Version,
};

const PARTIAL: &str = "parte.tmp";

pub(crate) struct Folder {
    path: PathBuf,
}

impl Folder {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Só existe com este nome o que já foi conferido.
    pub fn installer(&self, version: Version) -> PathBuf {
        self.path.join(file_name(version))
    }

    /// Se ela já está aqui, inteira. A conferência se repete: o arquivo pode ter estragado no disco.
    pub fn has(&self, offer: &Offer) -> bool {
        sha256(&self.installer(offer.version), offer.bytes).is_ok_and(|found| found.as_ref() == Some(&offer.sha256))
    }

    /// Onde baixar. Apaga o que sobrou das outras versões.
    pub fn start(&self) -> io::Result<PathBuf> {
        self.clear()?;
        fs::create_dir_all(&self.path)?;
        Ok(self.path.join(PARTIAL))
    }

    /// Dá o nome definitivo ao arquivo baixado, se ele é igual ao publicado.
    pub fn publish(&self, offer: &Offer) -> Result<(), Problem> {
        let partial = self.path.join(PARTIAL);
        if sha256(&partial, offer.bytes)?.as_ref() != Some(&offer.sha256) {
            fs::remove_file(&partial)?;
            return Err(Problem::Damaged);
        }
        Ok(fs::rename(partial, self.installer(offer.version))?)
    }

    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// `None`: o tamanho é outro.
fn sha256(path: &Path, bytes: u64) -> io::Result<Option<String>> {
    if File::open(path)?.metadata()?.len() != bytes {
        return Ok(None);
    }
    Ok(Some(Sha256::digest(fs::read(path)?).iter().map(|byte| format!("{byte:02x}")).collect()))
}
