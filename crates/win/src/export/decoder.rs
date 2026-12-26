//! Lê os quadros de um vídeo na ordem, decodificados pela placa ou pelo processador.

use std::{os::windows::ffi::OsStrExt, path::Path, ptr};

use rewindeck_core::contract::{Error, Tick};
use windows::{
    Win32::{
        Foundation::E_POINTER,
        Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D},
        Media::MediaFoundation::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, StructuredStorage::PROPVARIANT},
    },
    core::{GUID, Interface, PCWSTR},
};

use crate::{
    describe,
    encode::{mf, mft},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Um quadro em NV12. Pode ser maior que o vídeo: o decodificador completa os lados até um múltiplo de 16.
pub enum Picture {
    /// Uma posição de uma textura da placa. A amostra fica junto porque, solta, o decodificador escreve outro quadro ali.
    Card {
        texture: ID3D11Texture2D,
        slice: u32,
        _sample: IMFSample,
    },
    Memory {
        bytes: Vec<u8>,
        size: (u32, u32),
    },
}

pub struct Decoder {
    reader: IMFSourceReader,
    /// Tamanho da imagem na memória, com o que o decodificador completa.
    size: (u32, u32),
}

impl Decoder {
    /// Com `card`, quem decodifica é a placa, se ela souber. `start` é a hora de um quadro-chave, e os quadros vêm dele ou de antes.
    pub fn open(video: &Path, card: Option<&ID3D11Device>, start: Tick) -> Result<Self, Error> {
        mf::start()?;
        let reader = reader(video, card).map_err(refused("abrir o vídeo"))?;
        // SAFETY: chamadas COM sobre objetos vivos.
        let choose = || unsafe {
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO, None, &wanted)
        };
        choose().map_err(|error| Error::Player(describe(&format!("este Windows não decodifica {}", codec(&reader)), &error)))?;
        let size = size(&reader)?;
        let mut decoder = Self { reader, size };
        decoder.seek(start)?;
        Ok(decoder)
    }

    /// O próximo quadro passa a ser o quadro-chave em ou antes de `at`.
    pub fn seek(&mut self, at: Tick) -> Result<(), Error> {
        // SAFETY: os dois ponteiros valem durante a chamada.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(at)) }.map_err(refused("ir para esta hora do vídeo"))
    }

    /// O quadro seguinte e a hora dele. `None` no fim do vídeo.
    pub fn next(&mut self) -> Result<Option<(Tick, Picture)>, Error> {
        loop {
            let (mut flags, mut at, mut sample) = (0, 0, None);
            // SAFETY: os ponteiros de saída são variáveis nossas.
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample)) }
                .map_err(refused("decodificar"))?;
            let has = |flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
            if has(MF_SOURCE_READERF_ERROR) {
                return Err(Error::Player("o decodificador parou".into()));
            }
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.size = size(&self.reader)?;
            }
            if let Some(sample) = sample {
                return Ok(Some((at, self.picture(sample)?)));
            }
            if has(MF_SOURCE_READERF_ENDOFSTREAM) {
                return Ok(None);
            }
        }
    }

    fn picture(&self, sample: IMFSample) -> Result<Picture, Error> {
        // SAFETY: chamadas COM sobre objetos vivos. `GetResource` devolve uma referência, que passa a ser da textura.
        let on_card = unsafe { sample.GetBufferByIndex(0).and_then(|buffer| buffer.cast::<IMFDXGIBuffer>()) };
        if let Ok(buffer) = on_card {
            let texture = || unsafe {
                let mut texture = ptr::null_mut();
                buffer.GetResource(&ID3D11Texture2D::IID, &mut texture)?;
                if texture.is_null() {
                    return Err(E_POINTER.into());
                }
                Ok((ID3D11Texture2D::from_raw(texture), buffer.GetSubresourceIndex()?))
            };
            let (texture, slice) = texture().map_err(refused("IMFDXGIBuffer"))?;
            return Ok(Picture::Card { texture, slice, _sample: sample });
        }
        let bytes = mft::bytes(&sample)?;
        let (width, height) = self.size;
        if bytes.len() != (width * height) as usize * 3 / 2 {
            return Err(Error::Player(format!("quadro de {width} × {height} com {} bytes", bytes.len())));
        }
        Ok(Picture::Memory { bytes, size: self.size })
    }
}

/// A fábrica vem do COM, e não da `mfreadwrite.dll`: ligado a ela, o programa não abriria no Windows N.
fn reader(video: &Path, card: Option<&ID3D11Device>) -> windows::core::Result<IMFSourceReader> {
    let path: Vec<u16> = video.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: chamadas COM sobre objetos criados aqui, e o caminho termina em zero. O leitor guarda a própria referência ao gerente.
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or(E_POINTER)?;
        if let Some(card) = card {
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or(E_POINTER)?;
            manager.ResetDevice(card, token)?;
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        let file = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, PCWSTR(path.as_ptr()))?;
        let factory: IMFReadWriteClassFactory = CoCreateInstance(&CLSID_MFReadWriteClassFactory, None, CLSCTX_INPROC_SERVER)?;
        factory.CreateInstanceFromObject(&CLSID_MFSourceReader, &file, &attributes)
    }
}

fn size(reader: &IMFSourceReader) -> Result<(u32, u32), Error> {
    // SAFETY: leitura de atributos.
    let size = unsafe { reader.GetCurrentMediaType(VIDEO).and_then(|media_type| media_type.GetUINT64(&MF_MT_FRAME_SIZE)) };
    size.map(|size| ((size >> 32) as u32, size as u32)).map_err(refused("MF_MT_FRAME_SIZE"))
}

/// As quatro letras que o Windows usa para o codec do arquivo, como `HEVC` ou `AV01`.
fn codec(reader: &IMFSourceReader) -> String {
    // SAFETY: leitura de atributos.
    let format = unsafe { reader.GetNativeMediaType(VIDEO, 0).and_then(|media_type| media_type.GetGUID(&MF_MT_SUBTYPE)) };
    format.map_or("este vídeo".into(), |format| String::from_utf8_lossy(&format.data1.to_le_bytes()).into_owned())
}

fn refused(doing: &str) -> impl FnOnce(windows::core::Error) -> Error {
    move |error| Error::Player(describe(doing, &error))
}
