//! Fontes de mentira para o Mac, o CI e os testes: relógio, quadros numerados, som e dois codificadores.

use std::{
    f64::consts::TAU,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    thread,
    time::{Duration, Instant},
    vec,
};

use rewindeck_core::{
    audio::{self, PcmBlock},
    contract::{Codec, Error, Packet, SECOND, Tick, Track},
    pacing,
};

use crate::{
    mp4,
    sources::{AudioSource, Clock, CodecConfig, Encoder, Frame, Image, VideoSource},
};

/// Relógio que só anda quando alguém dorme: 30 minutos passam em segundos.
#[derive(Default)]
pub struct SimClock(AtomicI64);

impl Clock for SimClock {
    fn now(&self) -> Tick {
        self.0.load(Ordering::SeqCst)
    }

    fn sleep_until(&self, tick: Tick) {
        self.0.fetch_max(tick, Ordering::SeqCst);
    }

    fn simulated(&self) -> bool {
        true
    }
}

/// O relógio da máquina, para as fontes de mentira andarem em tempo real.
pub struct WallClock(Instant);

impl WallClock {
    pub fn start() -> Self {
        Self(Instant::now())
    }
}

impl Clock for WallClock {
    fn now(&self) -> Tick {
        (self.0.elapsed().as_nanos() / 100) as Tick
    }

    fn sleep_until(&self, tick: Tick) {
        let missing = tick - self.now();
        if missing > 0 {
            thread::sleep(Duration::from_nanos(missing as u64 * 100));
        }
    }
}

/// Um quadro por período, com o próprio número desenhado nos dois primeiros macroblocos.
pub struct NumberedSource {
    size: (u32, u32),
    fps: u32,
    last: Option<u64>,
}

impl NumberedSource {
    pub fn new(size: (u32, u32), fps: u32) -> Self {
        Self { size, fps, last: None }
    }
}

impl VideoSource for NumberedSource {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        let index = pacing::index_at(until, self.fps);
        if self.last.replace(index) == Some(index) {
            return Ok(None);
        }
        Ok(Some(numbered_frame(self.size, index as u32, pacing::tick_of(index, self.fps))))
    }

    fn resend(&mut self) {
        self.last = None;
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// Quadros em instantes escolhidos. O de posição `n` traz o número `n`.
pub struct ScriptedSource {
    pub size: (u32, u32),
    /// Instante de cada captura, em ordem.
    pub stamps: Vec<Tick>,
    /// Trecho em que a tela muda de tamanho.
    pub resized: Option<(Range<Tick>, (u32, u32))>,
    last: Option<usize>,
}

impl ScriptedSource {
    pub fn new(size: (u32, u32), stamps: Vec<Tick>) -> Self {
        Self { size, stamps, resized: None, last: None }
    }
}

impl VideoSource for ScriptedSource {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        let newest = pacing::newest(&self.stamps, until);
        if newest.is_none() || std::mem::replace(&mut self.last, newest) == newest {
            return Ok(None);
        }
        let resized = self.resized.as_ref().filter(|(when, _)| when.contains(&until)).map(|(_, size)| *size);
        Ok(newest.map(|number| numbered_frame(resized.unwrap_or(self.size), number as u32, self.stamps[number])))
    }

    fn resend(&mut self) {
        self.last = None;
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }
}

fn numbered_frame((width, height): (u32, u32), number: u32, at: Tick) -> Frame {
    let image = Image::Nv12(numbered_image(width as usize, height as usize, number).into());
    Frame { width, height, at, image }
}

/// NV12 com um tom por macrobloco no fundo e o número em 32 células de 4 × 4, claras ou escuras.
fn numbered_image(width: usize, height: usize, number: u32) -> Vec<u8> {
    let mut image = vec![128; width * height * 3 / 2];
    for (position, luma) in image[..width * height].iter_mut().enumerate() {
        let (x, y) = (position % width, position / width);
        let bit = y / 4 * 4 + x % 16 / 4 + x / 16 * 16;
        *luma = match (x < 32 && y < 16, number << bit.min(31) >> 31) {
            (true, 1) => 235,
            (true, _) => 16,
            _ => (40 + (x / 16 + y / 16) % 12 * 12) as u8,
        };
    }
    image
}

