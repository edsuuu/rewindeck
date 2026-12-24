//! Codificadores de vídeo e de som.

pub mod aac;
pub mod mf;
pub(crate) mod mft;
pub mod nvenc;
#[allow(clippy::all, dead_code, unused_imports, non_camel_case_types, non_snake_case, non_upper_case_globals, reason = "código gerado")]
mod nvenc_sys;

use rewindeck_core::contract::{Codec, Error};
use rewindeck_engine::sources::Frame;

/// O que o vídeo tem de ser, seja quem for que codifique.
#[derive(Clone, Copy)]
pub struct Settings {
    pub codec: Codec,
    pub size: (u32, u32),
    pub fps: u32,
    pub bitrate_mbps: u32,
}

impl Settings {
    fn bitrate(&self) -> u32 {
        self.bitrate_mbps * 1_000_000
    }

    fn check_size(&self, frame: &Frame) -> Result<(), Error> {
        if (frame.width, frame.height) == self.size {
            return Ok(());
        }
        Err(Error::Encoder(format!("quadro de {} × {} fora do tamanho do vídeo", frame.width, frame.height)))
    }
}

/// Nome do codec em aviso e relatório.
pub fn codec_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "H.264",
        Codec::Hevc => "HEVC",
        Codec::Av1 => "AV1",
    }
}

#[cfg(test)]
mod tests {
    use rewindeck_core::pacing;
    use rewindeck_engine::{
        sim::NumberedSource,
        sources::{Encoder, VideoSource},
    };

    use super::*;

    pub const SETTINGS: Settings = Settings { codec: Codec::H264, size: (320, 192), fps: 60, bitrate_mbps: 8 };

    /// Cada quadro sai uma vez, na ordem e na hora dele, e só é chave o que foi pedido.
    pub fn check_frames_and_keys(encoder: &mut dyn Encoder, Settings { size, fps, .. }: Settings) {
        let mut source = NumberedSource::new(size, fps);
        let mut packets = Vec::new();
        for index in 0..90 {
            let frame = source.latest(pacing::tick_of(index, fps)).unwrap().unwrap();
            packets.extend(encoder.encode(&frame, index, index % 60 == 0).unwrap());
        }
        packets.extend(encoder.flush().unwrap());

        let times: Vec<_> = packets.iter().map(|packet| packet.pts).collect();
        assert_eq!(times, (0..90).map(|index| pacing::tick_of(index, fps)).collect::<Vec<_>>());
        let keys: Vec<_> = packets.iter().zip(0..).filter(|(packet, _)| packet.key).map(|(_, index)| index).collect();
        assert_eq!(keys, [0, 60]);
        assert!(!encoder.codec().parameter_sets.is_empty());
    }
}
