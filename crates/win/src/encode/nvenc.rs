//! Codificador da placa NVIDIA, direto no driver.
//!
//! As estruturas saem do cabeçalho público do NVENC 12.1 (`tools/nvenc-bindgen`). A DLL vem com o driver, e só a da
//! pasta do sistema é aceita.

use std::{
    collections::VecDeque,
    ffi::{CStr, c_void},
    mem, ptr, slice,
};

use rewindeck_core::{
    contract::{Codec, Error, Packet, Track},
    pacing,
};
use rewindeck_engine::{
    mp4,
    sources::{CodecConfig, Encoder, Frame},
};
use windows::{
    Win32::{
        Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D},
        System::LibraryLoader::GetProcAddress,
    },
    core::{GUID, Interface, s},
};

use super::{Settings, codec_name, nvenc_sys::*};
use crate::{
    capture::{Converted, create_texture, nv12_texture},
    device::{self, Adapter},
    encoder_error,
};

/// 12.1, do jeito que o driver conta.
const NEEDED_VERSION: u32 = 12 << 4 | 1;
/// Quadros dentro da placa ao mesmo tempo: ela codifica um enquanto o motor prepara o seguinte.
const SLOTS: usize = 2;
const CODECS: [(Codec, GUID); 3] =
    [(Codec::H264, NV_ENC_CODEC_H264_GUID), (Codec::Hevc, NV_ENC_CODEC_HEVC_GUID), (Codec::Av1, NV_ENC_CODEC_AV1_GUID)];

/// Na ordem do cabeçalho, para o erro dizer o nome além do número.
const STATUS_NAMES: [&str; NV_ENC_ERR_NEED_MORE_OUTPUT as usize + 1] = [
    "NV_ENC_SUCCESS",
    "NV_ENC_ERR_NO_ENCODE_DEVICE",
    "NV_ENC_ERR_UNSUPPORTED_DEVICE",
    "NV_ENC_ERR_INVALID_ENCODERDEVICE",
    "NV_ENC_ERR_INVALID_DEVICE",
    "NV_ENC_ERR_DEVICE_NOT_EXIST",
    "NV_ENC_ERR_INVALID_PTR",
    "NV_ENC_ERR_INVALID_EVENT",
    "NV_ENC_ERR_INVALID_PARAM",
    "NV_ENC_ERR_INVALID_CALL",
    "NV_ENC_ERR_OUT_OF_MEMORY",
    "NV_ENC_ERR_ENCODER_NOT_INITIALIZED",
    "NV_ENC_ERR_UNSUPPORTED_PARAM",
    "NV_ENC_ERR_LOCK_BUSY",
    "NV_ENC_ERR_NOT_ENOUGH_BUFFER",
    "NV_ENC_ERR_INVALID_VERSION",
    "NV_ENC_ERR_MAP_FAILED",
    "NV_ENC_ERR_NEED_MORE_INPUT",
    "NV_ENC_ERR_ENCODER_BUSY",
    "NV_ENC_ERR_EVENT_NOT_REGISTERD",
    "NV_ENC_ERR_GENERIC",
    "NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY",
    "NV_ENC_ERR_UNIMPLEMENTED",
    "NV_ENC_ERR_RESOURCE_REGISTER_FAILED",
    "NV_ENC_ERR_RESOURCE_NOT_REGISTERED",
    "NV_ENC_ERR_RESOURCE_NOT_MAPPED",
    "NV_ENC_ERR_NEED_MORE_OUTPUT",
];

fn check(call: &str, status: NVENCSTATUS) -> Result<(), Error> {
    if status == NV_ENC_SUCCESS {
        return Ok(());
    }
    let name = usize::try_from(status).ok().and_then(|status| STATUS_NAMES.get(status)).unwrap_or(&"código desconhecido");
    Err(Error::Encoder(format!("{call}: {name} ({status})")))
}

/// Chama uma função da lista do driver. O que não for sucesso vira erro com o nome dela.
macro_rules! nvenc {
    ($functions:expr, $name:ident($($argument:expr),* $(,)?)) => {
        match $functions.$name {
            Some(function) => check(stringify!($name), function($($argument),*)),
            None => Err(Error::Encoder(concat!("o driver da NVIDIA não tem ", stringify!($name)).into())),
        }
    };
}

