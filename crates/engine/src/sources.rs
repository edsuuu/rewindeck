//! O que o motor pede ao mundo de fora. Cada trait tem a implementação do Windows e a simulada.

use std::{
    any::Any,
    borrow::Cow,
    fs::File,
    io::{self, Seek, Write},
    sync::Arc,
};

use rewindeck_core::{
    audio::{self, PcmBlock},
    contract::{CaptureStatus, Codec, Error, MethodChoice, Notice, Packet, Tick, Track},
};

pub trait Clock: Send + Sync {
    fn now(&self) -> Tick;
    fn sleep_until(&self, tick: Tick);
    /// O tempo só anda quando alguém dorme. O motor então espera o disco a cada passo, e o teste dá sempre o mesmo arquivo.
    fn simulated(&self) -> bool {
        false
    }
}

pub trait VideoSource: Send {
    /// Quadro mais novo com carimbo até `until`. `None` quando a tela não mudou desde a última chamada.
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error>;
    /// Quem pede esqueceu a última imagem: ela vale como nova na próxima chamada, mesmo que a tela não tenha mudado.
    fn resend(&mut self) {}
    fn size(&self) -> (u32, u32);
    fn select(&mut self, _choice: MethodChoice) {}
    fn take_notices(&mut self) -> Vec<Notice> {
        Vec::new()
    }
    fn status(&self) -> CaptureStatus {
        CaptureStatus::default()
    }
}

pub trait Encoder: Send {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error>;
    /// Entrega o que ainda está dentro do codificador. Depois disso ele continua aceitando quadros.
    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        Ok(Vec::new())
    }
    /// Vale depois do primeiro pacote: antes dele nem todo codificador sabe os parâmetros.
    fn codec(&self) -> CodecConfig;
}

pub trait AudioSource: Send {
    fn read(&mut self) -> Result<Option<PcmBlock>, Error>;
    /// Solta o dispositivo. A próxima leitura abre de novo.
    fn close(&mut self) {}
}

/// Um codificador por trilha e por gravação. O `pts` de cada pacote conta da primeira amostra que ele recebeu.
pub trait AudioEncoder: Send {
    /// Estéreo intercalado, em blocos de 1024 amostras por canal. Só o último bloco pode vir menor:
    /// quem precisa dele inteiro completa com silêncio e encurta a `duration` do pacote.
    fn encode(&mut self, pcm: &[f32]) -> Result<Vec<Packet>, Error>;
    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        Ok(Vec::new())
    }
    /// Amostras que o codificador põe antes da primeira de verdade.
    fn delay(&self) -> u32;
    fn codec(&self) -> AudioCodec;
}

/// Onde a gravação escreve. O de verdade é um arquivo; o dos testes atrasa ou falha.
pub trait Output: Write + Seek + Send {
    /// Volta quando os bytes já escritos sobrevivem a uma queda de energia.
    fn sync(&mut self) -> io::Result<()>;
    /// Solta a trava do arquivo, se havia uma.
    fn unlock(&mut self) {}
}

impl Output for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }

    fn unlock(&mut self) {
        if let Err(error) = File::unlock(self) {
            tracing::warn!("soltar a trava do arquivo: {error}");
        }
    }
}

/// Joga tudo fora, para quem só quer medir o que passa pelo motor.
impl Output for io::Empty {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCodec {
    /// 16 bits por amostra, começando pelo byte menos significativo.
    Pcm,
    /// Com o `AudioSpecificConfig` do fluxo.
    Aac(Vec<u8>),
}

/// Som sem compressão: nos testes e no Windows sem Media Foundation.
pub struct PcmEncoder {
    track: Track,
    position: u64,
}

impl PcmEncoder {
    pub fn new(track: Track) -> Self {
        Self { track, position: 0 }
    }
}

impl AudioEncoder for PcmEncoder {
    fn encode(&mut self, pcm: &[f32]) -> Result<Vec<Packet>, Error> {
        let pts = audio::tick_of(self.position);
        self.position += pcm.len() as u64 / 2;
        let duration = audio::tick_of(self.position) - pts;
        let data = pcm.iter().flat_map(|sample| ((sample * f32::from(i16::MAX)).round() as i16).to_le_bytes()).collect();
        Ok(vec![Packet { track: self.track, pts, duration, key: true, data }])
    }

    fn delay(&self) -> u32 {
        0
    }

