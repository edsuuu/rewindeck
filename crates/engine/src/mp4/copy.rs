use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

use rewindeck_core::contract::Error;

use super::{
    TrackIndex,
    write::{file_type, media_header, movie},
};
use crate::sources::Output;

const BLOCK: u64 = 4 << 20;
/// Quanto pode ficar só na memória do sistema antes de ir para o disco. Sem isto ele junta gigabytes e os escreve de uma vez,
/// com a gravação esperando atrás.
const UNSYNCED: u64 = 16 * BLOCK;

/// De onde sai cada byte de um arquivo novo, na ordem.
#[derive(Default)]
pub(crate) struct Pieces<'a> {
    list: Vec<(&'a Path, Range<u64>)>,
    length: u64,
}

impl<'a> Pieces<'a> {
    /// Devolve onde o pedaço vai ficar, contado do primeiro. Pedaços vizinhos no mesmo arquivo viram um só.
    pub fn add(&mut self, file: &'a Path, offset: u64, size: u32) -> u64 {
        let at = self.length;
        self.length += u64::from(size);
        let end = offset.saturating_add(size.into());
        match self.list.last_mut() {
            Some((last, range)) if *last == file && range.end == offset => range.end = end,
            _ => self.list.push((file, offset..end)),
        }
        at
    }
}

/// Escreve um MP4 comum com pedaços de outros arquivos. As posições em `tracks` são as que `Pieces::add` devolveu.
///
/// `step` é chamada antes de cada bloco, com quanto já foi copiado, de 0 a 1. Ela segura a cópia enquanto o disco tiver coisa mais
/// urgente, e um erro dela para tudo.
pub(crate) fn assemble(
    output: &mut dyn Output,
    pieces: &Pieces,
    tracks: &mut [TrackIndex],
    step: &mut dyn FnMut(f32) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut header = file_type()?;
    header.extend(media_header(pieces.length + 16));
    tracks.iter_mut().flat_map(|track| &mut track.samples).for_each(|sample| sample.offset += header.len() as u64);
    let movie = movie(tracks.iter(), false)?;

    output.write_all(&header)?;
    let mut block = Vec::new();
    let (mut copied, mut unsynced) = (0, 0);
    for (path, range) in &pieces.list {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(range.start))?;
        let mut left = range.end - range.start;
        while left > 0 {
            step(copied as f32 / pieces.length as f32)?;
            block.resize(left.min(BLOCK) as usize, 0);
            file.read_exact(&mut block)?;
            output.write_all(&block)?;
            left -= block.len() as u64;
            copied += block.len() as u64;
            unsynced += block.len() as u64;
            if unsynced >= UNSYNCED {
                output.sync()?;
                unsynced = 0;
            }
        }
    }
    output.write_all(&movie)?;
    output.sync()?;
    Ok(())
}