fn functions() -> Result<NV_ENCODE_API_FUNCTION_LIST, Error> {
    type MaxVersion = unsafe extern "system" fn(*mut u32) -> NVENCSTATUS;
    type Create = unsafe extern "system" fn(*mut NV_ENCODE_API_FUNCTION_LIST) -> NVENCSTATUS;
    let library = device::nvenc_library().map_err(encoder_error("nvEncodeAPI64.dll"))?;
    let missing = || Error::Encoder("o nvEncodeAPI64.dll deste driver está incompleto".into());
    // SAFETY: as duas assinaturas são as do cabeçalho. Os ponteiros são de variáveis nossas, e a lista diz a própria versão.
    unsafe {
        let max_version = GetProcAddress(library, s!("NvEncodeAPIGetMaxSupportedVersion")).ok_or_else(missing)?;
        let create = GetProcAddress(library, s!("NvEncodeAPICreateInstance")).ok_or_else(missing)?;
        let mut newest = 0;
        let status = mem::transmute::<unsafe extern "system" fn() -> isize, MaxVersion>(max_version)(&mut newest);
        check("NvEncodeAPIGetMaxSupportedVersion", status)?;
        if newest < NEEDED_VERSION {
            let (major, minor) = (newest >> 4, newest & 0xF);
            return Err(Error::Encoder(format!("o driver da NVIDIA vai até o NVENC {major}.{minor}, e é preciso o 12.1")));
        }
        let mut functions = NV_ENCODE_API_FUNCTION_LIST { version: NV_ENCODE_API_FUNCTION_LIST_VERSION, ..Default::default() };
        check("NvEncodeAPICreateInstance", mem::transmute::<unsafe extern "system" fn() -> isize, Create>(create)(&mut functions))?;
        Ok(functions)
    }
}

/// O que esta placa codifica.
pub fn codecs(adapter: &Adapter) -> Result<Vec<Codec>, Error> {
    Session::open(adapter.create_device()?.0)?.codecs()
}

/// Uma sessão aberta num device. Tudo que ela criou é devolvido ao driver no `Drop`, na ordem que ele pede.
struct Session {
    functions: NV_ENCODE_API_FUNCTION_LIST,
    encoder: *mut c_void,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    slots: Vec<Slot>,
    pending: VecDeque<Pending>,
    submitted: usize,
}

/// Uma textura de entrada e o lugar onde a placa escreve o resultado dela.
struct Slot {
    texture: ID3D11Texture2D,
    registered: NV_ENC_REGISTERED_PTR,
    bitstream: NV_ENC_OUTPUT_PTR,
}

struct Pending {
    slot: usize,
    mapped: NV_ENC_INPUT_PTR,
    index: u64,
}

// SAFETY: os ponteiros são do driver, que aceita chamadas de qualquer thread, e só uma usa a sessão por vez.
unsafe impl Send for Session {}

impl Session {
    fn open(device: ID3D11Device) -> Result<Self, Error> {
        let functions = functions()?;
        // SAFETY: device vivo.
        let context = unsafe { device.GetImmediateContext() }.map_err(encoder_error("GetImmediateContext"))?;
        let mut session =
            Self { functions, encoder: ptr::null_mut(), device, context, slots: Vec::new(), pending: VecDeque::new(), submitted: 0 };
        let mut parameters = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS {
            version: NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VERSION,
            deviceType: NV_ENC_DEVICE_TYPE_DIRECTX,
            device: session.device.as_raw(),
            apiVersion: API_VERSION,
            ..Default::default()
        };
        // SAFETY: o device vive tanto quanto a sessão. Se a chamada falha e mesmo assim devolve um codificador, o `Drop` o solta.
        unsafe { nvenc!(session.functions, nvEncOpenEncodeSessionEx(&mut parameters, &mut session.encoder)) }?;
        Ok(session)
    }

    fn codecs(&self) -> Result<Vec<Codec>, Error> {
        let mut count = 0;
        // SAFETY: o vetor tem o tamanho informado ao driver.
        let found = unsafe {
            nvenc!(self.functions, nvEncGetEncodeGUIDCount(self.encoder, &mut count))?;
            let mut found = vec![GUID::zeroed(); count as usize];
            nvenc!(self.functions, nvEncGetEncodeGUIDs(self.encoder, found.as_mut_ptr(), count, &mut count))?;
            found
        };
        Ok(CODECS.into_iter().filter(|(_, guid)| found.contains(guid)).map(|(codec, _)| codec).collect())
    }

