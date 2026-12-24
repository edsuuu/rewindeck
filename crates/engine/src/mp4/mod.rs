//! MP4 híbrido: fragmentado enquanto grava, comum quando termina.
//!
//! ```text
//! gravando:   [ftyp][free 16][moov sem amostras][moof][mdat][moof][mdat]...
//! terminado:  [ftyp][mdat 64 bits ........ cobre tudo até aqui ........][moov completo]
//! ```

mod codec;
mod copy;
mod read;
mod write;

use mp4_atom::Codec as SampleEntry;
use rewindeck_core::contract::{Error, Track};

pub use codec::parameter_sets;
pub(crate) use codec::{is_key, pictures, sample};
pub(crate) use copy::{Pieces, assemble};
pub use read::{Summary, inspect};
pub use write::{SoundTrack, Writer};
pub(crate) use write::{scaled, tracks};

/// Uma trilha e onde está cada amostra dela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackIndex {
    pub id: u32,
    pub timescale: u32,
    pub samples: Vec<Sample>,
    entry: SampleEntry,
    /// Largura e altura. Som não tem.
    pub(crate) size: Option<(u16, u16)>,
    /// Amostras de som que não tocam: as que o codificador pôs antes da primeira de verdade e as de antes do corte.
    delay: u32,
    /// Quadros fora da ordem de exibição. Nenhum arquivo nosso tem.
    reordered: bool,
}

/// Um quadro, um pacote de som ou, no som sem compressão, um trecho inteiro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub start: u64,
    pub duration: u32,
    pub size: u32,
    pub offset: u64,
    pub key: bool,
}

impl TrackIndex {
    pub(crate) fn end(&self) -> u64 {
        self.samples.last().map_or(0, |last| last.start + u64::from(last.duration))
    }

    /// A mesma trilha, ainda sem nenhuma amostra.
    pub(crate) fn emptied(&self) -> Self {
        Self { samples: Vec::new(), entry: self.entry.clone(), ..*self }
    }

    pub(crate) fn reordered(&self) -> bool {
        self.reordered
    }

    /// Fica só com o que toca de `start` até `end`, na escala da trilha, e passa a contar de `start`.
    pub(crate) fn keep(&mut self, start: u64, end: u64) {
        // Onde o corte cai nas amostras, que contam com as que não tocam.
        let (start, end) = (start + u64::from(self.delay), end + u64::from(self.delay));
        let mut first = self.samples.partition_point(|sample| sample.start + u64::from(sample.duration) <= start);
        // O AAC só toca certo depois de ler o pacote anterior, que fica no arquivo e não toca.
        if self.size.is_none() && self.frame_bytes().is_none() {
            first = first.saturating_sub(1);
        }
        self.samples.drain(..first);
        self.samples.truncate(self.samples.partition_point(|sample| sample.start < end));
        let Some(origin) = self.samples.first().map(|sample| sample.start.min(start)) else { return };
        self.delay = (start - origin) as u32;
        for sample in &mut self.samples {
            sample.start -= origin;
        }
        // O som que passa do fim é cortado pela lista de edição. O último quadro precisa sair da tela na hora.
        if let Some(last) = self.samples.last_mut().filter(|_| self.size.is_some()) {
            last.duration = last.duration.min((end - origin - last.start) as u32);
        }
    }

    /// Bytes de cada amostra do som sem compressão. Para o MP4 ali uma amostra é um instante, e não um pacote.
    fn frame_bytes(&self) -> Option<u32> {
        match &self.entry {
            SampleEntry::Ipcm(pcm) => Some((u32::from(pcm.audio.channel_count) * u32::from(pcm.audio.sample_size) / 8).max(1)),
            _ => None,
        }
    }
}

pub fn track_id(track: Track) -> u32 {
    match track {
        Track::Video => 1,
        Track::System => 2,
        Track::Microphone => 3,
    }
}

fn invalid(error: mp4_atom::Error) -> Error {
    match error {
        mp4_atom::Error::Io(error) => Error::Io(error),
        error => Error::InvalidFile(error.to_string()),
    }
}
