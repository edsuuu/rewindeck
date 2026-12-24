//! Windows Graphics Capture de um monitor inteiro.

use std::sync::Arc;

use rewindeck_core::contract::{Error, Probe, Tick};
use rewindeck_engine::{capture::CaptureMethod, sources::Frame};
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Graphics::{Direct3D11::ID3D11Texture2D, Dxgi::IDXGIDevice},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, factory},
};

use super::readback::Reader;
use crate::{
    capture_error,
    clock::SystemClock,
    device::{Adapter, Monitor},
};

/// O que está sendo mostrado, um esperando a vez e dois para o Windows desenhar.
const BUFFERS: i32 = 4;

pub fn supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

pub struct Wgc {
    clock: Arc<SystemClock>,
    reader: Reader,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    /// O último quadro. Fica aberto porque com a tela parada não vem outro.
    current: Option<(Tick, Direct3D11CaptureFrame, ID3D11Texture2D)>,
    /// Quadro que chegou com carimbo depois do tique pedido. Fica para o próximo.
    ahead: Option<(Tick, Direct3D11CaptureFrame)>,
}

impl Wgc {
    pub fn open(adapter: &Adapter, monitor: &Monitor, video: Option<(u32, u32)>, clock: Arc<SystemClock>) -> Result<Self, Error> {
        let (device, context) = adapter.create_device()?;
        // SAFETY: device e monitor vivos; as chamadas só devolvem objetos COM novos.
        let (runtime_device, item) = unsafe {
            let dxgi: IDXGIDevice = device.cast().map_err(capture_error("IDXGIDevice"))?;
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi).map_err(capture_error("CreateDirect3D11DeviceFromDXGIDevice"))?;
            let runtime_device: IDirect3DDevice = inspectable.cast().map_err(capture_error("IDirect3DDevice"))?;
            let items: IGraphicsCaptureItemInterop =
                factory::<GraphicsCaptureItem, _>().map_err(capture_error("IGraphicsCaptureItemInterop"))?;
            let item: GraphicsCaptureItem = items.CreateForMonitor(monitor.handle).map_err(capture_error("CreateForMonitor"))?;
            (runtime_device, item)
        };
        let size = item.Size().map_err(capture_error("GraphicsCaptureItem::Size"))?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&runtime_device, format, BUFFERS, size)
            .map_err(capture_error("CreateFreeThreaded"))?;
        let session = pool.CreateCaptureSession(&item).map_err(capture_error("CreateCaptureSession"))?;
        // O Windows 10 não deixa tirar a borda amarela. O cursor já vem ligado.
        if let Err(error) = session.SetIsBorderRequired(false) {
            tracing::debug!("borda da captura: {error}");
        }
        session.StartCapture().map_err(capture_error("StartCapture"))?;
        let reader = Reader::new(device, context, (size.Width as u32, size.Height as u32), video);
        Ok(Self { clock, reader, pool, session, size, current: None, ahead: None })
    }

    fn next(&mut self) -> Result<Option<(Tick, Direct3D11CaptureFrame)>, Error> {
        if let Some(ahead) = self.ahead.take() {
            return Ok(Some(ahead));
        }
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            // Fila vazia: a chamada dá certo e devolve um objeto nulo.
            Err(error) if error.code().is_ok() => return Ok(None),
            Err(error) => return Err(capture_error("TryGetNextFrame")(error)),
        };
        let stamp = frame.SystemRelativeTime().map_err(capture_error("SystemRelativeTime"))?;
        Ok(Some((self.clock.from_system(stamp.duration), frame)))
    }
}

impl CaptureMethod for Wgc {
    fn poll(&mut self, until: Tick) -> Result<bool, Error> {
        let mut changed = false;
        while let Some((at, frame)) = self.next()? {
            if at > until {
                self.ahead = Some((at, frame));
                break;
            }
            if frame.ContentSize().map_err(capture_error("ContentSize"))? != self.size {
                return Err(Error::Capture("a resolução do monitor mudou".into()));
            }
            let surface = frame.Surface().map_err(capture_error("Surface"))?;
            let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(capture_error("IDirect3DDxgiInterfaceAccess"))?;
            // SAFETY: a superfície da captura é sempre uma textura D3D11 do nosso device.
            let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(capture_error("ID3D11Texture2D"))?;
            // Devolve o lugar na fila na hora, sem esperar a última referência sumir.
            if let Some((_, older, _)) = self.current.replace((at, frame, texture)) {
                close(&older);
            }
            changed = true;
        }
        Ok(changed)
    }

    fn frame(&mut self) -> Result<Option<Frame>, Error> {
        let Some((at, _, texture)) = &self.current else { return Ok(None) };
        self.reader.frame(texture, *at).map(Some)
    }

    fn probe(&mut self) -> Result<Option<Probe>, Error> {
        let Some((_, _, texture)) = &self.current else { return Ok(None) };
        Ok(Some(Probe { bgra: self.reader.probe(texture)?, protected: false }))
    }

    /// Com a fila cheia o Windows para de entregar, e o que está nela envelhece.
    fn idle(&mut self, until: Tick) -> Result<(), Error> {
        self.poll(until).map(|_| ())
    }
}

fn close(frame: &Direct3D11CaptureFrame) {
    if let Err(error) = frame.Close() {
        tracing::warn!("fechar o quadro capturado: {error}");
    }
}

impl Drop for Wgc {
    fn drop(&mut self) {
        for result in [self.session.Close(), self.pool.Close()] {
            if let Err(error) = result {
                tracing::warn!("encerrar a captura: {error}");
            }
        }
    }
}
