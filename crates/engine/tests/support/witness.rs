//! Quem viu cada pacote sair do codificador, para comparar com o que chegou ao arquivo.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Mutex},
};

use rewindeck_core::contract::{Error, Packet, Tick};
use rewindeck_engine::{
    mp4,
    sources::{CodecConfig, Encoder, Frame},
};
use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];

#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub pts: Tick,
    pub key: bool,
    pub size: u64,
    pub hash: Hash,
}

/// Anota cada pacote que o codificador entrega, com o resumo da imagem.
pub struct WitnessedEncoder {
    inner: Box<dyn Encoder>,
    pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl WitnessedEncoder {
    pub fn new(inner: Box<dyn Encoder>) -> Self {
        Self::sharing(inner, Arc::default())
    }

    /// Continua a lista de outro codificador.
    pub fn sharing(inner: Box<dyn Encoder>, seen: Arc<Mutex<Vec<Seen>>>) -> Self {
        Self { inner, seen }
    }

    fn note(&self, packets: Vec<Packet>) -> Vec<Packet> {
        let seen = |packet: &Packet| Seen {
            pts: packet.pts,
            key: packet.key,
            size: packet.data.len() as u64,
            hash: hash(annex_b_units(&packet.data)),
        };
        self.seen.lock().unwrap().extend(packets.iter().map(seen));
        packets
    }
}

impl Encoder for WitnessedEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        self.inner.encode(frame, index, force_key).map(|packets| self.note(packets))
    }

    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        self.inner.flush().map(|packets| self.note(packets))
    }

    fn codec(&self) -> CodecConfig {
        self.inner.codec()
    }
}

/// Resumo só das unidades de imagem: delimitador e parâmetros não ficam dentro das amostras do MP4.
fn hash<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Hash {
    let mut digest = Sha256::new();
    for unit in units.into_iter().filter(|unit| ![7, 8, 9].contains(&(unit[0] & 0x1F))) {
        digest.update((unit.len() as u64).to_le_bytes());
        digest.update(unit);
    }
    digest.finalize().into()
}

fn annex_b_units(stream: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<_> = stream.windows(3).enumerate().filter(|(_, bytes)| *bytes == [0, 0, 1]).map(|(at, _)| at).collect();
    let ends = starts.iter().skip(1).copied().chain([stream.len()]);
    let units = starts.iter().zip(ends).map(|(start, end)| &stream[start + 3..end]);
    // O zero que sobra é do código de início seguinte, de 4 bytes: uma unidade nunca acaba em zero.
    units.map(|unit| &unit[..unit.iter().rposition(|&byte| byte != 0).unwrap() + 1]).collect()
}

/// Lê cada amostra do vídeo no lugar que o índice aponta.
pub fn hashes_in_file(path: &Path) -> Vec<Hash> {
    let mut file = File::open(path).unwrap();
    let mut sample_hash = |sample: &mp4::Sample| {
        let mut data = vec![0; sample.size as usize];
        file.seek(SeekFrom::Start(sample.offset)).unwrap();
        file.read_exact(&mut data).unwrap();
        let mut rest = &data[..];
        let units = std::iter::from_fn(|| {
            let (length, after) = rest.split_first_chunk::<4>()?;
            let (unit, after) = after.split_at(u32::from_be_bytes(*length) as usize);
            rest = after;
            Some(unit)
        });
        hash(units)
    };
    mp4::inspect(path).unwrap().tracks[0].samples.iter().map(&mut sample_hash).collect()
}
