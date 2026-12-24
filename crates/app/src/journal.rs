//! O registro lido de volta, para o painel de logs da janela.

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use rewindeck_ui::{Entry, Journal, Outcome, Severity};

use crate::{log, shell::open_folder};

/// As mais novas que o painel guarda.
const KEPT: usize = 5000;
const PERIOD: Duration = Duration::from_millis(500);
/// O tamanho de `2026-12-24 18:07:58.129`.
const STAMP: usize = 23;

pub struct LogJournal {
    folder: PathBuf,
    entries: Vec<Entry>,
    read_at: Option<Instant>,
    /// Tamanho e hora do arquivo na última leitura.
    seen: Option<(u64, SystemTime)>,
}

impl LogJournal {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, entries: Vec::new(), read_at: None, seen: None }
    }

    // ponytail: relê os dois arquivos inteiros, no máximo 2 MB, quando mudam. Se pesar, a subida é ler só o que cresceu.
    fn read(&mut self) {
        self.entries.clear();
        for name in [log::OLD_FILE, log::FILE] {
            let Ok(bytes) = fs::read(self.folder.join(name)) else { continue };
            for line in String::from_utf8_lossy(&bytes).lines() {
                match (entry(line), self.entries.last_mut()) {
                    (Some(entry), _) => self.entries.push(entry),
                    // Um recado de várias linhas.
                    (None, Some(last)) => {
                        last.text.push('\n');
                        last.text.push_str(line);
                    }
                    (None, None) => {}
                }
            }
        }
        self.entries.drain(..self.entries.len().saturating_sub(KEPT));
    }
}

impl Journal for LogJournal {
    fn follow(&mut self) -> &[Entry] {
        if self.read_at.is_none_or(|at| at.elapsed() >= PERIOD) {
            self.read_at = Some(Instant::now());
            let now = fs::metadata(self.folder.join(log::FILE)).and_then(|file| Ok((file.len(), file.modified()?))).ok();
            if now != self.seen {
                self.seen = now;
                self.read();
            }
        }
        &self.entries
    }

    fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn open_folder(&mut self) -> Outcome {
        open_folder(&self.folder)
    }
}

/// `2026-12-24 18:07:58.129  WARN rewindeck_win::fps: o recado`.
fn entry(line: &str) -> Option<Entry> {
    let (at, rest) = line.split_at_checked(STAMP)?;
    if !at.starts_with(|first: char| first.is_ascii_digit()) {
        return None;
    }
    let (level, rest) = rest.trim_start().split_once(' ')?;
    let severity = match level {
        "ERROR" => Severity::Error,
        "WARN" => Severity::Warning,
        "INFO" => Severity::Info,
        _ => return None,
    };
    let (source, text) = rest.split_once(": ")?;
    Some(Entry { at: at.into(), severity, source: source.into(), text: text.into() })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{fs::File, sync::Mutex};

    use super::*;

    #[test]
    fn what_is_logged_comes_back_and_libraries_only_complain() {
        let folder = tempfile::tempdir().unwrap();
        let file = File::create(folder.path().join(log::FILE)).unwrap();
        let mut journal = LogJournal::new(folder.path().into());
        assert_eq!(journal.follow(), []);
        tracing::subscriber::with_default(log::subscriber(Mutex::new(file)), || {
            tracing::info!("Gravação salva: C:\\Vídeos\\a.mp4");
            tracing::info!(target: "wgpu_hal::vulkan", "barulho");
            tracing::warn!(target: "wgpu_hal::vulkan", "problema");
            tracing::error!("defeito\nem duas linhas");
        });
        journal.read_at = None;
        let read = journal.follow();
        let found: Vec<_> = read.iter().map(|entry| (entry.severity, entry.source.as_str(), entry.text.as_str())).collect();
        let here = "rewindeck::journal::tests";
        assert_eq!(
            found,
            [
                (Severity::Info, here, "Gravação salva: C:\\Vídeos\\a.mp4"),
                (Severity::Warning, "wgpu_hal::vulkan", "problema"),
                (Severity::Error, here, "defeito\nem duas linhas"),
            ]
        );
        assert!(read.iter().all(|entry| entry.at.len() == STAMP && entry.at.starts_with("20")), "{read:?}");
    }

    #[test]
    fn the_older_file_comes_first() {
        let folder = tempfile::tempdir().unwrap();
        let line = |text: &str| format!("2026-12-24 18:07:58.129  INFO rewindeck: {text}\n");
        fs::write(folder.path().join(log::OLD_FILE), format!("resto cortado\n{}", line("velho"))).unwrap();
        fs::write(folder.path().join(log::FILE), line("novo")).unwrap();
        let mut journal = LogJournal::new(folder.path().into());
        let texts: Vec<_> = journal.follow().iter().map(|entry| entry.text.clone()).collect();
        assert_eq!(texts, ["velho", "novo"]);
    }
}
