//! Quadros espalhados por um vídeo, pequenos, para a faixa de corte.

use std::path::PathBuf;

use rewindeck_core::contract::{Error, Tick};
use rewindeck_engine::{mp4, sources::Frame};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::{LowPriority, decoder::Decoder, footage, framing::Framing, layout::Layout, start_com};

/// Onde cada quadro precisa caber.
const BOX: (u32, u32) = (192, 108);

pub struct Filmstrip {
    pub video: PathBuf,
    pub count: usize,
}

impl Filmstrip {
    /// Entrega um quadro por vez, do começo ao fim, com a posição dele na faixa. Para quando `push` devolve falso.
    /// Demora: não use na thread da janela.
    pub fn run(&self, push: &mut dyn FnMut(usize, Frame) -> bool) -> Result<(), Error> {
        let _turn = LowPriority::enter();
        start_com();
        let mut sent = 0;
        let mut counted = |index, frame| {
            sent += 1;
            push(index, frame)
        };
        match footage::card().and_then(|card| self.read(Some(&card), 0, &mut counted)) {
            // Pela placa ou, se ela não der conta, pelo processador, de onde ela parou.
            Err(error) => {
                tracing::debug!("a placa não faz a faixa de quadros, e o processador assume: {error}");
                self.read(None, sent, push)
            }
            done => done,
        }
    }

    fn read(&self, card: Option<&ID3D11Device>, first: usize, push: &mut dyn FnMut(usize, Frame) -> bool) -> Result<(), Error> {
        let refused = || Error::InvalidFile("vídeo sem imagem ou sem duração".into());
        let summary = mp4::inspect(&self.video)?;
        let length = summary.length().filter(|length| *length > 0).ok_or_else(refused)?;
        let source = summary.tracks.iter().find_map(|track| track.size).ok_or_else(refused)?;
        let source = (u32::from(source.0) & !1, u32::from(source.1) & !1);
        let layout = Layout { area: [0, 0, source.0, source.1], size: fit(source) };
        let mut framing = Framing::new(layout);
        let mut decoder = Decoder::open(&self.video, card, 0)?;
        for index in first..self.count {
            // O meio do pedaço da faixa que este quadro ocupa. O quadro-chave de antes serve, e é o que sai rápido.
            let at = length * (2 * index as Tick + 1) / (2 * self.count as Tick);
            decoder.seek(at)?;
            let Some((at, picture)) = decoder.next()? else { return Err(refused()) };
            if !push(index, framing.frame(&picture, at)?) {
                break;
            }
        }
        Ok(())
    }
}

/// A imagem inteira dentro de `BOX`, sem esticar, com lados pares.
fn fit((width, height): (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(BOX.0) / f64::from(width.max(1))).min(f64::from(BOX.1) / f64::from(height.max(1))).min(1.0);
    let side = |pixels: u32| ((f64::from(pixels) * scale / 2.0).round() as u32 * 2).max(2);
    (side(width), side(height))
}
