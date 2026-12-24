//! Codificadores de vídeo do Windows, pelo Media Foundation: o da placa, de qualquer fabricante, ou o do processador.

use std::collections::VecDeque;

use rewindeck_core::{
    contract::{Codec, Error, Packet, Track},
    pacing,
};
use rewindeck_engine::{
    mp4,
    sources::{CodecConfig, Encoder, Frame, Image},
};
use windows::{
    Win32::{
        Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D},
        Media::MediaFoundation::*,
        System::{
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Variant::VARIANT,
        },
    },
    core::{GUID, Interface, w},
};

use super::{
    Settings, codec_name,
    mft::{self, Mft},
};
use crate::{capture::Converted, encoder_error};

/// Confere a DLL antes de qualquer outra chamada: ela entra com carga adiada (`.cargo/config.toml`), e chamar uma
/// função dela sem o arquivo derruba o processo. Carregada daqui, da pasta do sistema, a carga adiada usa esta cópia.
pub fn available() -> Result<(), Error> {
    // SAFETY: nome fixo, procurado só na pasta do sistema. Fica carregada até o processo acabar.
    unsafe { LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map(|_| ())
        .map_err(|_| Error::MissingMediaFoundation("mfplat.dll"))
}

pub(crate) fn start() -> Result<(), Error> {
    available()?;
    // SAFETY: sem ponteiros. O Windows conta as chamadas, e o fim do processo desfaz.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.map_err(encoder_error("MFStartup"))
}

/// Nomes dos codificadores desta máquina para um codec, com os da placa primeiro.
pub fn encoders(codec: Codec) -> Result<Vec<String>, Error> {
    start()?;
    let found = [candidates(codec, true)?, candidates(codec, false)?].concat();
    Ok(found.iter().map(mft::friendly_name).collect())
}

fn candidates(codec: Codec, hardware: bool) -> Result<Vec<IMFActivate>, Error> {
    let kinds = if hardware { MFT_ENUM_FLAG_HARDWARE } else { MFT_ENUM_FLAG_SYNCMFT } | MFT_ENUM_FLAG_SORTANDFILTER;
    mft::list(MFT_CATEGORY_VIDEO_ENCODER, kinds, MFMediaType_Video, None, Some(format(codec)))
}

fn format(codec: Codec) -> GUID {
    match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Av1 => MFVideoFormat_AV1,
    }
}

pub struct MfEncoder {
    /// Nome que o Windows dá.
    pub name: String,
    /// Codifica na placa de vídeo.
    pub hardware: bool,
    /// Lugar dele em `candidates`. Cada abertura lista de novo, porque um `IMFActivate` devolve sempre o mesmo objeto.
    position: usize,
    mft: Mft,
    settings: Settings,
    config: CodecConfig,
    /// Device das texturas que ele recebe, ou que já se recusou a receber.
    card: Option<ID3D11Device>,
    takes_textures: bool,
    /// Texturas que a placa ainda pode estar lendo.
    held: VecDeque<Frame>,
}

impl MfEncoder {
    /// O da placa, se houver um que funcione. Senão, o do processador.
    pub fn new(settings: Settings) -> Result<Self, Error> {
        start()?;
        let mut last = Error::Encoder(format!("este Windows não tem codificador {}", codec_name(settings.codec)));
        for hardware in [true, false] {
            for position in 0..candidates(settings.codec, hardware)?.len() {
                let open = || Self::open(settings, hardware, position, None);
                // Driver ruim aceita tudo e só falha no primeiro quadro, quando a gravação já começou.
                let proven = if hardware { open().and_then(Self::prove) } else { Ok(()) };
                match proven.and_then(|()| open()) {
                    Ok(encoder) => return Ok(encoder),
                    Err(error) => {
                        tracing::warn!("codificador {} do Media Foundation: {error}", position + 1);
                        last = error;
                    }
                }
            }
        }
        Err(last)
    }

    /// Codifica um quadro preto e joga fora.
    fn prove(mut self) -> Result<(), Error> {
        let (width, height) = self.settings.size;
        let luma = (width * height) as usize;
        let mut image = vec![16; luma];
        image.resize(luma * 3 / 2, 128);
        let mut packets = self.encode(&Frame { width, height, at: 0, image: Image::Nv12(image.into()) }, 0, true)?;
        packets.extend(self.flush()?);
        if packets.is_empty() { Err(Error::Encoder(format!("{} não devolveu nada", self.name))) } else { Ok(()) }
    }