/// H.264 com dois tipos de macrobloco: `I_PCM` (pixels crus) e `P_Skip` (copia o quadro anterior).
///
/// O quadro-chave leva a imagem toda. Os outros levam só os dois primeiros macroblocos, onde está o número,
/// e dependem do quadro anterior de verdade.
pub struct TestEncoder {
    config: CodecConfig,
    fps: u32,
    /// Quadros desde o último quadro-chave.
    since_key: Option<u32>,
    key_count: u32,
}

impl TestEncoder {
    pub fn new((width, height): (u32, u32), fps: u32) -> Self {
        let parameter_sets = [sequence_parameters(width, height), picture_parameters()].concat();
        let config = CodecConfig { codec: Codec::H264, width, height, parameter_sets };
        Self { config, fps, since_key: None, key_count: 0 }
    }
}

impl Encoder for TestEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        let (width, height) = (self.config.width, self.config.height);
        if (frame.width, frame.height) != (width, height) {
            return Err(Error::Encoder(format!("quadro de {} × {} num vídeo de {width} × {height}", frame.width, frame.height)));
        }
        let image = frame.nv12()?;
        let macroblocks = Macroblocks { image: &image, width: width as usize, height: height as usize };
        let mut data = Vec::new();
        self.since_key = match self.since_key {
            Some(count) if !force_key => {
                data.extend(dependent_slice(&macroblocks, count + 1));
                Some(count + 1)
            }
            _ => {
                data.extend_from_slice(&self.config.parameter_sets);
                data.extend(key_slice(&macroblocks, self.key_count));
                self.key_count += 1;
                Some(0)
            }
        };
        let pts = pacing::tick_of(index, self.fps);
        let duration = pacing::tick_of(index + 1, self.fps) - pts;
        Ok(vec![Packet { track: Track::Video, pts, duration, key: self.since_key == Some(0), data }])
    }

    fn codec(&self) -> CodecConfig {
        self.config.clone()
    }
}

/// Repete um fluxo já codificado, um quadro por chamada, sem olhar a imagem.
///
/// É o teste que o `TestEncoder` não faz: num fluxo de verdade, perder um pacote estraga todos os quadros até a chave seguinte.
pub struct StreamEncoder {
    config: CodecConfig,
    fps: u32,
    pictures: vec::IntoIter<Vec<u8>>,
}

impl StreamEncoder {
    /// `stream` precisa ter um delimitador no começo de cada quadro.
    pub fn new(codec: Codec, (width, height): (u32, u32), fps: u32, stream: &[u8]) -> Result<Self, Error> {
        let config = CodecConfig { codec, width, height, parameter_sets: mp4::parameter_sets(codec, stream) };
        Ok(Self { config, fps, pictures: mp4::pictures(codec, stream)?.into_iter() })
    }
}

impl Encoder for StreamEncoder {
    fn encode(&mut self, _frame: &Frame, index: u64, _force_key: bool) -> Result<Vec<Packet>, Error> {
        let data = self.pictures.next().ok_or_else(|| Error::Encoder("o fluxo gravado acabou".into()))?;
        let key = mp4::is_key(self.config.codec, &data);
        let pts = pacing::tick_of(index, self.fps);
        Ok(vec![Packet { track: Track::Video, pts, duration: pacing::tick_of(index + 1, self.fps) - pts, key, data }])
    }

    fn codec(&self) -> CodecConfig {
        self.config.clone()
    }
}