    fn start(device: ID3D11Device, settings: &Settings) -> Result<Self, Error> {
        let mut session = Self::open(device)?;
        let supported = CODECS.into_iter().find(|(codec, _)| *codec == settings.codec);
        let Some((_, codec)) = supported.filter(|_| session.codecs().is_ok_and(|codecs| codecs.contains(&settings.codec))) else {
            return Err(Error::Encoder(format!("esta placa não codifica {}", codec_name(settings.codec))));
        };
        let (encoder, preset, tuning) = (session.encoder, NV_ENC_PRESET_P4_GUID, NV_ENC_TUNING_INFO_HIGH_QUALITY);
        let mut starting = NV_ENC_PRESET_CONFIG { version: NV_ENC_PRESET_CONFIG_VERSION, ..Default::default() };
        starting.presetCfg.version = NV_ENC_CONFIG_VERSION;
        // SAFETY: as estruturas dizem a própria versão e vivem durante cada chamada.
        unsafe {
            nvenc!(session.functions, nvEncGetEncodePresetConfigEx(encoder, codec, preset, tuning, &mut starting))?;
            let mut config = configure(starting.presetCfg, settings);
            let (width, height) = settings.size;
            let mut parameters = NV_ENC_INITIALIZE_PARAMS {
                version: NV_ENC_INITIALIZE_PARAMS_VERSION,
                encodeGUID: codec,
                presetGUID: preset,
                tuningInfo: tuning,
                encodeWidth: width,
                encodeHeight: height,
                darWidth: width,
                darHeight: height,
                frameRateNum: settings.fps,
                frameRateDen: 1,
                enablePTD: 1,
                encodeConfig: &mut config,
                ..Default::default()
            };
            nvenc!(session.functions, nvEncInitializeEncoder(encoder, &mut parameters)).map_err(|error| session.explained(error))?;
        }
        for _ in 0..SLOTS {
            session.add_slot(settings.size)?;
        }
        Ok(session)
    }

    /// Junta o que o driver explica sobre o último erro.
    fn explained(&self, error: Error) -> Error {
        // SAFETY: o texto é do driver, termina em zero e vale até a próxima chamada.
        let text = unsafe {
            let text = self.functions.nvEncGetLastErrorString.map_or(ptr::null(), |function| function(self.encoder));
            if text.is_null() { Default::default() } else { CStr::from_ptr(text).to_string_lossy() }
        };
        if text.is_empty() { error } else { Error::Encoder(format!("{error}: {text}")) }
    }

    fn add_slot(&mut self, size: (u32, u32)) -> Result<(), Error> {
        let texture = create_texture(&self.device, &nv12_texture(size))?;
        let mut resource = NV_ENC_REGISTER_RESOURCE {
            version: NV_ENC_REGISTER_RESOURCE_VERSION,
            resourceType: NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX,
            width: size.0,
            height: size.1,
            resourceToRegister: texture.as_raw(),
            bufferFormat: NV_ENC_BUFFER_FORMAT_NV12,
            bufferUsage: NV_ENC_INPUT_IMAGE,
            ..Default::default()
        };
        let mut output = NV_ENC_CREATE_BITSTREAM_BUFFER { version: NV_ENC_CREATE_BITSTREAM_BUFFER_VERSION, ..Default::default() };
        // SAFETY: a textura é do device da sessão e vive no `Slot` até deixar de ser registrada. O que já foi criado entra
        // na lista antes de um erro sair daqui, para o `Drop` devolver.
        unsafe {
            nvenc!(self.functions, nvEncRegisterResource(self.encoder, &mut resource))?;
            let created = nvenc!(self.functions, nvEncCreateBitstreamBuffer(self.encoder, &mut output));
            self.slots.push(Slot { texture, registered: resource.registeredResource, bitstream: output.bitstreamBuffer });
            created
        }
    }

