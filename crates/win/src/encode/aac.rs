//! AAC pelo codificador de som do Windows.

use std::sync::OnceLock;

use rewindeck_core::{
    audio::{self, BLOCK},
    contract::{Error, Packet, Track},
};
use rewindeck_engine::sources::{AudioCodec, AudioEncoder};
use windows::{Win32::Media::MediaFoundation::*, core::GUID};

use super::{
    mf,
    mft::{self, Mft},
};
use crate::encoder_error;

/// 192 kbps, o maior que o codificador do Windows aceita em estéreo.
const BYTES_PER_SECOND: u32 = 24_000;
/// `AudioSpecificConfig` de AAC-LC, 48 kHz, estéreo, 1024 amostras por quadro.
const CONFIG: [u8; 2] = [0x11, 0x90];
/// Atraso suposto quando não dá para medir: o silêncio que entra na frente mais um quadro.
const USUAL_DELAY: u32 = 2 * BLOCK as u32;
const LARGEST_DELAY: u32 = 8 * BLOCK as u32;

pub struct AacEncoder {
    track: Track,
    mft: Mft,
    delay: u32,
    /// Amostras de verdade que já entraram.
    received: u64,
    /// Quadros que já saíram.
    packets: u64,
}

impl AacEncoder {
    pub fn new(track: Track) -> Result<Self, Error> {
        static DELAY: OnceLock<u32> = OnceLock::new();
        mf::start()?;
        let delay = match DELAY.get() {
            Some(delay) => *delay,
            None => {
                let delay = measure_delay().unwrap_or_else(|error| {
                    tracing::warn!("o atraso do AAC não pôde ser medido, e vale o de costume: {error}");
                    USUAL_DELAY
                });
                *DELAY.get_or_init(|| delay)
            }
        };
        Self::open(track, delay)
    }

    /// Um quadro de silêncio entra antes de tudo: o codificador do Windows abafa o começo do que recebe e recusa som curto demais.
    fn open(track: Track, delay: u32) -> Result<Self, Error> {
        let mft = open(MFT_CATEGORY_AUDIO_ENCODER, None, Some(MFAudioFormat_AAC))?;
        let input = media_type(&MFAudioFormat_PCM, &[(MF_MT_AUDIO_BITS_PER_SAMPLE, 16)])?;
        let output = [(MF_MT_AUDIO_BITS_PER_SAMPLE, 16), (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, BYTES_PER_SECOND)];
        let output = media_type(&MFAudioFormat_AAC, &output)?;
        // SAFETY: chamadas COM sobre objetos vivos.
        unsafe {
            mft.transform.SetInputType(0, &input, 0).map_err(encoder_error("SetInputType do AAC"))?;
            mft.transform.SetOutputType(0, &output, 0).map_err(encoder_error("SetOutputType do AAC"))?;
        }
        mft.start()?;
        let mut encoder = Self { track, mft, delay, received: 0, packets: 0 };
        encoder.send(&[])?;
        Ok(encoder)
    }

    /// Um quadro inteiro. O que falta em `pcm` é silêncio.
    fn send(&mut self, pcm: &[f32]) -> Result<Vec<Vec<u8>>, Error> {
        let samples = pcm.iter().copied().chain(std::iter::repeat(0.0)).take(BLOCK * 2);
        let bytes: Vec<u8> = samples.flat_map(|sample| ((sample * f32::from(i16::MAX)).round() as i16).to_le_bytes()).collect();
        // A hora não importa: quem conta o tempo é o número do pacote.
        let outputs = self.mft.send(&mft::sample(&bytes, 0, audio::tick_of(BLOCK as u64))?)?;
        outputs.iter().map(mft::bytes).collect()
    }

    /// `end` é onde o som acaba, contado com o atraso. O último pacote vai só até lá, e os seguintes não existem.
    fn packets(&mut self, frames: Vec<Vec<u8>>, end: u64) -> Vec<Packet> {
        let mut packets = Vec::new();
        for data in frames {
            let start = self.packets * BLOCK as u64;
            if start >= end {
                break;
            }
            self.packets += 1;
            let pts = audio::tick_of(start);
            let duration = audio::tick_of(end.min(start + BLOCK as u64)) - pts;
            packets.push(Packet { track: self.track, pts, duration, key: true, data });
        }
        packets
    }
}

impl AudioEncoder for AacEncoder {
    fn encode(&mut self, pcm: &[f32]) -> Result<Vec<Packet>, Error> {
        self.received += pcm.len() as u64 / 2;
        let frames = self.send(pcm)?;
        Ok(self.packets(frames, u64::MAX))
    }

    /// O fim do som ainda está no atraso do codificador: silêncio empurra ele para fora.
    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        let mut frames = Vec::new();
        for _ in 0..self.delay.div_ceil(BLOCK as u32) + 1 {
            frames.extend(self.send(&[])?);
        }
        for sample in self.mft.drain()? {
            frames.push(mft::bytes(&sample)?);
        }
        Ok(self.packets(frames, u64::from(self.delay) + self.received))
    }

    fn delay(&self) -> u32 {
        self.delay
    }

    fn codec(&self) -> AudioCodec {
        AudioCodec::Aac(CONFIG.to_vec())
    }
}

fn open(category: GUID, input: Option<GUID>, output: Option<GUID>) -> Result<Mft, Error> {
    let found = mft::list(category, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, MFMediaType_Audio, input, output)?;
    Mft::open(found.first().ok_or_else(|| Error::Encoder("este Windows não tem AAC".into()))?)
}

