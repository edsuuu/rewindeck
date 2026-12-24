//! Refaz a imagem do trecho: decodifica, recorta, codifica em H.264 e entrega ao arquivo novo, que copia o som.

use std::path::{Path, PathBuf};

use rewindeck_core::{
    contract::{Codec, Error, Packet, Tick},
    pacing,
};
use rewindeck_engine::{
    excerpt::{Excerpt, Rewrite},
    sources::Encoder,
};

use super::{footage::Footage, layout::Layout};
use crate::{
    assemble::{self, EncoderChoice},
    encode::Settings,
};

/// O menor e o maior que a tela de ajustes do gravador oferece, em Mbps. Um vídeo nosso só fica abaixo do menor quando a tela quase
/// não mudou, e codificar de novo com tão pouco estragaria a imagem.
const BITRATES: (u64, u64) = (10, 130);

pub struct Transcoder<'a> {
    excerpt: &'a Excerpt,
    settings: Settings,
    layout: Layout,
    /// Começo e duração de cada quadro no arquivo novo.
    times: Vec<(Tick, Tick)>,
}

impl<'a> Transcoder<'a> {
    pub fn new(excerpt: &'a Excerpt, layout: Layout) -> Self {
        let bitrate_mbps = excerpt.bitrate().div_ceil(1_000_000).clamp(BITRATES.0, BITRATES.1) as u32;
        let settings = Settings { codec: Codec::H264, size: layout.size, fps: excerpt.fps(), bitrate_mbps };
        let pictures = excerpt.pictures();
        let start = pictures.first().map_or(0, |first| first.start);
        let times = pictures.into_iter().map(|picture| (picture.start - start, picture.end - picture.start)).collect();
        Self { excerpt, settings, layout, times }
    }

    pub fn run(&self, wanted: &Path, step: &mut dyn FnMut(f32) -> Result<(), Error>) -> Result<PathBuf, Error> {
        let footage = Footage::open(self.excerpt, self.layout)?;
        let (encoder, notice) = assemble::encoder(EncoderChoice::Auto, self.settings)?;
        if let Some(notice) = notice {
            tracing::warn!("exportação: {notice:?}");
        }
        self.encode(footage, encoder, wanted, step)
    }

    pub(super) fn encode(
        &self,
        mut footage: Footage,
        mut encoder: Box<dyn Encoder>,
        wanted: &Path,
        step: &mut dyn FnMut(f32) -> Result<(), Error>,
    ) -> Result<PathBuf, Error> {
        let mut rewrite = None;
        let mut last = None;
        for (index, &(at, _)) in (0..).zip(&self.times) {
            step(index as f32 / self.times.len() as f32)?;
            let frame = footage.next()?.ok_or_else(|| Error::Player("faltaram quadros no trecho".into()))?;
            // Uma chave por segundo, como na gravação: o vídeo novo também pode ser cortado e percorrido.
            let second = pacing::index_at(at, self.settings.fps);
            let force_key = pacing::starts_second(last.replace(second), second, self.settings.fps);
            for packet in encoder.encode(&frame, index, force_key)? {
                self.write(packet, encoder.as_ref(), wanted, &mut rewrite)?;
            }
        }
        for packet in encoder.flush()? {
            self.write(packet, encoder.as_ref(), wanted, &mut rewrite)?;
        }
        rewrite.ok_or_else(|| Error::Encoder("o codificador não devolveu nada".into()))?.finish()
    }

    /// O codificador recebe os quadros em fila, sem buracos. Aqui cada pacote volta para a hora do quadro dele.
    fn write(&self, packet: Packet, encoder: &dyn Encoder, wanted: &Path, rewrite: &mut Option<Rewrite>) -> Result<(), Error> {
        let index = pacing::index_at(packet.pts, self.settings.fps) as usize;
        let &(pts, duration) = self.times.get(index).ok_or_else(|| Error::Encoder(format!("o pacote {index} não é de nenhum quadro")))?;
        let rewrite = match rewrite {
            Some(rewrite) => rewrite,
            // Só o primeiro pacote traz os parâmetros que o arquivo precisa saber.
            none => none.insert(self.excerpt.rewrite(wanted, &encoder.codec())?),
        };
        rewrite.push(&Packet { pts, duration, ..packet })
    }
}
