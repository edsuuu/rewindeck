//! O `config.json`: arquivo ruim nunca impede o programa de abrir, e gravação interrompida nunca deixa meio arquivo.

use std::{
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use rewindeck_core::contract::{Config, Method, MethodChoice, Notice};

pub struct Settings {
    path: PathBuf,
}

impl Settings {
    pub fn new(folder: &Path) -> Self {
        Self { path: folder.join("config.json") }
    }

    fn read(path: &Path) -> io::Result<Config> {
        fs::read(path).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
    }

    /// O que foi guardado antes do último. Perder a última mudança é melhor que perder todas.
    fn previous(&self) -> Option<Config> {
        let config = Self::read(&self.path.with_extension("json.bak")).ok()?;
        tracing::warn!("ajustes recuperados da cópia anterior");
        Some(within_limits(config))
    }

    /// Sem arquivo, ou com um que não abre, vale a cópia anterior. Sem ela, os padrões, com aviso se havia um arquivo.
    /// O que não abre fica guardado ao lado.
    pub fn load(&self) -> (Config, Option<Notice>) {
        match Self::read(&self.path) {
            Ok(config) => (within_limits(config), None),
            Err(error) if error.kind() == ErrorKind::NotFound => (self.previous().unwrap_or_default(), None),
            Err(error) => {
                tracing::error!("ler os ajustes: {error}");
                if let Err(error) = fs::rename(&self.path, self.path.with_extension("invalid.json")) {
                    tracing::error!("guardar os ajustes que não abriram: {error}");
                }
                self.previous().map_or_else(|| (Config::default(), Some(Notice::SettingsReset)), |config| (config, None))
            }
        }
    }

    /// O arquivo anterior vira `config.json.bak`, e o novo só toma o lugar depois de inteiro no disco.
    pub fn save(&self, config: &Config) -> io::Result<()> {
        let folder = self.path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder)?;
        let new = self.path.with_extension("json.new");
        let mut file = File::create(&new)?;
        file.write_all(&serde_json::to_vec_pretty(config)?)?;
        file.sync_all()?;
        drop(file);
        match fs::copy(&self.path, self.path.with_extension("json.bak")) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::rename(new, &self.path)
    }
}

/// A pessoa pode editar o arquivo, e um número absurdo derrubaria o codificador ou o relógio dos quadros.
fn within_limits(mut config: Config) -> Config {
    config.fps = config.fps.clamp(1, 240);
    config.bitrate_mbps = config.bitrate_mbps.clamp(1, 130);
    // O automático já começa pelo NvFBC, e com reserva se ele falhar.
    if config.capture.choice == MethodChoice::Fixed(Method::NvFbc) {
        config.capture.choice = MethodChoice::Auto;
    }
    let audio = &mut config.audio;
    audio.system_volume = audio.system_volume.clamp(0.0, 1.0);
    audio.microphone_volume = audio.microphone_volume.clamp(0.0, 1.0);
    audio.microphone_boost_db = audio.microphone_boost_db.clamp(0.0, 40.0);
    audio.voice.gate_db = audio.voice.gate_db.clamp(-60.0, -20.0);
    config
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A captura de tela existiu até a 0.7. Quem vem de lá tem o atalho dela no arquivo, e não pode perder o resto por isso.
    #[test]
    fn a_shortcut_of_a_removed_action_does_not_reset_the_settings() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(folder.path());
        let combo = |key: &str| format!(r#"{{"control": false, "alt": true, "shift": false, "key": "{key}"}}"#);
        let text = format!(r#"{{"fps": 144, "hotkeys": {{"Overlay": {}, "Screenshot": {}}}}}"#, combo("KeyX"), combo("F1"));
        fs::write(folder.path().join("config.json"), text).unwrap();
        let (config, notice) = settings.load();
        assert_eq!((config.fps, notice), (144, None));
        let kept: Vec<_> = config.hotkeys.iter().map(|(action, combo)| (*action, combo.key.as_str())).collect();
        assert_eq!(kept, [(rewindeck_core::hotkeys::Action::Overlay, "KeyX")]);
    }

    #[test]
    fn a_fixed_nvfbc_becomes_automatic() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(folder.path());
        let mut config = Config::default();
        config.capture.choice = MethodChoice::Fixed(Method::NvFbc);
        settings.save(&config).unwrap();
        assert_eq!(settings.load().0.capture.choice, MethodChoice::Auto);
    }

    #[test]
    fn settings_survive_and_the_previous_ones_become_a_copy() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(&folder.path().join("ainda não existe"));
        assert_eq!(settings.load(), (Config::default(), None));

        let mut config = Config { replay_seconds: 600, ..Default::default() };
        settings.save(&config).unwrap();
        config.capture.last_good.insert("DISPLAY1".into(), Method::Dda);
        settings.save(&config).unwrap();
        assert_eq!(settings.load(), (config, None));
        let copy: Config = serde_json::from_slice(&fs::read(settings.path.with_extension("json.bak")).unwrap()).unwrap();
        assert_eq!((copy.replay_seconds, copy.capture.last_good.len()), (600, 0));
    }

    #[test]
    fn a_broken_or_missing_file_comes_back_from_the_copy() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(folder.path());
        let config = Config { bitrate_mbps: 115, ..Default::default() };
        settings.save(&config).unwrap();
        settings.save(&config).unwrap();
        fs::write(&settings.path, "{").unwrap();
        assert_eq!(settings.load(), (config.clone(), None));
        assert!(!settings.path.exists());
        assert_eq!(settings.load(), (config, None));
    }

    #[test]
    fn a_broken_file_goes_back_to_default_and_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(folder.path());
        for broken in [&b"{ \"fps\": "[..], b"7", b"{\"fps\": \"sessenta\"}", b"\xFF\xFE", b""] {
            fs::write(&settings.path, broken).unwrap();
            assert_eq!(settings.load(), (Config::default(), Some(Notice::SettingsReset)));
            assert_eq!(fs::read(folder.path().join("config.invalid.json")).unwrap(), broken);
            assert_eq!(settings.load(), (Config::default(), None), "o aviso sai uma vez só");
        }
    }

    #[test]
    fn numbers_nobody_can_use_come_back_to_the_limits() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::new(folder.path());
        fs::write(&settings.path, r#"{"fps": 0, "bitrate_mbps": 4000000000, "audio": {"system_volume": -3.5, "microphone_volume": 1e30}}"#)
            .unwrap();
        let (config, notice) = settings.load();
        assert_eq!((config.fps, config.bitrate_mbps, notice), (1, 130, None));
        assert_eq!((config.audio.system_volume, config.audio.microphone_volume), (0.0, 1.0));
    }
}