    fn open(settings: Settings, hardware: bool, position: usize, card: Option<ID3D11Device>) -> Result<Self, Error> {
        let found = candidates(settings.codec, hardware)?;
        let activate = found.get(position).ok_or_else(|| Error::Encoder("o codificador sumiu da lista do Windows".into()))?;
        let mft = Mft::open(activate)?;
        if let Some(card) = &card {
            use_card(&mft, card)?;
        }
        let (width, height) = settings.size;
        let config = CodecConfig { codec: settings.codec, width, height, parameter_sets: Vec::new() };
        let (name, takes_textures) = (mft::friendly_name(activate), card.is_some());
        let encoder = Self { name, hardware, position, mft, settings, config, card, takes_textures, held: VecDeque::new() };
        encoder.configure()?;
        encoder.mft.start()?;
        Ok(encoder)
    }

    /// A saída vem antes da entrada porque os codificadores exigem.
    fn configure(&self) -> Result<(), Error> {
        self.prefer(&CODECAPI_AVEncCommonRateControlMode, (eAVEncCommonRateControlMode_CBR.0 as u32).into(), "taxa constante");
        self.prefer(&CODECAPI_AVLowLatencyMode, true.into(), "baixa latência");
        self.prefer(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into(), "sem quadros B");
        // Quem pede cada quadro-chave é o motor. O intervalo próprio fica longe o bastante para não atrapalhar.
        self.prefer(&CODECAPI_AVEncMPVGOPSize, (self.settings.fps * 3_600).into(), "intervalo de quadro-chave");

        let output = self.media_type(&format(self.settings.codec))?;
        let profile = match self.settings.codec {
            Codec::H264 => eAVEncH264VProfile_High.0,
            Codec::Hevc => eAVEncH265VProfile_Main_420_8.0,
            Codec::Av1 => eAVEncAV1VProfile_Main_420_8.0,
        };
        let input = self.media_type(&MFVideoFormat_NV12)?;
        // SAFETY: chamadas COM sobre objetos vivos.
        unsafe {
            output.SetUINT32(&MF_MT_AVG_BITRATE, self.settings.bitrate()).map_err(encoder_error("MF_MT_AVG_BITRATE"))?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, profile as u32).map_err(encoder_error("MF_MT_MPEG2_PROFILE"))?;
            self.mft.transform.SetOutputType(0, &output, 0).map_err(encoder_error("SetOutputType"))?;
            self.mft.transform.SetInputType(0, &input, 0).map_err(encoder_error("SetInputType"))
        }
    }

    /// Tamanho, ritmo e cor, iguais na entrada e na saída. BT.709 em faixa limitada, como `Frame::nv12` converte.
    fn media_type(&self, format: &GUID) -> Result<IMFMediaType, Error> {
        let pair = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
        // SAFETY: grava valores num objeto recém-criado.
        unsafe {
            let media_type = MFCreateMediaType().map_err(encoder_error("MFCreateMediaType"))?;
            let fill = || {
                media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                media_type.SetGUID(&MF_MT_SUBTYPE, format)?;
                media_type.SetUINT64(&MF_MT_FRAME_SIZE, pair(self.config.width, self.config.height))?;
                media_type.SetUINT64(&MF_MT_FRAME_RATE, pair(self.settings.fps, 1))?;
                media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                media_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                media_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                media_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                media_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
            };
            fill().map_err(encoder_error("IMFMediaType"))?;
            Ok(media_type)
        }
    }

    fn set(&self, setting: &GUID, value: VARIANT, name: &str) -> Result<(), Error> {
        // SAFETY: os dois ponteiros valem durante a chamada.
        unsafe { self.mft.transform.cast::<ICodecAPI>().and_then(|settings| settings.SetValue(setting, &value)) }
            .map_err(encoder_error(name))
    }

    /// Cada fabricante aceita uma parte dos ajustes. Sem um destes o vídeo ainda sai.
    fn prefer(&self, setting: &GUID, value: VARIANT, name: &str) {
        if let Err(error) = self.set(setting, value, name) {
            tracing::warn!("{}: {error}", self.name);
        }
    }

    /// No primeiro quadro de cada device, tenta reabrir recebendo a textura dele. Se o codificador não aceita, a imagem passa pela memória.
    fn follow(&mut self, frame: &Frame) -> Result<Vec<Packet>, Error> {
        let device = Converted::of(frame).map(Converted::device).filter(|&device| self.hardware && self.card.as_ref() != Some(device));
        let Some(device) = device.cloned() else { return Ok(Vec::new()) };
        let packets = self.flush()?;
        match Self::open(self.settings, true, self.position, Some(device.clone())) {
            Ok(encoder) => *self = encoder,
            Err(error) => {
                tracing::info!("{} recebe a imagem pela memória: {error}", self.name);
                self.card = Some(device);
                self.refuse_textures()?;
            }
        }
        Ok(packets)
    }

    /// Reabre sem placa, e não tenta de novo enquanto o device for o mesmo.
    fn refuse_textures(&mut self) -> Result<(), Error> {
        let card = self.card.take();
        *self = Self::open(self.settings, self.hardware, self.position, None)?;
        self.card = card;
        Ok(())
    }

    fn send(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        if force_key {
            self.set(&CODECAPI_AVEncVideoForceKeyFrame, 1u32.into(), "pedido de quadro-chave")?;
        }
        let start = pacing::tick_of(index, self.settings.fps);
        let duration = pacing::tick_of(index + 1, self.settings.fps) - start;
        let texture = Converted::of(frame).filter(|_| self.takes_textures);
        let sample = match texture {
            Some(converted) => {
                let sample = surface(converted.texture()).and_then(|buffer| mft::wrap(&buffer, start, duration));
                self.held.push_back(frame.clone());
                sample.map_err(encoder_error("MFCreateDXGISurfaceBuffer"))?
            }
            None => mft::sample(&frame.nv12()?, start, duration)?,
        };
        let outputs = self.mft.send(&sample)?;
        outputs.iter().map(|sample| self.packet(sample)).collect()
    }

    fn packet(&mut self, sample: &IMFSample) -> Result<Packet, Error> {
        self.held.pop_front();
        let data = mft::bytes(sample)?;
        // SAFETY: leitura de atributos. Sem o de quadro-chave, não é um.
        let (pts, duration, key) =
            unsafe { (sample.GetSampleTime(), sample.GetSampleDuration(), sample.GetUINT32(&MFSampleExtension_CleanPoint)) };
        let key = key.unwrap_or(0) == 1;
        if key && self.config.parameter_sets.is_empty() {
            self.config.parameter_sets = match mp4::parameter_sets(self.config.codec, &data) {
                sets if sets.is_empty() => self.sequence_header()?,
                sets => sets,
            };
        }
        let time = encoder_error("IMFSample");
        let (pts, duration) = pts.and_then(|pts| Ok((pts, duration?))).map_err(time)?;
        Ok(Packet { track: Track::Video, pts, duration, key, data })
    }

    /// Parâmetros que o codificador guarda no tipo de saída, para quando não vêm dentro do quadro-chave.
    fn sequence_header(&self) -> Result<Vec<u8>, Error> {
        let read = || {
            // SAFETY: o vetor tem o tamanho que o próprio atributo informou.
            unsafe {
                let output = self.mft.transform.GetOutputCurrentType(0)?;
                let mut header = vec![0; output.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
                output.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
                Ok(header)
            }
        };
        read().map_err(encoder_error("MF_MT_MPEG_SEQUENCE_HEADER"))
    }
}