    fn codec(&self) -> AudioCodec {
        AudioCodec::Pcm
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecConfig {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    /// SPS e PPS (no HEVC, também o VPS) com códigos de início. No AV1, o cabeçalho de sequência.
    pub parameter_sets: Vec<u8>,
}

/// Clonar é barato: a imagem é compartilhada.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub at: Tick,
    pub image: Image,
}

#[derive(Clone)]
pub enum Image {
    Nv12(Arc<[u8]>),
    Bgra(Arc<[u8]>),
    /// Textura da placa. Só quem criou sabe abrir; os outros pedem os bytes.
    Gpu(Arc<dyn GpuImage>),
}

pub trait GpuImage: Any + Send + Sync {
    /// Traz a imagem para a memória, em NV12.
    fn nv12(&self) -> Result<&[u8], Error>;
}

impl Frame {
    /// A imagem em NV12, convertida agora se veio em BGRA e lida agora se está na placa.
    pub fn nv12(&self) -> Result<Cow<'_, [u8]>, Error> {
        let (width, height) = (self.width as usize, self.height as usize);
        let (bytes, expected): (&[u8], usize) = match &self.image {
            Image::Nv12(bytes) => (bytes, width * height * 3 / 2),
            Image::Bgra(bytes) => (bytes, width * height * 4),
            Image::Gpu(image) => (image.nv12()?, width * height * 3 / 2),
        };
        if width % 2 != 0 || height % 2 != 0 || bytes.len() != expected {
            return Err(Error::Encoder(format!("quadro de {width} × {height} com {} bytes", bytes.len())));
        }
        Ok(match self.image {
            Image::Bgra(_) => Cow::Owned(bgra_to_nv12(width, bytes)),
            _ => Cow::Borrowed(bytes),
        })
    }
}

/// BT.709 em faixa limitada. A cor de cada bloco de 2 × 2 é a média dos quatro pixels.
fn bgra_to_nv12(width: usize, bgra: &[u8]) -> Vec<u8> {
    let luma = bgra.as_chunks::<4>().0.iter().map(|&[blue, green, red, _]| {
        let (red, green, blue) = (u32::from(red), u32::from(green), u32::from(blue));
        ((47 * red + 157 * green + 16 * blue + 128) / 256 + 16) as u8
    });
    let mut nv12: Vec<u8> = luma.collect();
    for rows in bgra.chunks_exact(width * 8) {
        let (top, bottom) = rows.split_at(width * 4);
        for (top, bottom) in top.chunks_exact(8).zip(bottom.chunks_exact(8)) {
            let mean = |channel: usize| {
                let sum: i32 = [top[channel], top[channel + 4], bottom[channel], bottom[channel + 4]].map(i32::from).iter().sum();
                (sum + 2) / 4
            };
            let (blue, green, red) = (mean(0), mean(1), mean(2));
            nv12.push(((112 * blue - 26 * red - 86 * green + 128 * 256 + 128) / 256) as u8);
            nv12.push(((112 * red - 102 * green - 10 * blue + 128 * 256 + 128) / 256) as u8);
        }
    }
    nv12
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(pixel: [u8; 4]) -> [u8; 3] {
        let image = Image::Bgra(pixel.repeat(16).into());
        let nv12 = Frame { width: 4, height: 4, at: 0, image }.nv12().unwrap().into_owned();
        assert_eq!(nv12.len(), 24);
        assert!(nv12[..16].iter().all(|&luma| luma == nv12[0]));
        [nv12[0], nv12[16], nv12[17]]
    }

    #[test]
    fn colors_follow_bt709_limited_range() {
        assert_eq!(converted([0, 0, 0, 255]), [16, 128, 128]);
        assert_eq!(converted([255, 255, 255, 255]), [235, 128, 128]);
        // Valores da norma, com um de folga pela conta inteira.
        for (pixel, expected) in [([0, 0, 255, 255], [63, 102, 240]), ([0, 255, 0, 255], [173, 42, 26]), ([255, 0, 0, 255], [32, 240, 118])]
        {
            for (got, wanted) in converted(pixel).into_iter().zip(expected) {
                assert!(got.abs_diff(wanted) <= 1, "{pixel:?}: {got} no lugar de {wanted}");
            }
        }
    }

    struct OnCard(Vec<u8>);

    impl GpuImage for OnCard {
        fn nv12(&self) -> Result<&[u8], Error> {
            Ok(&self.0)
        }
    }

    #[test]
    fn a_frame_with_the_wrong_size_is_refused() {
        for image in [Image::Nv12(vec![0; 23].into()), Image::Gpu(Arc::new(OnCard(vec![0; 23])))] {
            assert!(Frame { width: 4, height: 4, at: 0, image }.nv12().is_err());
        }
    }

    #[test]
    fn a_frame_on_the_card_can_be_read_by_anyone() {
        let image = Image::Gpu(Arc::new(OnCard((0..24).collect())));
        assert_eq!(*Frame { width: 4, height: 4, at: 0, image }.nv12().unwrap(), (0..24).collect::<Vec<_>>());
    }
}
