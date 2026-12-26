//! Onde o aplicativo guarda cada coisa, e com que nome.

use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use directories::{BaseDirs, UserDirs};
use rewindeck_core::{
    contract::{Config, Error},
    text::Language,
};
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

    /// Separada pela pasta do vídeo: dois jogos podem ter arquivos de mesmo nome.
    pub fn thumbnail(&self, video: &Path) -> PathBuf {
        let folder = video.parent().and_then(Path::file_name).unwrap_or_default();
        self.local.join("miniaturas").join(folder).join(thumbnail_name(video))
    }

    /// Onde ela ficava até a versão 0.8, sem pasta.
    pub fn old_thumbnail(&self, video: &Path) -> PathBuf {
        self.local.join("miniaturas").join(thumbnail_name(video))
    }
}

fn thumbnail_name(video: &Path) -> OsString {
    let mut name = video.file_name().unwrap_or_default().to_owned();
    name.push(".png");
    name
}

/// Cria a pasta se preciso e escreve nela de verdade: permissão, disco cheio e pendrive tirado só aparecem assim.
pub fn writable(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let probe = folder.join(".rewindeck");
    File::create(&probe)?;
    fs::remove_file(probe)
}

/// A pasta dos vídeos de um jogo, e o nome que eles levam.
pub struct GameFolder {
    path: PathBuf,
    label: String,
}

impl GameFolder {
    /// Dentro de `videos`. `None`: a pessoa não está num jogo. Se a pasta não puder nascer, vale a de vídeos.
    pub fn open(videos: &Path, game: Option<&str>, language: Language) -> Self {
        let desktop = match language {
            Language::Portuguese => "Área de trabalho",
            Language::English => "Desktop",
        };
        let label = game.map(file_name).filter(|label| !label.is_empty()).unwrap_or_else(|| desktop.into());
        let path = videos.join(&label);
        match fs::create_dir_all(&path) {
            Ok(()) => Self { path, label },
            Err(error) => {
                tracing::warn!("a pasta do jogo não nasceu: {error}");
                Self { path: videos.into(), label: NAME.into() }
            }
        }
    }

    /// A de um vídeo que já existe.
    pub fn of(video: &Path, videos: &Path) -> Self {
        let path = video.parent().unwrap_or(videos);
        let label = path.file_name().filter(|_| path != videos).map(|name| name.to_string_lossy().into_owned());
        Self { path: path.into(), label: label.unwrap_or_else(|| NAME.into()) }
    }

    /// `Jogo 2026-12-23 21.40.12.mp4`, numerado se já existe.
    pub fn new_file(&self) -> PathBuf {
        new_file(&self.path, &self.label)
    }
}

/// O nome do jogo sem o que o Windows não aceita numa pasta. Vazio quando não sobra nada.
fn file_name(game: &str) -> String {
    let refused = |letter: char| letter.is_control() || "<>:\"/\\|?*™®©".contains(letter);
    let clean: String = game.chars().map(|letter| if refused(letter) { ' ' } else { letter }).collect();
    let short: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let name = short.trim_matches(['.', ' ']);
    if is_device(name) { format!("{name}_") } else { name.into() }
}

/// Nomes que o Windows guarda para aparelhos, com qualquer extensão.
pub fn is_device(name: &str) -> bool {
    let name = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| name.strip_prefix(prefix).is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit());
    ["CON", "PRN", "AUX", "NUL"].contains(&name.as_str()) || numbered("COM") || numbered("LPT")
}

fn new_file(folder: &Path, label: &str) -> PathBuf {
    let wanted = folder.join(format!("{label} {}.mp4", now()));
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
            let path = new_file(folder.path(), NAME);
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
    fn a_game_has_its_folder_and_its_name_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let videos = folder.path();
        let place = |game| GameFolder::open(videos, game, Language::Portuguese);
        let path = place(Some("Arena: Infinite™ ")).new_file();
        assert_eq!(path.parent(), Some(videos.join("Arena Infinite").as_path()));
        assert!(path.file_name().unwrap().to_str().unwrap().starts_with("Arena Infinite 20"));
        assert!(rewindeck_engine::partial::is_ours(&path, ".mp4"));
        for (game, wanted) in
            [(None, "Área de trabalho"), (Some("???"), "Área de trabalho"), (Some("con"), "con_"), (Some("..\\fora"), "fora")]
        {
            assert_eq!(place(game).path, videos.join(wanted), "{game:?}");
        }
        assert_eq!(GameFolder::of(&path, videos).label, "Arena Infinite");
        assert_eq!(GameFolder::of(&videos.join("a.mp4"), videos).label, NAME);
        // Um arquivo com o nome do jogo: o vídeo fica na pasta de sempre.
        fs::write(videos.join("Ocupado"), "").unwrap();
        assert_eq!(place(Some("Ocupado")).path, videos);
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
