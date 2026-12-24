//! A pasta dos instaladores. Guarda no máximo um.

use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use crate::version::Version;

const PREFIX: &str = "nvidia-";
const SUFFIX: &str = ".exe";
const PARTIAL: &str = ".partial";
/// `FILE_SHARE_READ`: enquanto o arquivo estiver aberto, ninguém o altera, troca ou apaga.
const ONLY_READERS: u32 = 1;

pub(crate) struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Só existe com este nome o que já passou pela conferência da assinatura.
    pub fn installer(&self, version: Version) -> PathBuf {
        self.folder.join(format!("{PREFIX}{version}{SUFFIX}"))
    }

    pub fn partial(&self, version: Version) -> PathBuf {
        self.folder.join(format!("{PREFIX}{version}{SUFFIX}{PARTIAL}"))
    }

    pub fn has(&self, version: Version) -> bool {
        self.installer(version).is_file()
    }

    /// Abre o pedaço já baixado desta versão, ou um vazio, e apaga os arquivos das outras.
    pub fn start(&self, version: Version) -> io::Result<File> {
        fs::create_dir_all(&self.folder)?;
        self.discard_except(Some(version));
        OpenOptions::new().write(true).create(true).truncate(false).open(self.partial(version))
    }

    pub fn publish(&self, version: Version) -> io::Result<()> {
        fs::rename(self.partial(version), self.installer(version))
    }

    /// Abre para ler e impede que o arquivo mude enquanto estiver aberto.
    pub fn lock(path: &Path) -> io::Result<File> {
        OpenOptions::new().read(true).share_mode(ONLY_READERS).open(path)
    }

    pub fn discard(path: &Path) {
        if let Err(error) = fs::remove_file(path) {
            tracing::warn!("não deu para apagar o driver baixado: {error}");
        }
    }

    /// Com o driver em dia, o instalador já serviu: é 1 GB à toa.
    pub fn clear(&self) {
        self.discard_except(None);
    }

    /// Só mexe no que este programa baixou. Um instalador aberto não se apaga: fica para a próxima.
    fn discard_except(&self, kept: Option<Version>) {
        let Ok(entries) = fs::read_dir(&self.folder) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_str().and_then(Self::version_of).is_some_and(|other| Some(other) != kept) {
                Self::discard(&entry.path());
            }
        }
    }

    fn version_of(name: &str) -> Option<Version> {
        let name = name.strip_suffix(PARTIAL).unwrap_or(name);
        Version::parse(name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_installer_stays_and_other_files_are_not_touched() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["nvidia-620.10.exe", "nvidia-620.20.exe.partial", "nvidia-621.47.exe.partial", "foto.png", "nvidia-x.exe"] {
            fs::write(folder.path().join(name), b"abc").unwrap();
        }
        let version = Version::parse("621.47").unwrap();
        let shelf = Shelf::new(folder.path().into());
        assert_eq!(shelf.start(version).unwrap().metadata().unwrap().len(), 3);
        let mut names: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["foto.png", "nvidia-621.47.exe.partial", "nvidia-x.exe"]);
        assert!(!shelf.has(version));
        shelf.publish(version).unwrap();
        assert!(shelf.has(version));
        shelf.clear();
        assert!(!shelf.has(version) && folder.path().join("foto.png").exists());
    }

    #[test]
    fn a_locked_file_cannot_be_swapped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.exe");
        fs::write(&path, b"abc").unwrap();
        let lock = Shelf::lock(&path).unwrap();
        assert!(fs::write(&path, b"outro").is_err() && fs::remove_file(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        drop(lock);
        fs::remove_file(&path).unwrap();
    }
}