/// O que o dispositivo de mentira toca.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// Um estalo de 1 ms a cada tanto, no relógio da sessão, começando em zero.
    Clicks { every: Tick },
    /// Contínua no relógio do próprio dispositivo.
    Sine { hertz: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioScript {
    pub signal: Signal,
    /// 0,001 é um dispositivo que anda 0,1% mais rápido que o relógio da sessão.
    pub drift: f64,
    /// Trechos em que nada é entregue, como o som do sistema em silêncio.
    pub silences: Vec<Range<Tick>>,
    /// Troca de dispositivo: 40 ms sem som e um dispositivo novo com outro desvio.
    pub swap: Option<(Tick, f64)>,
}

impl AudioScript {
    pub fn new(signal: Signal) -> Self {
        Self { signal, drift: 0.0, silences: Vec::new(), swap: None }
    }
}

/// Dispositivo de som que entrega blocos de 10 ms com a hora da primeira amostra.
pub struct SimAudio {
    clock: Arc<dyn Clock>,
    script: AudioScript,
    start: Tick,
    position: u64,
    swapped: bool,
    /// O próximo bloco é o primeiro do dispositivo novo.
    fresh: bool,
}

const DEVICE_BLOCK: u64 = 480;
const SWAP_GAP: Tick = SECOND / 25;

impl SimAudio {
    pub fn new(clock: Arc<dyn Clock>, script: AudioScript) -> Self {
        let start = clock.now();
        Self { clock, script, start, position: 0, swapped: false, fresh: false }
    }

    fn time_of(&self, position: u64) -> Tick {
        let rate = f64::from(audio::RATE) * (1.0 + self.script.drift);
        self.start + (position as f64 * SECOND as f64 / rate).round() as Tick
    }

    fn sample(&self, position: u64) -> f32 {
        match self.script.signal {
            Signal::Clicks { every } => {
                if self.time_of(position) % every < SECOND / 1_000 {
                    0.9
                } else {
                    0.0
                }
            }
            Signal::Sine { hertz } => (0.5 * (TAU * hertz * position as f64 / f64::from(audio::RATE)).sin()) as f32,
        }
    }
}

impl AudioSource for SimAudio {
    fn read(&mut self) -> Result<Option<PcmBlock>, Error> {
        loop {
            if let Some((at, drift)) = self.script.swap
                && !self.swapped
                && self.time_of(self.position + DEVICE_BLOCK) > at
            {
                (self.start, self.position, self.script.drift) = (at + SWAP_GAP, 0, drift);
                (self.swapped, self.fresh) = (true, true);
            }
            let at = self.time_of(self.position);
            if self.time_of(self.position + DEVICE_BLOCK) > self.clock.now() {
                return Ok(None);
            }
            let samples = (self.position..self.position + DEVICE_BLOCK).flat_map(|position| [self.sample(position); 2]).collect();
            self.position += DEVICE_BLOCK;
            if !self.script.silences.iter().any(|silence| silence.contains(&at)) {
                return Ok(Some(PcmBlock { at, samples, discontinuity: std::mem::take(&mut self.fresh) }));
            }
        }
    }
}

struct Macroblocks<'a> {
    image: &'a [u8],
    width: usize,
    height: usize,
}

impl Macroblocks<'_> {
    fn count(&self) -> usize {
        self.width.div_ceil(16) * self.height.div_ceil(16)
    }

    /// Os 384 bytes de um macrobloco: luma e os dois planos de cor. Fora da imagem, repete a borda.
    fn write(&self, index: usize, bits: &mut Bits) {
        let (left, top) = (index % self.width.div_ceil(16) * 16, index / self.width.div_ceil(16) * 16);
        for y in top..top + 16 {
            for x in left..left + 16 {
                bits.sample(self.image[y.min(self.height - 1) * self.width + x.min(self.width - 1)]);
            }
        }
        let chroma = &self.image[self.width * self.height..];
        for plane in 0..2 {
            for y in top / 2..top / 2 + 8 {
                for x in left / 2..left / 2 + 8 {
                    bits.sample(chroma[y.min(self.height / 2 - 1) * self.width + x.min(self.width / 2 - 1) * 2 + plane]);
                }
            }
        }
    }
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: u32,
}

