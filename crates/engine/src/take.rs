//! O som de um destino. A gravação e o replay começam em horas diferentes, e cada um tem o seu, alinhado ao próprio começo.

use rewindeck_core::{
    audio::{Mixer, PcmBlock},
    contract::{AudioConfig, Error, Packet, Tick, Track},
};

use crate::{mp4::SoundTrack, sources::AudioEncoder};

#[derive(Default)]
pub(crate) struct Take {
    /// Instante do primeiro quadro.
    pub start: Option<Tick>,
    encoders: Vec<Box<dyn AudioEncoder>>,
    mixer: Option<Mixer>,
}

impl Take {
    pub fn new(encoders: Vec<Box<dyn AudioEncoder>>) -> Self {
        Self { encoders, ..Default::default() }
    }

    /// O primeiro quadro é o de `at`. O som de antes dele não interessa.
    pub fn begin(&mut self, at: Tick, config: &AudioConfig) {
        if self.start.is_none() {
            self.start = Some(at);
            self.mixer = (!self.encoders.is_empty()).then(|| Mixer::new(at, config.clone()));
        }
    }

    pub fn set_levels(&mut self, config: &AudioConfig) {
        if let Some(mixer) = &mut self.mixer {
            mixer.set_levels(config);
        }
    }

    /// Este pacote é daqui? O que o codificador ainda segurava de antes do começo não é.
    pub fn wants(&self, packet: &Packet) -> bool {
        self.start.is_some_and(|start| packet.pts >= start)
    }

    /// Junta o que os dispositivos entregaram e devolve o que já fecha um bloco. Até `until`, o que faltou é silêncio.
    pub fn hear<'a>(&mut self, blocks: impl Iterator<Item = &'a (Track, PcmBlock)>, until: Tick) -> Vec<Packet> {
        let Some(mixer) = &mut self.mixer else { return Vec::new() };
        blocks.for_each(|(track, block)| mixer.push(*track, block));
        mixer.fill(until);
        let ready: Vec<_> = std::iter::from_fn(|| mixer.take()).collect();
        ready.into_iter().flat_map(|tracks| self.encode(&tracks)).collect()
    }

    /// O resto do som até `end`, com o que estava nos codificadores.
    pub fn finish(&mut self, end: Tick) -> Vec<Packet> {
        let Some(rest) = self.mixer.as_mut().map(|mixer| mixer.rest(end)) else { return Vec::new() };
        let mut packets = self.encode(&rest);
        if self.mixer.take().is_some() {
            let rest = self.encoders.iter_mut().map(|encoder| encoder.flush()).collect();
            packets.extend(self.timed(rest));
        }
        packets
    }

    /// Vale depois do primeiro pacote de vídeo.
    pub fn tracks(&self, config: &AudioConfig) -> Vec<SoundTrack> {
        let sound = Mixer::tracks(config).iter().zip(&self.encoders);
        sound.map(|(&track, encoder)| SoundTrack { track, codec: encoder.codec(), delay: encoder.delay() }).collect()
    }

    fn encode(&mut self, tracks: &[Vec<f32>]) -> Vec<Packet> {
        let encoded = self.encoders.iter_mut().zip(tracks).map(|(encoder, pcm)| encoder.encode(pcm)).collect();
        self.timed(encoded)
    }

    /// Os pacotes no relógio da sessão. O vídeo vale mais que o som: se o codificador de som falha, o resto segue sem ele.
    fn timed(&mut self, encoded: Result<Vec<Vec<Packet>>, Error>) -> Vec<Packet> {
        let start = self.start.unwrap_or(0);
        match encoded {
            Ok(packets) => packets.into_iter().flatten().map(|packet| Packet { pts: packet.pts + start, ..packet }).collect(),
            Err(error) => {
                tracing::error!("o som acaba aqui: {error}");
                self.mixer = None;
                Vec::new()
            }
        }
    }
}