    /// Entrega um quadro à placa. Precisa haver um `Slot` livre.
    fn submit(&mut self, frame: &Frame, index: u64, fps: u32, force_key: bool) -> Result<(), Error> {
        let number = self.submitted % SLOTS;
        let slot = &self.slots[number];
        fill(&self.context, &slot.texture, frame, &self.device)?;
        let mut input = NV_ENC_MAP_INPUT_RESOURCE {
            version: NV_ENC_MAP_INPUT_RESOURCE_VERSION,
            registeredResource: slot.registered,
            ..Default::default()
        };
        // SAFETY: textura registrada nesta sessão e fora de uso. As estruturas vivem durante as chamadas, e o que foi mapeado
        // é solto em `receive`, ou aqui se a placa recusar o quadro.
        unsafe {
            nvenc!(self.functions, nvEncMapInputResource(self.encoder, &mut input))?;
            let mut picture = NV_ENC_PIC_PARAMS {
                version: NV_ENC_PIC_PARAMS_VERSION,
                inputWidth: frame.width,
                inputHeight: frame.height,
                encodePicFlags: if force_key { NV_ENC_PIC_FLAG_FORCEIDR as u32 } else { 0 },
                frameIdx: index as u32,
                inputTimeStamp: pacing::tick_of(index, fps) as u64,
                inputBuffer: input.mappedResource,
                outputBitstream: slot.bitstream,
                bufferFmt: input.mappedBufferFmt,
                pictureStruct: NV_ENC_PIC_STRUCT_FRAME,
                ..Default::default()
            };
            if let Err(error) = nvenc!(self.functions, nvEncEncodePicture(self.encoder, &mut picture)) {
                let error = self.explained(error);
                let _ = nvenc!(self.functions, nvEncUnmapInputResource(self.encoder, input.mappedResource));
                return Err(error);
            }
        }
        self.pending.push_back(Pending { slot: number, mapped: input.mappedResource, index });
        self.submitted += 1;
        Ok(())
    }

