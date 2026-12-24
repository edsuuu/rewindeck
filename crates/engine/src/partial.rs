//! Vídeo que aparece pronto de uma vez: só ganha o nome final depois de inteiro no disco.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{disk::OpenFile, sources::Output};

/// Fim do nome de um vídeo que ainda está sendo escrito.
pub(crate) const PARTIAL: &str = ".partial";

/// `<nome>.mp4.partial`, com a trava presa. Largar sem `publish` apaga o arquivo.
pub(crate) struct Partial {
    pub output: Box<dyn Output>,
    path: PathBuf,
    partial: PathBuf,
    published: bool,
}

impl Partial {
    /// Nome ocupado ganha número. Nada é escrito por cima.
    pub fn create(wanted: &Path, open: &mut OpenFile) -> io::Result<Self> {
        for path in free_names(wanted) {
            let mut partial = path.clone().into_os_string();
            partial.push(PARTIAL);
            let partial = PathBuf::from(partial);
            let output = match open(&partial) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                output => output?,
            };
            let created = Self { output, path, partial, published: false };
            // A limpeza de outro Rewindeck que abriu agora pode ter levado o arquivo antes de ele ter a trava.
            if exists(&created.partial) {
                return Ok(created);
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Dá o nome final e solta a trava. O conteúdo já precisa estar no disco.
    ///
    /// ponytail: um arquivo de mesmo nome criado entre a conferência e a troca se perderia. Os nomes são nossos e levam a hora;
    /// a subida é a troca que falha quando o nome existe, que a biblioteca padrão ainda não tem.
    pub fn publish(mut self) -> io::Result<PathBuf> {
        let path = free_names(&self.path).next().ok_or(io::ErrorKind::AlreadyExists)?;
        fs::rename(&self.partial, &path)?;
        self.published = true;
        self.output.unlock();
        Ok(path)
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        self.output.unlock();
        remove(&self.partial);
    }
}

/// `nome.mp4`, `nome (2).mp4`, `nome (3).mp4`: os que ainda não existem.
pub fn free_names(wanted: &Path) -> impl Iterator<Item = PathBuf> {
    let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, extension) = (part(wanted.file_stem()), part(wanted.extension()));
    let numbered = (2..).map(move |number: u32| wanted.with_file_name(format!("{stem} ({number}).{extension}")));
    std::iter::once(wanted.to_owned()).chain(numbered).filter(|path| !exists(path))
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Apaga um arquivo nosso. O que não sair agora, sai na limpeza da próxima abertura.
pub(crate) fn remove(path: &Path) {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => tracing::warn!("apagar um temporário: {error}"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording;

    fn create(wanted: &Path) -> Partial {
        let mut open: OpenFile = Box::new(recording::create);
        Partial::create(wanted, &mut open).unwrap()
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn two_videos_with_the_same_name_are_numbered_and_the_dropped_one_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let wanted = folder.path().join("Rewindeck 1.mp4");
        let (first, second, third) = (create(&wanted), create(&wanted), create(&wanted));
        assert_eq!(names(folder.path()), ["Rewindeck 1 (2).mp4.partial", "Rewindeck 1 (3).mp4.partial", "Rewindeck 1.mp4.partial"]);
        drop(third);
        assert_eq!(first.publish().unwrap(), wanted);
        second.publish().unwrap();
        assert_eq!(names(folder.path()), ["Rewindeck 1 (2).mp4", "Rewindeck 1.mp4"]);
    }

    #[test]
    fn a_file_that_took_the_name_meanwhile_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let wanted = folder.path().join("video.mp4");
        let partial = create(&wanted);
        fs::write(&wanted, "não toque").unwrap();
        assert_eq!(partial.publish().unwrap(), folder.path().join("video (2).mp4"));
        assert_eq!(fs::read_to_string(&wanted).unwrap(), "não toque");
    }
}
