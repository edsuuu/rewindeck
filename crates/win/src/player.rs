//! O tocador do Windows, usado quadro a quadro: ele decodifica, toca o som e sincroniza, e nós copiamos a imagem.

use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::mpsc::{self, Sender},
    time::Duration,
};

use rewindeck_core::{
    contract::{Error, SECOND, Tick},
    size::Resolution,
};
use windows::{
    Win32::{
        Foundation::{RECT, S_OK},
        Graphics::{
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::{CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmap, IWICImagingFactory, WICBitmapCacheOnDemand},
        },
        Media::MediaFoundation::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::{BSTR, Interface, PCWSTR, implement},
};

use crate::{describe, encode};

/// Um vídeo do disco que não disse o tamanho até aqui não vai dizer.
const OPENING: Duration = Duration::from_secs(5);

pub struct SystemPlayer {
    engine: IMFMediaEngine,
    /// Onde o Windows põe o quadro, já reduzido para a tela da galeria.
    picture: IWICBitmap,
    size: (u32, u32),
}

#[implement(IMFMediaEngineNotify)]
struct Events(Sender<Result<(), String>>);

impl IMFMediaEngineNotify_Impl for Events_Impl {
    fn EventNotify(&self, event: u32, reason: usize, code: u32) -> windows::core::Result<()> {
        // Depois da abertura ninguém mais escuta.
        let _ = match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => self.0.send(Ok(())),
            MF_MEDIA_ENGINE_EVENT_ERROR => self.0.send(Err(format!("motivo {reason}, 0x{code:08X}"))),
            _ => Ok(()),
        };
        Ok(())
    }
}

impl SystemPlayer {
    /// Abre parado no primeiro quadro.
    pub fn open(video: &Path) -> Result<Self, Error> {
        encode::mf::start()?;
        let (sender, opened) = mpsc::channel();
        let notify: IMFMediaEngineNotify = Events(sender).into();
        // Aberto por nós, e não por endereço: um `#` ou `%` no nome da pasta quebraria o endereço.
        let path: Vec<u16> = video.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: chamadas COM sobre objetos criados aqui, e o caminho termina em zero.
        let create = || unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or(windows::Win32::Foundation::E_POINTER)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = factory.CreateInstance(0, &attributes)?;
            let images: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let file = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, PCWSTR(path.as_ptr()))?;
            // O endereço só serve para o Windows saber que é MP4.
            engine.cast::<IMFMediaEngineEx>()?.SetSourceFromByteStream(&file, &BSTR::from("video.mp4"))?;
            Ok((engine, images))
        };
        let (engine, images) = create().map_err(refused)?;
        let answer = opened.recv_timeout(OPENING).unwrap_or_else(|_| Err("o Windows não respondeu".into()));
        let prepared = answer.map_err(Error::Player).and_then(|()| prepare(&engine, &images).map_err(refused));
        match prepared {
            Ok((picture, size)) => Ok(Self { engine, picture, size }),
            Err(error) => {
                shutdown(&engine);
                Err(error)
            }
        }
    }

    pub fn play(&self, playing: bool) {
        // SAFETY: o motor está vivo até o `Drop`.
        self.warn("tocar ou pausar", unsafe { if playing { self.engine.Play() } else { self.engine.Pause() } });
    }

    pub fn seek(&self, position: Tick) {
        // SAFETY: como em `play`.
        self.warn("ir para", unsafe { self.engine.SetCurrentTime(position as f64 / SECOND as f64) });
    }

    pub fn set_volume(&self, volume: f32) {
        // SAFETY: como em `play`.
        self.warn("volume", unsafe { self.engine.SetVolume(f64::from(volume.clamp(0.0, 1.0))) });
    }

    pub fn volume(&self) -> f32 {
        // SAFETY: como em `play`.
        unsafe { self.engine.GetVolume() as f32 }
    }

    pub fn position(&self) -> Tick {
        // SAFETY: como em `play`.
        ticks(unsafe { self.engine.GetCurrentTime() })
    }

    pub fn length(&self) -> Tick {
        // SAFETY: como em `play`.
        ticks(unsafe { self.engine.GetDuration() })
    }

    pub fn is_playing(&self) -> bool {
        // SAFETY: como em `play`.
        unsafe { !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool() }
    }

    /// O quadro da vez em RGBA, quando ele mudou.
    pub fn new_frame(&mut self) -> Option<([usize; 2], Vec<u8>)> {
        let mut stamp = 0;
        // Direto na tabela porque "não há quadro novo" também é sucesso, e o invólucro esconde a diferença.
        // SAFETY: o motor está vivo, e o carimbo é uma variável nossa.
        let ticked = unsafe { (self.engine.vtable().OnVideoStreamTick)(self.engine.as_raw(), &mut stamp) };
        if ticked != S_OK {
            return None;
        }
        let (width, height) = self.size;
        let mut pixels = vec![0; (width * height * 4) as usize];
        let whole = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        // SAFETY: a imagem tem o tamanho do retângulo, e a lista, o tamanho da imagem.
        let copied = unsafe {
            self.engine
                .TransferVideoFrame(&self.picture, None, &whole, None)
                .and_then(|()| self.picture.CopyPixels(std::ptr::null(), width * 4, &mut pixels))
        };
        if let Err(error) = copied {
            self.warn("copiar o quadro", Err(error));
            return None;
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            *pixel = [pixel[2], pixel[1], pixel[0], 255];
        }
        Some(([width as usize, height as usize], pixels))
    }

    fn warn(&self, what: &str, result: windows::core::Result<()>) {
        if let Err(error) = result {
            tracing::warn!("tocador, {what}: {error}");
        }
    }
}

impl Drop for SystemPlayer {
    /// Solta o arquivo, que a pessoa pode querer excluir em seguida.
    fn drop(&mut self) {
        shutdown(&self.engine);
    }
}

fn shutdown(engine: &IMFMediaEngine) {
    // SAFETY: uma vez por motor, no fim.
    if let Err(error) = unsafe { engine.Shutdown() } {
        tracing::warn!("fechar o tocador: {error}");
    }
}

/// A galeria mostra o vídeo em menos de 720 linhas, e copiar 4K pelo processador a cada quadro travaria a tela.
fn prepare(engine: &IMFMediaEngine, images: &IWICImagingFactory) -> windows::core::Result<(IWICBitmap, (u32, u32))> {
    let (mut width, mut height) = (0, 0);
    // SAFETY: escreve em inteiros nossos e cria uma imagem do tamanho pedido.
    unsafe {
        engine.GetNativeVideoSize(Some(&mut width), Some(&mut height))?;
        let size = Resolution::Lines(720).fit((width.max(2), height.max(2)));
        Ok((images.CreateBitmap(size.0, size.1, &GUID_WICPixelFormat32bppBGRA, WICBitmapCacheOnDemand)?, size))
    }
}

fn refused(error: windows::core::Error) -> Error {
    Error::Player(describe("abrir o vídeo", &error))
}

/// O tamanho é "não é número" enquanto o Windows não sabe.
fn ticks(seconds: f64) -> Tick {
    if seconds.is_finite() { (seconds * SECOND as f64) as Tick } else { 0 }
}
