//! Os quadros do trecho, um por vez, prontos para codificar.

use std::{ops::Range, vec};

use rewindeck_core::contract::{Error, SECOND, Tick};
use rewindeck_engine::{excerpt::Excerpt, sources::Frame};
use windows::{
    Win32::Graphics::{Direct3D11::ID3D11Device, Dxgi::IDXGIDevice},
    core::Interface,
};

use super::{decoder::Decoder, framing::Framing, layout::Layout};
use crate::device;

/// A menor vez que a placa dá a um programa.
const LAST_IN_LINE: i32 = -7;

pub struct Footage {
    decoder: Decoder,
    framing: Framing,
    /// Quando cada quadro que falta fica na tela, no relógio do original.
    pictures: vec::IntoIter<Range<Tick>>,
    /// Diferença entre a nossa conta e a do Windows que ainda é o mesmo quadro.
    tolerance: Tick,
    /// O primeiro já saiu na abertura, para provar que o decodificador serve.
    first: Option<Frame>,
}

impl Footage {
    /// Pela placa ou, se ela não der conta, pelo processador.
    pub fn open(excerpt: &Excerpt, layout: Layout) -> Result<Self, Error> {
        match card().and_then(|card| Self::start(excerpt, layout, Some(&card))) {
            Err(error) => {
                tracing::warn!("a placa não decodifica este vídeo, e o processador assume: {error}");
                Self::start(excerpt, layout, None)
            }
            opened => opened,
        }
    }

    pub(super) fn start(excerpt: &Excerpt, layout: Layout, card: Option<&ID3D11Device>) -> Result<Self, Error> {
        let decoder = Decoder::open(excerpt.source(), card, excerpt.key_at())?;
        let tolerance = SECOND / Tick::from(excerpt.fps()) / 4;
        let pictures = excerpt.pictures().into_iter();
        let mut footage = Self { decoder, framing: Framing::new(layout), pictures, tolerance, first: None };
        footage.first = footage.read()?;
        Ok(footage)
    }

    /// `None` depois do último quadro do trecho.
    pub fn next(&mut self) -> Result<Option<Frame>, Error> {
        match self.first.take() {
            None => self.read(),
            first => Ok(first),
        }
    }

    fn read(&mut self) -> Result<Option<Frame>, Error> {
        let Some(wanted) = self.pictures.next() else { return Ok(None) };
        loop {
            let Some((at, picture)) = self.decoder.next()? else {
                return Err(Error::Player("o vídeo acabou antes do fim do trecho".into()));
            };
            // Os que vêm antes do começo só servem para decodificar os outros.
            if at < wanted.start - self.tolerance {
                continue;
            }
            if at > wanted.start + self.tolerance {
                return Err(Error::Player(format!("faltou o quadro de {:.3} s", wanted.start as f64 / SECOND as f64)));
            }
            return self.framing.frame(&picture, wanted.start).map(Some);
        }
    }
}

/// A placa que tem o NVENC, para o quadro não sair dela. Sem ele, a primeira de verdade. A gravação passa na frente.
pub(super) fn card() -> Result<ID3D11Device, Error> {
    let mut adapters = device::adapters()?;
    adapters.retain(|adapter| !adapter.software);
    adapters.sort_by_key(|adapter| !adapter.nvenc);
    let adapter = adapters.first().ok_or_else(|| Error::Player("nenhuma placa de vídeo".into()))?;
    let (device, _) = adapter.create_device()?;
    // SAFETY: chamada COM sobre um objeto vivo.
    if let Err(error) = unsafe { device.cast::<IDXGIDevice>().and_then(|device| device.SetGPUThreadPriority(LAST_IN_LINE)) } {
        tracing::warn!("SetGPUThreadPriority: {error}");
    }
    Ok(device)
}
