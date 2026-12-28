//! O replay no disco: a pasta dos trechos, o vídeo que sai deles e a limpeza do que um processo morto deixou.

use std::{
    fs::{self, DirEntry, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
    process,
    sync::Arc,
};

use rewindeck_core::{
    contract::{Codec, Error, Packet, Tick, Track},
    ring::{Cut, Entry, Ring},
};

use crate::{
    disk::OpenFile,
    mp4::{self, Pieces, Sample},
    partial::{self, PARTIAL, Partial, remove},
    recording::Start,
    sources::Output,
};

const FOLDER: &str = "rewindeck-replay-";
const LOCK: &str = "lock";

/// O que o replay precisa para ligar.
pub(crate) struct Opening {
    /// Pasta de temporários, que já existe.
    pub temporary: PathBuf,
    pub window: Tick,
    /// Bytes que ele pode chegar a ocupar.
    pub needed: u64,
    pub codec: Codec,
}

pub(crate) struct Replay {
    /// O arquivo do trecho aberto.
    output: Option<Box<dyn Output>>,
    ring: Ring<Arc<SegmentFile>>,
    folder: Arc<Folder>,
    codec: Codec,
}

impl Replay {
    pub fn open(opening: &Opening) -> io::Result<Self> {
        let folder = Arc::new(Folder::create(&opening.temporary)?);
        Ok(Self { output: None, ring: Ring::new(opening.window), folder, codec: opening.codec })
    }

    pub fn push(&mut self, packet: &Packet, open: &mut OpenFile) -> Result<(), Error> {
        let converted;
        let data = if packet.track == Track::Video {
            converted = mp4::sample(self.codec, &packet.data)?;
            &converted
        } else {
            &packet.data
        };
        let &Packet { track, pts, duration, key, .. } = packet;
        let entry = Entry { track, pts, duration, key, size: data.len() as u32, offset: 0 };
        self.ring.push(entry, |number| {
            let segment = SegmentFile { path: self.folder.path.join(format!("seg-{number:06}.bin")), _folder: self.folder.clone() };
            self.output = Some(open(&segment.path)?);
            Ok::<_, io::Error>(Arc::new(segment))
        })?;
        if let Some(output) = &mut self.output {
            output.write_all(data)?;
        }
        Ok(())
    }

    pub fn cut(&self) -> Option<Cut<Arc<SegmentFile>>> {
        self.ring.cut()
    }

    pub fn mark_saved(&mut self, end: Tick) {
        self.ring.mark_saved(end);
    }

    pub fn forget_saved(&mut self) {
        self.ring.forget_saved();
    }
}

/// Um trecho no disco. Some quando o anel e os salvamentos o largam.
#[derive(Debug)]
pub(crate) struct SegmentFile {
    path: PathBuf,
    _folder: Arc<Folder>,
}

impl Drop for SegmentFile {
    fn drop(&mut self) {
        remove(&self.path);
    }
}

/// A pasta de um replay. A trava fica presa enquanto ela é nossa, inclusive para um salvamento que o replay deixou para trás.
#[derive(Debug)]
struct Folder {
    path: PathBuf,
    lock: File,
}

impl Folder {
    fn create(temporary: &Path) -> io::Result<Self> {
        for number in 1..=u32::MAX {
            let path = temporary.join(format!("{FOLDER}{}-{number}", process::id()));
            match fs::create_dir(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                created => created?,
            }
            // Outro Rewindeck abrindo agora acha a pasta sem trava e a leva embora. Nesse caso, a próxima.
            let at = path.join(LOCK);
            let lock = match File::create_new(&at) {
                Err(error) if matches!(error.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound) => continue,
                lock => lock?,
            };
            match lock.try_lock() {
                Err(TryLockError::WouldBlock) => continue,
                // Pasta de rede pode não ter trava. A limpeza também não a consegue, então nada nosso é apagado por engano.
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                    tracing::warn!("a pasta de temporários não permite travar arquivos");
                }
                Err(TryLockError::Error(error)) => return Err(error),
                Ok(()) => {}
            }
            if at.exists() {
                return Ok(Self { path, lock });
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        remove_folder(&self.path, &self.lock);
    }
}

fn remove_folder(path: &Path, lock: &File) {
    remove(&path.join(LOCK));
    let _ = lock.unlock();
    // Arquivo de outra pessoa lá dentro segura a pasta, de propósito.
    if let Err(error) = fs::remove_dir(path) {
        tracing::warn!("apagar a pasta do replay: {error}");
    }
}

/// O tamanho do vídeo que sai de um corte, com folga para o índice.
pub(crate) fn space(cut: &Cut<Arc<SegmentFile>>) -> u64 {
    let entries = cut.segments.iter().flat_map(|(_, entries)| entries);
    // Uma linha em cada tabela do MP4 ocupa até 36 bytes.
    entries.map(|entry| u64::from(entry.size) + 36).sum::<u64>() + 4_096
}

/// Copia o corte para um vídeo comum. `start` traz o que o arquivo precisa saber; o instante zero é o do corte.
pub(crate) fn save(cut: &Cut<Arc<SegmentFile>>, start: &Start, mut partial: Partial, pause: &mut dyn FnMut()) -> Result<PathBuf, Error> {
    let mut tracks = mp4::tracks(&start.video, start.fps, &start.sound)?;
    let mut pieces = Pieces::default();
    for (segment, entries) in &cut.segments {
        for entry in entries {
            let id = mp4::track_id(entry.track);
            let Some(track) = tracks.iter_mut().find(|track| track.id == id) else { continue };
            let offset = pieces.add(&segment.path, entry.offset, entry.size);
            track.push(Sample { start: 0, duration: 0, size: entry.size, offset, key: entry.key }, entry.pts - cut.start, entry.duration);
        }
    }
    tracks.retain(|track| !track.samples.is_empty());
    mp4::assemble(partial.output.as_mut(), &pieces, &mut tracks, &mut |_| {
        pause();
        Ok(())
    })?;
    Ok(partial.publish()?)
}

/// Apaga o que um processo morto deixou: pastas de replay e vídeos salvos pela metade. Só o que tem a trava livre e os nossos nomes.
///
/// O PID no nome não vale: o Windows reaproveita o número, e a sobra ficaria para sempre.
pub fn clean(temporary: &Path, videos: &Path) {
    let named = |entry: &DirEntry, start: &str, end: &str| {
        entry.file_name().to_str().is_some_and(|name| name.starts_with(start) && name.ends_with(end))
    };
    for entry in entries(temporary) {
        if named(&entry, FOLDER, "") && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let path = entry.path();
            let Some(lock) = unlocked(OpenOptions::new().write(true).create(true).truncate(false), &path.join(LOCK)) else { continue };
            for segment in entries(&path).filter(|entry| named(entry, "seg-", ".bin")) {
                remove(&segment.path());
            }
            remove_folder(&path, &lock);
        }
    }
    let ending = format!(".mp4{PARTIAL}");
    for path in partial::folders(videos).iter().flat_map(|folder| entries(folder)).map(|entry| entry.path()) {
        if partial::is_ours(&path, &ending) && unlocked(OpenOptions::new().write(true), &path).is_some() {
            remove(&path);
        }
    }
}

/// O arquivo com a trava, se ninguém mais a tem.
fn unlocked(options: &OpenOptions, path: &Path) -> Option<File> {
    options.open(path).ok().filter(|file| file.try_lock().is_ok())
}

/// Pasta que não existe ou não abre não tem sobra nossa.
fn entries(folder: &Path) -> impl Iterator<Item = DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}