fn media_type(format: &GUID, values: &[(GUID, u32)]) -> Result<IMFMediaType, Error> {
    // SAFETY: grava valores num objeto recém-criado.
    let fill = || unsafe {
        let media_type = MFCreateMediaType()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, format)?;
        media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, audio::RATE)?;
        media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        for (name, value) in values {
            media_type.SetUINT32(name, *value)?;
        }
        Ok(media_type)
    };
    fill().map_err(encoder_error("IMFMediaType"))
}

/// A Microsoft não documenta o atraso, e o codificador já mudou entre versões do Windows. Então ele é medido, uma vez por execução:
/// um estalo num lugar conhecido entra no codificador, e o decodificador diz onde ele saiu.
fn measure_delay() -> Result<u32, Error> {
    const CLICK: usize = 4 * BLOCK + BLOCK / 2;
    let mut pcm = vec![0.0; 8 * BLOCK * 2];
    pcm[CLICK * 2..CLICK * 2 + 2].fill(0.9);
    let mut encoder = AacEncoder::open(Track::System, LARGEST_DELAY)?;
    let (position, _) = loudest(&round_trip(&mut encoder, &pcm)?);
    let delay = position.checked_sub(CLICK).and_then(|delay| u32::try_from(delay).ok()).filter(|delay| *delay < LARGEST_DELAY);
    let delay = delay.ok_or_else(|| Error::Encoder(format!("o estalo saiu na amostra {position}")))?;
    tracing::info!("atraso do AAC: {delay} amostras");
    Ok(delay)
}

/// Codifica e decodifica. Devolve o canal esquerdo, com a primeira amostra do primeiro pacote na posição zero.
fn round_trip(encoder: &mut AacEncoder, pcm: &[f32]) -> Result<Vec<f32>, Error> {
    let mut packets = Vec::new();
    for block in pcm.chunks(BLOCK * 2) {
        packets.extend(encoder.encode(block)?);
    }
    packets.extend(encoder.flush()?);

    let mut decoder = open(MFT_CATEGORY_AUDIO_DECODER, Some(MFAudioFormat_AAC), None)?;
    let input = media_type(&MFAudioFormat_AAC, &[(MF_MT_AAC_PAYLOAD_TYPE, 0)])?;
    // Os 12 bytes de `HEAACWAVEINFO` que vêm depois do `WAVEFORMATEX`: tudo zero é AAC sem cabeçalho por quadro.
    let description = [&[0; 12][..], &CONFIG].concat();
    // SAFETY: chamadas COM sobre objetos vivos.
    let configure = || unsafe {
        input.SetBlob(&MF_MT_USER_DATA, &description)?;
        decoder.transform.SetInputType(0, &input, 0)?;
        let offered = (0..).map_while(|index| decoder.transform.GetOutputAvailableType(0, index).ok());
        let float = offered.into_iter().find(|offered| offered.GetGUID(&MF_MT_SUBTYPE).is_ok_and(|format| format == MFAudioFormat_Float));
        decoder.transform.SetOutputType(0, float.as_ref().ok_or(MF_E_INVALIDMEDIATYPE)?, 0)
    };
    configure().map_err(encoder_error("decodificador AAC"))?;
    decoder.start()?;
    let mut decoded = Vec::new();
    for packet in &packets {
        decoded.extend(decoder.send(&mft::sample(&packet.data, packet.pts, packet.duration)?)?);
    }
    decoded.extend(decoder.drain()?);
    let mut left = Vec::new();
    for sample in &decoded {
        left.extend(mft::bytes(sample)?.as_chunks::<8>().0.iter().map(|[a, b, c, d, ..]| f32::from_le_bytes([*a, *b, *c, *d])));
    }
    // Decodificador que engole o começo do fluxo desloca tudo para trás.
    let swallowed = (packets.len() * BLOCK).saturating_sub(left.len());
    Ok([vec![0.0; swallowed], left].concat())
}

fn loudest(samples: &[f32]) -> (usize, f32) {
    let louder =
        |best: (usize, f32), (position, sample): (usize, &f32)| if sample.abs() > best.1 { (position, sample.abs()) } else { best };
    samples.iter().enumerate().fold((0, 0.0), louder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_the_first_sample_comes_out_right_after_the_delay() {
        if mf::available().is_err() {
            eprintln!("pulado: sem Media Foundation");
            return;
        }
        crate::start().unwrap();
        // O último bloco vem menor, como no fim de uma gravação.
        for length in [100, 5 * BLOCK, 5 * BLOCK + 100] {
            let mut encoder = AacEncoder::new(Track::System).unwrap();
            let mut pcm = vec![0.0; length * 2];
            pcm[..2].fill(0.9);
            let (position, volume) = loudest(&round_trip(&mut encoder, &pcm).unwrap());
            assert!(volume > 0.3, "estalo sumiu: {volume}");
            assert!(position.abs_diff(encoder.delay() as usize) <= 2, "{position} contra {}", encoder.delay());
        }
    }

    #[test]
    fn the_packets_cover_the_delay_and_the_sound_and_nothing_else() {
        if mf::available().is_err() {
            eprintln!("pulado: sem Media Foundation");
            return;
        }
        crate::start().unwrap();
        let mut encoder = AacEncoder::new(Track::System).unwrap();
        let mut packets = encoder.encode(&vec![0.1; BLOCK * 2]).unwrap();
        packets.extend(encoder.encode(&[0.1; 200]).unwrap());
        packets.extend(encoder.flush().unwrap());
        let last = packets.last().unwrap();
        assert_eq!(last.pts + last.duration, audio::tick_of(u64::from(encoder.delay()) + BLOCK as u64 + 100));
        assert!(packets.windows(2).all(|pair| pair[0].pts + pair[0].duration == pair[1].pts));
    }
}
