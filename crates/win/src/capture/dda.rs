//! Desktop Duplication de um monitor. O Windows só avisa que a tela mudou; a imagem fica guardada aqui.

use std::sync::Arc;

use rewindeck_core::{
    black::{Grid, Limits},
    contract::{Error, Probe, Tick},
};
use rewindeck_engine::{capture::CaptureMethod, sources::Frame};
use windows::{
    Win32::Graphics::{
        Direct3D11::{ID3D11DeviceContext, ID3D11Texture2D},
        Dxgi::{
            Common::{DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED},
            DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIOutputDuplication,
        },
    },
    core::Interface,
};

use super::readback::Reader;
use crate::{
    capture_error,
    clock::SystemClock,
    device::{Adapter, Monitor},
};

pub struct Dda {
    clock: Arc<SystemClock>,
    context: ID3D11DeviceContext,
    reader: Reader,
    duplication: IDXGIOutputDuplication,
    /// Nossa cópia da tela. A do Windows precisa ser devolvida logo, senão ele para de juntar as mudanças.
    screen: ID3D11Texture2D,
    received: Received,
    at: Tick,
    protected: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Received {
    Nothing,
    /// O quadro de abertura, que ninguém desenhou ainda: pode vir preto sem a tela estar preta.
    Opening,
    Presented,
}

impl Dda {
    pub fn open(adapter: &Adapter, monitor: &Monitor, video: Option<(u32, u32)>, clock: Arc<SystemClock>) -> Result<Self, Error> {
        let (device, context) = adapter.create_device()?;
        // SAFETY: device e saída são da mesma placa, como a chamada exige.
        let duplication = unsafe { monitor.output.DuplicateOutput(&device) }.map_err(capture_error("DuplicateOutput"))?;
        // SAFETY: só lê a descrição de um objeto vivo.
        let description = unsafe { duplication.GetDesc() };
        // ponytail: monitor girado vem deitado. Se alguém precisar, o processador de vídeo sabe girar.
        if ![DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&description.Rotation) {
            return Err(Error::Capture("o Desktop Duplication não atende monitor girado".into()));
        }
        let size = (description.ModeDesc.Width, description.ModeDesc.Height);
        let screen = super::create_texture(&device, &super::screen_texture(size))?;
        let reader = Reader::new(device, context.clone(), size, video);
        Ok(Self { clock, context, reader, duplication, screen, received: Received::Nothing, at: 0, protected: false })
    }

    /// O quadro de abertura só conta se mostrar alguma coisa.
    fn small_image(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.received == Received::Nothing {
            return Ok(None);
        }
        let bgra = self.reader.probe(&self.screen)?;
        let is_black = || Grid::new(&bgra).0.iter().all(|&luma| luma <= Limits::default().black_max);
        Ok(if self.received == Received::Opening && is_black() { None } else { Some(bgra) })
    }
}

impl CaptureMethod for Dda {
    /// O Windows junta as mudanças desde a última devolução, então uma leitura por quadro basta.
    fn poll(&mut self, until: Tick) -> Result<bool, Error> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: os ponteiros de saída são locais.
        match unsafe { self.duplication.AcquireNextFrame(0, &mut info, &mut resource) } {
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            result => result.map_err(capture_error("AcquireNextFrame"))?,
        }
        // Zero quer dizer que só o cursor mudou, e ele não está na imagem.
        let presented = info.LastPresentTime != 0;
        let changed = presented || self.received == Received::Nothing;
        let copy = || {
            let texture: ID3D11Texture2D = resource.as_ref().ok_or(DXGI_ERROR_WAIT_TIMEOUT)?.cast()?;
            // SAFETY: as duas são do mesmo device, com o tamanho e o formato que a duplicação informou.
            unsafe { self.context.CopyResource(&self.screen, &texture) };
            Ok(())
        };
        let copied = if changed { copy() } else { Ok(()) };
        // SAFETY: devolve o quadro obtido acima, tenha a cópia dado certo ou não.
        unsafe { self.duplication.ReleaseFrame() }.map_err(capture_error("ReleaseFrame"))?;
        copied.map_err(capture_error("ID3D11Texture2D"))?;
        if presented {
            self.received = Received::Presented;
            self.at = self.clock.from_counter(info.LastPresentTime).min(until);
            self.protected = info.ProtectedContentMaskedOut.as_bool();
        } else if changed {
            self.received = Received::Opening;
            self.at = until;
        }
        Ok(changed)
    }

    fn frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.received != Received::Presented && self.small_image()?.is_none() {
            return Ok(None);
        }
        self.reader.frame(&self.screen, self.at).map(Some)
    }

    fn probe(&mut self) -> Result<Option<Probe>, Error> {
        Ok(self.small_image()?.map(|bgra| Probe { bgra, protected: self.protected }))
    }
}
