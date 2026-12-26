//! O registro em arquivo. Ele tem teto: um programa que fica aberto o dia inteiro não pode encher o disco com texto.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    sync::Mutex,
};

use rewindeck_core::{contract::Notice, text::Language};
use rewindeck_ui::notice_text;
use tracing::{Level, Subscriber};
use tracing_subscriber::{
    filter::Targets,
    fmt::{MakeWriter, format::Writer, time::FormatTime},
    layer::SubscriberExt,
    util::SubscriberInitExt,
};

/// O nome do arquivo atual, na pasta dos registros.
pub const FILE: &str = "rewindeck.log";
/// E do anterior, que ele vira quando enche.
pub const OLD_FILE: &str = "rewindeck.old.log";

/// De cada um dos dois arquivos, o atual e o anterior.
const LIMIT: u64 = 1 << 20;

struct CappedFile {
    path: PathBuf,
    file: File,
    written: u64,
}

impl CappedFile {
    fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(Self { path, file, written })
    }
}

impl Write for CappedFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.written + bytes.len() as u64 > LIMIT {
            // No Windows arquivo aberto troca de nome sem problema: a biblioteca padrão abre compartilhado para isso.
            fs::rename(&self.path, self.path.with_file_name(OLD_FILE))?;
            *self = Self::open(self.path.clone())?;
        }
        let written = self.file.write(bytes)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// A hora do relógio da pessoa, que é a que ela vai lembrar: `2026-12-24 18:07:58.129`.
struct WallClock;

impl FormatTime for WallClock {
    fn format_time(&self, writer: &mut Writer<'_>) -> std::fmt::Result {
        #[cfg(windows)]
        let [year, month, day, hour, minute, second, thousandth] = rewindeck_win::clock::local_time();
        // Só na demonstração, onde a hora não diz nada a ninguém.
        #[cfg(not(windows))]
        let [year, month, day, hour, minute, second, thousandth] = [2000, 1, 1, 0, 0, 0, 0];
        write!(writer, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{thousandth:03}")
    }
}

/// Do Rewindeck, tudo; das bibliotecas, só os problemas.
pub fn subscriber(writer: impl for<'a> MakeWriter<'a> + Send + Sync + 'static) -> impl Subscriber + Send + Sync {
    let wanted = Targets::new().with_default(Level::WARN).with_target("rewindeck", Level::INFO);
    tracing_subscriber::fmt().with_ansi(false).with_timer(WallClock).with_writer(writer).finish().with(wanted)
}

/// O que a pessoa viu na tela fica também no registro.
pub fn record(notice: &Notice) {
    let text = notice_text(Language::Portuguese, notice);
    match notice {
        // Quem avisa destes já escreve o motivo inteiro.
        Notice::Failed { .. } | Notice::MethodSwitched { .. } => {}
        Notice::ReplaySaved { path, .. } | Notice::RecordingSaved { path } => {
            tracing::info!("{text}: {}", path.display());
        }
        Notice::CaptureFailed { reason } => tracing::warn!("{text}: {reason}"),
        Notice::NoSpace { .. }
        | Notice::HotkeyTaken { .. }
        | Notice::ProtectedContent { .. }
        | Notice::NvFbcOff
        | Notice::Restarted { .. }
        | Notice::EncoderFallback { .. }
        | Notice::FramesDropped { .. }
        | Notice::SettingsReset
        | Notice::VideosFolderUnavailable
        | Notice::NvidiaAppOpen => tracing::warn!("{text}"),
        _ => tracing::info!("{text}"),
    }
}

/// Sem console, um defeito sumiria sem deixar rastro.
pub fn start(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    subscriber(Mutex::new(CappedFile::open(folder.join(FILE))?)).init();
    tracing::info!("Rewindeck v{} aberto", env!("CARGO_PKG_VERSION"));
    panic::set_hook(Box::new(|info| tracing::error!("defeito: {info}")));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_log_never_passes_the_limit() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("rewindeck.log");
        let line = [b'a'; 1000];
        for _ in 0..3 {
            let mut file = CappedFile::open(path.clone()).unwrap();
            (0..1500).for_each(|_| file.write_all(&line).unwrap());
        }
        let sizes: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().metadata().unwrap().len()).collect();
        assert_eq!(sizes.len(), 2);
        assert!(sizes.iter().all(|size| *size <= LIMIT), "{sizes:?}");
        assert_eq!(sizes.iter().sum::<u64>() % 1000, 0, "nenhuma linha se perde no meio");
    }
}