    /// Espera o quadro mais antigo ficar pronto. Devolve o número dele, se é chave e os bytes.
    fn receive(&mut self) -> Result<Option<(u64, bool, Vec<u8>)>, Error> {
        let Some(Pending { slot, mapped, index }) = self.pending.pop_front() else { return Ok(None) };
        let bitstream = self.slots[slot].bitstream;
        let mut output = NV_ENC_LOCK_BITSTREAM { version: NV_ENC_LOCK_BITSTREAM_VERSION, outputBitstream: bitstream, ..Default::default() };
        // SAFETY: entre `Lock` e `Unlock` o driver garante os bytes que informou, e a cópia termina antes. A entrada é solta
        // mesmo que a leitura falhe.
        unsafe {
            let read = nvenc!(self.functions, nvEncLockBitstream(self.encoder, &mut output)).and_then(|()| {
                let bytes = slice::from_raw_parts(output.bitstreamBufferPtr.cast::<u8>(), output.bitstreamSizeInBytes as usize).to_vec();
                nvenc!(self.functions, nvEncUnlockBitstream(self.encoder, bitstream)).map(|()| bytes)
            });
            let unmapped = nvenc!(self.functions, nvEncUnmapInputResource(self.encoder, mapped));
            let bytes = read.map_err(|error| self.explained(error))?;
            unmapped?;
            Ok(Some((index, output.pictureType == NV_ENC_PIC_TYPE_IDR, bytes)))
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.encoder.is_null() {
            return;
        }
        while !self.pending.is_empty() {
            let _ = self.receive();
        }
        let mut end =
            NV_ENC_PIC_PARAMS { version: NV_ENC_PIC_PARAMS_VERSION, encodePicFlags: NV_ENC_PIC_FLAG_EOS as u32, ..Default::default() };
        // SAFETY: nada mais está em uso: os quadros pendentes acabaram de sair. Cada coisa é devolvida uma vez, e o codificador por
        // último. Aqui um erro não tem conserto, e só vai para o log.
        unsafe {
            if !self.slots.is_empty() {
                let _ = nvenc!(self.functions, nvEncEncodePicture(self.encoder, &mut end));
            }
            for slot in &self.slots {
                let _ = nvenc!(self.functions, nvEncUnregisterResource(self.encoder, slot.registered));
                if !slot.bitstream.is_null() {
                    let _ = nvenc!(self.functions, nvEncDestroyBitstreamBuffer(self.encoder, slot.bitstream));
                }
            }
            if let Err(error) = nvenc!(self.functions, nvEncDestroyEncoder(self.encoder)) {
                tracing::warn!("{error}");
            }
        }
    }
}

/// Taxa constante, sem quadros B e sem quadro-chave por conta própria: quem pede cada um é o motor.
/// A cor vai escrita no fluxo como BT.709 em faixa limitada, que é como a imagem chega.
fn configure(mut config: NV_ENC_CONFIG, settings: &Settings) -> NV_ENC_CONFIG {
    config.gopLength = NVENC_INFINITE_GOPLENGTH;
    config.frameIntervalP = 1;
    let rate = &mut config.rcParams;
    rate.rateControlMode = NV_ENC_PARAMS_RC_CBR;
    rate.averageBitRate = settings.bitrate();
    rate.maxBitRate = settings.bitrate();
    // Um segundo de folga. O da predefinição é para outra taxa.
    rate.vbvBufferSize = settings.bitrate();
    rate.vbvInitialDelay = settings.bitrate();
    rate.set_enableLookahead(0);
    rate.lookaheadDepth = 0;
    rate.set_zeroReorderDelay(1);
    let color = NV_ENC_CONFIG_H264_VUI_PARAMETERS {
        videoSignalTypePresentFlag: 1,
        videoFormat: NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED,
        videoFullRangeFlag: 0,
        colourDescriptionPresentFlag: 1,
        colourPrimaries: NV_ENC_VUI_COLOR_PRIMARIES_BT709,
        transferCharacteristics: NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709,
        colourMatrix: NV_ENC_VUI_MATRIX_COEFFS_BT709,
        ..Default::default()
    };
    // SAFETY: a predefinição foi pedida para este codec, então o campo da união lido aqui é o que o driver preencheu.
    unsafe {
        match settings.codec {
            Codec::H264 => {
                config.profileGUID = NV_ENC_H264_PROFILE_HIGH_GUID;
                let codec = &mut config.encodeCodecConfig.h264Config;
                codec.idrPeriod = NVENC_INFINITE_GOPLENGTH;
                codec.set_repeatSPSPPS(1);
                codec.chromaFormatIDC = 1;
                codec.h264VUIParameters = color;
            }
            Codec::Hevc => {
                config.profileGUID = NV_ENC_HEVC_PROFILE_MAIN_GUID;
                let codec = &mut config.encodeCodecConfig.hevcConfig;
                codec.idrPeriod = NVENC_INFINITE_GOPLENGTH;
                codec.set_repeatSPSPPS(1);
                codec.set_chromaFormatIDC(1);
                codec.set_pixelBitDepthMinus8(0);
                codec.hevcVUIParameters = color;
            }
            Codec::Av1 => {
                config.profileGUID = NV_ENC_AV1_PROFILE_MAIN_GUID;
                let codec = &mut config.encodeCodecConfig.av1Config;
                codec.idrPeriod = NVENC_INFINITE_GOPLENGTH;
                codec.set_repeatSeqHdr(1);
                codec.set_chromaFormatIDC(1);
                codec.set_inputPixelBitDepthMinus8(0);
                codec.set_pixelBitDepthMinus8(0);
                codec.colorPrimaries = color.colourPrimaries;
                codec.transferCharacteristics = color.transferCharacteristics;
                codec.matrixCoefficients = color.colourMatrix;
                codec.colorRange = 0;
            }
        }
    }
    config
}

/// Copia o quadro para a textura de entrada: dentro da placa quando ele está no mesmo device, da memória quando não está.
fn fill(context: &ID3D11DeviceContext, texture: &ID3D11Texture2D, frame: &Frame, device: &ID3D11Device) -> Result<(), Error> {
    if let Some(converted) = Converted::of(frame).filter(|converted| converted.device() == device) {
        // SAFETY: mesmo device, formato e tamanho.
        unsafe { context.CopyResource(texture, converted.texture()) };
        return Ok(());
    }
    let bytes = frame.nv12()?;
    // SAFETY: `nv12` conferiu que há uma linha de `width` bytes por linha de luz e metade disso de cor, logo em seguida.
    unsafe { context.UpdateSubresource(texture, 0, None, bytes.as_ptr().cast(), frame.width, bytes.len() as u32) };
    Ok(())
}

pub struct NvencEncoder {
    session: Session,
    settings: Settings,
    config: CodecConfig,
}

impl NvencEncoder {
    /// Abre na primeira placa NVIDIA. Se os quadros vierem de outra, a sessão muda para ela no primeiro.
    pub fn new(settings: Settings) -> Result<Self, Error> {
        let adapter = device::adapters()?.into_iter().find(|adapter| adapter.nvenc);
        let adapter = adapter.ok_or_else(|| Error::Encoder("nenhuma placa NVIDIA com NVENC".into()))?;
        let session = Session::start(adapter.create_device()?.0, &settings)?;
        let (width, height) = settings.size;
        Ok(Self { session, settings, config: CodecConfig { codec: settings.codec, width, height, parameter_sets: Vec::new() } })
    }