/// Precisa vir antes dos formatos.
fn use_card(mft: &Mft, card: &ID3D11Device) -> Result<(), Error> {
    let (mut token, mut manager) = (0, None);
    let share = || {
        // SAFETY: chamadas COM sobre objetos vivos. O codificador guarda a própria referência ao gerente.
        unsafe {
            if mft.transform.GetAttributes()?.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                return Err(MF_E_UNSUPPORTED_D3D_TYPE.into());
            }
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or(MF_E_UNSUPPORTED_D3D_TYPE)?;
            manager.ResetDevice(card, token)?;
            mft.transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
        }
    };
    share().map_err(encoder_error("IMFDXGIDeviceManager"))
}

fn surface(texture: &ID3D11Texture2D) -> windows::core::Result<IMFMediaBuffer> {
    // SAFETY: chamadas COM sobre objetos vivos.
    unsafe {
        let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
        buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
        Ok(buffer)
    }
}

impl Encoder for MfEncoder {
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        self.settings.check_size(frame)?;
        let mut packets = self.follow(frame)?;
        let sent = match self.send(frame, index, force_key) {
            // Há codificador que aceita a placa e só depois recusa a textura. Pela memória, a gravação segue.
            Err(error) if self.takes_textures => {
                tracing::warn!("{} recusou a textura, e a imagem passa pela memória: {error}", self.name);
                self.refuse_textures()?;
                self.send(frame, index, true)
            }
            sent => sent,
        };
        packets.extend(sent?);
        Ok(packets)
    }

    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        let outputs = self.mft.drain()?;
        let packets = outputs.iter().map(|sample| self.packet(sample)).collect();
        self.held.clear();
        packets
    }

    fn codec(&self) -> CodecConfig {
        self.config.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{SETTINGS, check_frames_and_keys},
        *,
    };

    /// Só roda onde o Media Foundation existe. O CI grava com ele num passo à parte, depois de instalar.
    #[test]
    fn every_frame_comes_out_once_and_keys_come_when_asked() {
        if available().is_err() {
            eprintln!("pulado: sem Media Foundation");
            return;
        }
        crate::start().unwrap();
        check_frames_and_keys(&mut MfEncoder::new(SETTINGS).unwrap(), SETTINGS);
    }
}