impl Bits {
    fn put(&mut self, count: u32, value: u32) {
        for shift in (0..count).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = (value >> shift & 1) as u8;
            if let Some(last) = self.bytes.last_mut() {
                *last |= bit << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }

    /// Exp-Golomb sem sinal, `ue(v)` na norma.
    fn golomb(&mut self, value: u32) {
        let length = 32 - (value + 1).leading_zeros();
        self.put(length - 1, 0);
        self.put(length, value + 1);
    }

    fn align(&mut self) {
        self.used = 0;
    }

    /// Só depois de `align`. A norma proíbe amostra PCM zero.
    fn sample(&mut self, value: u8) {
        self.bytes.push(value.max(1));
    }

    /// Fecha com o bit de parada e escapa as sequências que parecem código de início.
    fn finish(mut self, header: u8) -> Vec<u8> {
        self.put(1, 1);
        let mut unit = vec![0, 0, 0, 1, header];
        let mut zeros = 0;
        for byte in self.bytes {
            if zeros >= 2 && byte <= 3 {
                unit.push(3);
                zeros = 0;
            }
            unit.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        unit
    }
}

fn sequence_parameters(width: u32, height: u32) -> Vec<u8> {
    let (columns, rows) = (width.div_ceil(16), height.div_ceil(16));
    let level = if columns * rows <= 1_620 { 30 } else { 51 };
    let mut bits = Bits::default();
    bits.put(8, 66); // perfil Baseline
    bits.put(8, 0xC0);
    bits.put(8, level);
    bits.golomb(0); // número do conjunto
    bits.golomb(0); // frame_num com 4 bits
    bits.golomb(2); // ordem de exibição igual à de decodificação
    bits.golomb(1); // um quadro de referência
    bits.put(1, 0);
    bits.golomb(columns - 1);
    bits.golomb(rows - 1);
    bits.put(2, 0b11); // só quadros inteiros
    let (right, bottom) = ((columns * 16 - width) / 2, (rows * 16 - height) / 2);
    let cropped = right + bottom > 0;
    bits.put(1, u32::from(cropped));
    if cropped {
        [0, right, 0, bottom].into_iter().for_each(|side| bits.golomb(side));
    }
    bits.put(1, 0); // sem VUI
    bits.finish(0x67)
}

fn picture_parameters() -> Vec<u8> {
    let mut bits = Bits::default();
    bits.golomb(0);
    bits.golomb(0);
    bits.put(2, 0); // CAVLC
    [0, 0, 0].into_iter().for_each(|value| bits.golomb(value));
    bits.put(3, 0); // sem predição ponderada
    [0, 0, 0].into_iter().for_each(|value| bits.golomb(value));
    bits.put(3, 0b100); // filtro de blocos controlado por fatia
    bits.finish(0x68)
}

fn key_slice(macroblocks: &Macroblocks, key_count: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    [0, 7, 0].into_iter().for_each(|value| bits.golomb(value));
    bits.put(4, 0);
    bits.golomb(key_count % 65_536);
    bits.put(2, 0);
    bits.golomb(0);
    bits.golomb(1); // filtro de blocos desligado
    for index in 0..macroblocks.count() {
        bits.golomb(25); // I_PCM em fatia I
        bits.align();
        macroblocks.write(index, &mut bits);
    }
    bits.finish(0x65)
}

fn dependent_slice(macroblocks: &Macroblocks, since_key: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    [0, 5, 0].into_iter().for_each(|value| bits.golomb(value));
    bits.put(4, since_key % 16);
    bits.put(3, 0);
    bits.golomb(0);
    bits.golomb(1);
    for index in 0..2 {
        bits.golomb(0); // nenhum macrobloco pulado antes deste
        bits.golomb(30); // I_PCM em fatia P
        bits.align();
        macroblocks.write(index, &mut bits);
    }
    if macroblocks.count() > 2 {
        bits.golomb(macroblocks.count() as u32 - 2);
    }
    bits.finish(0x41)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_screen_delivers_nothing_new() {
        let mut source = NumberedSource::new((64, 48), 60);
        assert_eq!(source.latest(0).unwrap().map(|frame| frame.at), Some(0));
        assert!(source.latest(1).unwrap().is_none());
        assert_eq!(source.latest(pacing::tick_of(3, 60)).unwrap().map(|frame| frame.at), Some(pacing::tick_of(3, 60)));
    }

    #[test]
    fn start_codes_never_appear_inside_a_unit() {
        let bits = Bits { bytes: vec![0, 0, 1, 0, 0, 0, 0, 0, 3], used: 0 };
        assert_eq!(bits.finish(0x65)[5..], [0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 0, 3, 0x80]);
    }

    #[test]
    fn a_frame_of_another_size_is_refused() {
        let frame = NumberedSource::new((64, 48), 60).latest(0).unwrap().unwrap();
        assert!(TestEncoder::new((128, 48), 60).encode(&frame, 0, true).is_err());
    }
}
