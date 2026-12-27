//! A versão nova do Rewindeck do lado do aplicativo: mandar instalar e voltar como estava.

use std::{
    fs,
    path::{Path, PathBuf},
};

use eframe::egui::{Pos2, Rect, Vec2};
use rewindeck_ui::{Desk, Outcome, Section, UpdateState};
use rewindeck_update::{State, Updater, Version};
use serde_json::{Value, json};

const FILE: &str = "volta.json";

/// Como a janela estava quando o programa fechou para se atualizar. O Replay não precisa: ele volta sozinho.
#[derive(Debug, Clone, PartialEq)]
pub struct Back {
    pub section: Section,
    /// O vídeo aberto no editor.
    pub video: Option<PathBuf>,
    /// Canto de fora e tamanho de dentro, em pontos. `None`: maximizada.
    pub place: Option<Rect>,
}

impl Back {
    fn write(&self, folder: &Path, wanted: Version) -> Outcome {
        let place = self.place.map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()]);
        let value = json!({ "version": wanted.to_string(), "section": self.section.name(), "video": self.video, "place": place });
        fs::write(folder.join(FILE), value.to_string()).map_err(|error| format!("O estado da janela não foi guardado: {error}"))
    }

    /// Só vale uma vez. O segundo diz se a versão que era para entrar entrou. `None`: o programa não vem de uma atualização.
    pub fn take(folder: &Path) -> Option<(Self, bool)> {
        let text = fs::read_to_string(folder.join(FILE)).ok()?;
        if let Err(error) = fs::remove_file(folder.join(FILE)) {
            tracing::warn!("apagar {FILE}: {error}");
        }
        let value: Value = serde_json::from_str(&text).ok()?;
        let number = |index: usize| value["place"][index].as_f64().map(|number| number as f32).filter(|number| number.abs() < 1e5);
        let place = (|| Some(Rect::from_min_size(Pos2::new(number(0)?, number(1)?), Vec2::new(number(2)?, number(3)?))))();
        let back = Self {
            section: value["section"].as_str().and_then(Section::named).unwrap_or_default(),
            video: value["video"].as_str().map(PathBuf::from),
            place: place.map(|rect| Rect::from_min_size(rect.min, rect.size().max(Desk::SMALLEST))),
        };
        Some((back, value["version"].as_str().and_then(Version::parse) == Some(Version::current())))
    }
}

pub struct Updates {
    /// A demonstração não procura nada.
    updater: Option<Updater>,
    /// Abre o ajudante com este instalador.
    open: fn(&Path) -> Outcome,
    /// Fecha o programa.
    quit: Box<dyn Fn()>,
    folder: PathBuf,
    asked: bool,
    failed: bool,
}

impl Updates {
    pub fn new(updater: Option<Updater>, open: fn(&Path) -> Outcome, quit: Box<dyn Fn()>, folder: PathBuf, failed: bool) -> Self {
        if failed {
            tracing::error!("a atualização não entrou, e a versão anterior voltou");
        }
        Self { updater, open, quit, folder, asked: false, failed }
    }

    /// Se a pessoa acabou de mandar atualizar. Quem pergunta chama [`Self::install`] em seguida.
    pub fn take_asked(&mut self) -> bool {
        std::mem::take(&mut self.asked)
    }

    /// Guarda como a janela está, abre o ajudante e fecha o programa.
    pub fn install(&mut self, back: &Back) {
        let Some(updater) = &self.updater else { return };
        let State::Ready(version) = updater.state() else { return };
        match back.write(&self.folder, version).and_then(|()| updater.install(self.open)) {
            Ok(()) => {
                tracing::info!("fechando para instalar a versão {version}");
                (self.quit)();
            }
            Err(error) => {
                tracing::error!("instalar a versão {version}: {error}");
                self.failed = true;
                let _ = fs::remove_file(self.folder.join(FILE));
            }
        }
    }
}

impl rewindeck_ui::Updates for Updates {
    fn state(&self) -> UpdateState {
        match self.updater.as_ref().map_or(State::Nothing, Updater::state) {
            State::Nothing => UpdateState::Nothing,
            State::Found(version) => UpdateState::Found(version.to_string()),
            State::Downloading(version) => UpdateState::Downloading(version.to_string()),
            State::Ready(version) => UpdateState::Ready(version.to_string()),
            State::Installing(version) => UpdateState::Installing(version.to_string()),
        }
    }

    fn has_failed(&self) -> bool {
        self.failed
    }

    fn apply(&mut self) {
        match self.updater.as_ref().map(Updater::state) {
            Some(State::Ready(_)) => self.asked = true,
            // Pelo Explorador, o navegador abre com os direitos da pessoa, e não como administrador.
            Some(State::Found(version)) => {
                let opened = std::process::Command::new("explorer.exe").arg(rewindeck_update::page(version)).spawn();
                if let Err(error) = opened {
                    tracing::error!("o navegador não abriu: {error}");
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use eframe::egui::{pos2, vec2};
    use rewindeck_ui::Page;

    use super::*;

    #[test]
    fn the_window_comes_back_as_it_was_and_only_once() {
        let folder = tempfile::tempdir().unwrap();
        let place = Rect::from_min_size(pos2(-1500.0, 40.5), vec2(1400.0, 900.0));
        let backs = [
            Back { section: Section::Gallery, video: Some("D:/Vídeos/Um jogo/um.mp4".into()), place: Some(place) },
            Back { section: Section::Settings(Page::Audio), video: None, place: None },
            Back { section: Section::Logs, video: None, place: Some(place) },
        ];
        for back in backs {
            back.write(folder.path(), Version::current()).unwrap();
            assert_eq!(Back::take(folder.path()), Some((back, true)));
            assert_eq!(Back::take(folder.path()), None);
        }
    }

    #[test]
    fn coming_back_with_the_old_version_is_a_failure() {
        let folder = tempfile::tempdir().unwrap();
        let back = Back { section: Section::Driver, video: None, place: None };
        back.write(folder.path(), Version::parse("99.0.0").unwrap()).unwrap();
        assert_eq!(Back::take(folder.path()), Some((back, false)));
        fs::write(folder.path().join(FILE), "{ quebrado").unwrap();
        assert_eq!(Back::take(folder.path()), None);
    }
}
