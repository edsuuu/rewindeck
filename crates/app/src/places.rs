//! Onde o aplicativo guarda cada coisa, e com que nome.

use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use directories::{BaseDirs, UserDirs};
use rewindeck_core::contract::{Config, Error};
use rewindeck_engine::partial::free_names;

const NAME: &str = "Rewindeck";

#[derive(Debug, Clone)]
pub struct Places {
    pub settings: PathBuf,
    /// O registro em arquivo, em `%APPDATA%\Rewindeck\logs`.
    pub logs: PathBuf,
    /// O que é só deste computador: miniaturas e a trava da instância única.
    pub local: PathBuf,
    default_videos: PathBuf,
    default_temporary: PathBuf,
}

impl Places {
    /// As pastas do sistema. `None`: o Windows não disse onde fica a da pessoa.
    pub fn system() -> Option<Self> {
        let base = BaseDirs::new()?;
        let user = UserDirs::new()?;
        Some(Self {
            settings: base.config_dir().join(NAME),
            logs: base.config_dir().join(NAME).join("logs"),
            local: base.data_local_dir().join(NAME),
            default_videos: user.video_dir().unwrap_or(user.home_dir()).join(NAME),
            default_temporary: env::temp_dir().join(NAME),
        })
    }

    /// Tudo dentro de uma pasta só, para a demonstração e os testes não tocarem no que é da pessoa.
    pub fn inside(folder: &Path) -> Self {
        let place = |name| folder.join(name);
        Self {
            settings: place("ajustes"),
            logs: place("logs"),
            local: place("local"),
            default_videos: place("videos"),
            default_temporary: place("temporarios"),
        }
    }

    pub fn videos(&self, config: &Config) -> PathBuf {
        config.folders.videos.clone().unwrap_or_else(|| self.default_videos.clone())
    }

    pub fn temporary(&self, config: &Config) -> PathBuf {
        config.folders.temporary.clone().unwrap_or_else(|| self.default_temporary.clone())
    }

    /// A pasta de vídeos que aceita escrita agora. Falso quando não é a escolhida.
    pub fn usable_videos(&self, config: &Config) -> Result<(PathBuf, bool), Error> {
        let chosen = self.videos(config);
        match writable(&chosen) {
            Ok(()) => Ok((chosen, true)),
            Err(error) if chosen == self.default_videos => Err(error.into()),
            Err(error) => {
                tracing::warn!("a pasta de vídeos escolhida não serve: {error}");
                writable(&self.default_videos)?;
                Ok((self.default_videos.clone(), false))
            }
        }
    }

    pub fn thumbnail(&self, video: &Path) -> PathBuf {
        let mut name = video.file_name().unwrap_or_default().to_owned();
        name.push(".png");
        self.local.join("miniaturas").join(name)
    }
}

/// Cria a pasta se preciso e escreve nela de verdade: permissão, disco cheio e pendrive tirado só aparecem assim.
pub fn writable(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let probe = folder.join(".rewindeck");
    File::create(&probe)?;
    fs::remove_file(probe)
}

/// `Rewindeck 2026-12-23 21.40.12.mp4`, numerado se já existe.
pub fn new_file(folder: &Path, extension: &str) -> PathBuf {
    let wanted = folder.join(format!("{NAME} {}.{extension}", now()));
    let free = free_names(&wanted).next();
    free.unwrap_or(wanted)
}

#[cfg(windows)]
fn now() -> String {
    let [year, month, day, hour, minute, second, _] = rewindeck_win::clock::local_time();
    format!("{year:04}-{month:02}-{day:02} {hour:02}.{minute:02}.{second:02}")
}

/// Só na demonstração. A biblioteca padrão não conhece o fuso, e o `date` do sistema conhece.
#[cfg(not(windows))]
fn now() -> String {
    let output = std::process::Command::new("date").arg("+%Y-%m-%d %H.%M.%S").output();
    output.map_or_else(|_| "sem data".into(), |output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_name_gets_a_number_and_never_replaces_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let mut names = Vec::new();
        for _ in 0..20 {
            let path = new_file(folder.path(), "mp4");
            assert!(!path.exists());
            fs::write(&path, "um vídeo").unwrap();
            names.push(path.file_name().unwrap().to_str().unwrap().to_owned());
        }
        let first = &names[0];
        assert!(first.starts_with("Rewindeck 20") && first.len() == "Rewindeck 2026-12-23 21.40.12.mp4".len(), "{first}");
        assert!(names.iter().any(|name| name.ends_with(" (2).mp4")), "vinte em menos de vinte segundos: {names:?}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 20);
    }

    #[test]
    fn a_folder_that_went_away_falls_back_to_the_default_one() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let mut config = Config::default();
        assert_eq!(places.usable_videos(&config).unwrap(), (folder.path().join("videos"), true));

        let chosen = folder.path().join("clipes");
        config.folders.videos = Some(chosen.clone());
        assert_eq!(places.usable_videos(&config).unwrap(), (chosen.clone(), true));

        // Onde era a pasta há um arquivo: ninguém consegue escrever lá dentro.
        fs::remove_dir(&chosen).unwrap();
        fs::write(&chosen, "").unwrap();
        assert_eq!(places.usable_videos(&config).unwrap(), (folder.path().join("videos"), false));
        assert_eq!(fs::read_dir(folder.path().join("videos")).unwrap().count(), 0, "o teste de escrita não deixa rastro");
    }
}
