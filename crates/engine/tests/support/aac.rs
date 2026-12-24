//! AAC de verdade, vindo do ffmpeg, no lugar do codificador do Windows.

use std::vec;

use rewindeck_core::{
    audio,
    contract::{Error, Packet, Track},
};
use rewindeck_engine::{
    session::NewAudioEncoder,
    sources::{AudioCodec, AudioEncoder},
};

pub const SINE: &str = "sine=frequency=440";
/// Um estalo de 1 ms em cada segundo cheio. O primeiro está na amostra zero.
pub const CLICKS: &str = "aevalsrc='0.9*lt(mod(t,1),0.001)'";
const AAC_DELAY: u32 = 1_024;

/// Repete o AAC do ffmpeg, um quadro por bloco. O começo só tem o atraso do codificador.
pub struct AacEncoder {
    track: Track,
    delay: u32,
    config: Vec<u8>,
    frames: vec::IntoIter<Vec<u8>>,
    position: u64,
}

impl AacEncoder {
    fn next(&mut self) -> Vec<Packet> {
        let pts = audio::tick_of(self.position);
        self.position += audio::BLOCK as u64;
        let duration = audio::tick_of(self.position) - pts;
        self.frames.next().map(|data| Packet { track: self.track, pts, duration, key: true, data }).into_iter().collect()
    }
}

impl AudioEncoder for AacEncoder {
    fn encode(&mut self, _pcm: &[f32]) -> Result<Vec<Packet>, Error> {
        Ok(self.next())
    }

    /// O fim do som ainda está no atraso.
    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        Ok((0..self.delay.div_ceil(audio::BLOCK as u32)).flat_map(|_| self.next()).collect())
    }

    fn delay(&self) -> u32 {
        self.delay
    }

    fn codec(&self) -> AudioCodec {
        AudioCodec::Aac(self.config.clone())
    }
}

/// O mesmo som desde a primeira amostra, em toda trilha e em toda gravação.
pub fn encoder(source: &str, seconds: u32) -> NewAudioEncoder {
    delayed(source, seconds, 0)
}

/// Como `encoder`, com `silence` amostras a mais de atraso. O do Windows é medido, e pode acabar no meio de um pacote.
pub fn delayed(source: &str, seconds: u32, silence: u32) -> NewAudioEncoder {
    let (config, frames) = super::aac_stream(source, seconds, silence);
    let delay = AAC_DELAY + silence;
    Box::new(move |track| {
        Ok(Box::new(AacEncoder { track, delay, config: config.clone(), frames: frames.clone().into_iter(), position: 0 }))
    })
}