    /// Cada método de captura tem o próprio device, e a textura de um não abre no outro. A sessão nova começa em quadro-chave.
    fn follow(&mut self, frame: &Frame) -> Result<Vec<Packet>, Error> {
        let device = Converted::of(frame).map(Converted::device);
        let Some(device) = device.filter(|&device| *device != self.session.device && device::is_nvidia(device)) else {
            return Ok(Vec::new());
        };
        let packets = self.flush()?;
        self.session = Session::start(device.clone(), &self.settings)?;
        Ok(packets)
    }

    fn receive(&mut self) -> Result<Option<Packet>, Error> {
        let Some((index, key, data)) = self.session.receive()? else { return Ok(None) };
        if key && self.config.parameter_sets.is_empty() {
            self.config.parameter_sets = mp4::parameter_sets(self.config.codec, &data);
        }
        let pts = pacing::tick_of(index, self.settings.fps);
        let duration = pacing::tick_of(index + 1, self.settings.fps) - pts;
        Ok(Some(Packet { track: Track::Video, pts, duration, key, data }))
    }
}

impl Encoder for NvencEncoder {
    /// Os pacotes saem com até dois quadros de atraso.
    fn encode(&mut self, frame: &Frame, index: u64, force_key: bool) -> Result<Vec<Packet>, Error> {
        self.settings.check_size(frame)?;
        let mut packets = self.follow(frame)?;
        if self.session.pending.len() == SLOTS {
            packets.extend(self.receive()?);
        }
        self.session.submit(frame, index, self.settings.fps, force_key)?;
        Ok(packets)
    }

    fn flush(&mut self) -> Result<Vec<Packet>, Error> {
        std::iter::from_fn(|| self.receive().transpose()).collect()
    }

    fn codec(&self) -> CodecConfig {
        self.config.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rewindeck_engine::sources::Image;

    use super::{
        super::tests::{SETTINGS, check_frames_and_keys},
        *,
    };
    use crate::capture::{read, software_device};

    /// Só roda onde há placa NVIDIA, o que o CI não tem.
    #[test]
    fn every_codec_of_the_card_keeps_frames_and_keys() {
        let Some(adapter) = device::adapters().unwrap().into_iter().find(|adapter| adapter.nvenc) else {
            eprintln!("pulado: sem NVENC");
            return;
        };
        for codec in codecs(&adapter).unwrap() {
            let settings = Settings { codec, ..SETTINGS };
            check_frames_and_keys(&mut NvencEncoder::new(settings).unwrap(), settings);
        }
    }

    #[test]
    fn an_error_says_the_call_the_name_and_the_number() {
        let text = check("nvEncEncodePicture", NV_ENC_ERR_INVALID_PARAM).unwrap_err().to_string();
        assert!(text.contains("nvEncEncodePicture") && text.contains("NV_ENC_ERR_INVALID_PARAM (8)"), "{text}");
        assert!(check("x", 99).unwrap_err().to_string().contains("(99)"));
    }

    #[test]
    fn a_frame_from_memory_arrives_whole_in_the_input_texture() {
        let ((device, context), size) = (software_device(), (64, 48));
        let Ok(texture) = create_texture(&device, &nv12_texture(size)) else {
            eprintln!("pulado: sem textura NV12");
            return;
        };
        let bytes: Vec<u8> = (0..64 * 48 * 3 / 2).map(|byte| (byte % 251) as u8).collect();
        let frame = Frame { width: 64, height: 48, at: 0, image: Image::Nv12(Arc::from(bytes.clone())) };
        fill(&context, &texture, &frame, &device).unwrap();
        assert!(read(&device, &context, &mut None, &texture, 0, size).unwrap() == bytes);
    }
}
