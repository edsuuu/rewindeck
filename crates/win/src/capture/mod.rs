//! Os jeitos de capturar um monitor: os dois do Windows (WGC, Desktop Duplication) e o do driver da NVIDIA (NvFBC).

pub mod affinity;
pub(crate) mod convert;
mod dda;
pub mod nvfbc_driver;
mod nvfbc_keylase;
mod nvfbc_keylase_abi;
mod readback;
pub mod wgc;

use std::sync::Arc;

use rewindeck_core::contract::{Error, Method};
use rewindeck_engine::capture::CaptureMethod;
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11Texture2D,
    },
    Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC},
};

#[cfg(test)]
pub(crate) use self::readback::read;
pub use self::readback::save_png;
pub(crate) use self::readback::{Converted, Pool};
use crate::{capture_error, clock::SystemClock, device};

/// Abre um método no monitor. Com `video`, a imagem sai em NV12 e neste tamanho quando a placa sabe converter;
/// sem ele, em BGRA, como o Windows entregou.
pub fn open(method: Method, monitor: &str, video: Option<(u32, u32)>, clock: Arc<SystemClock>) -> Result<Box<dyn CaptureMethod>, Error> {
    let (adapter, monitor) = device::find(Some(monitor))?;
    Ok(match method {
        Method::Wgc => Box::new(wgc::Wgc::open(&adapter, &monitor, video, clock)?),
        Method::Dda => Box::new(dda::Dda::open(&adapter, &monitor, video, clock)?),
        Method::NvFbc => Box::new(nvfbc_keylase::NvFbc::open(&adapter, &monitor, video, clock)?),
    })
}

/// Textura na placa com o formato que as duas capturas entregam.
fn screen_texture((width, height): (u32, u32)) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        ..Default::default()
    }
}

/// O formato que os codificadores recebem.
pub(crate) fn nv12_texture(size: (u32, u32)) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC { Format: DXGI_FORMAT_NV12, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..screen_texture(size) }
}

pub(crate) fn create_texture(device: &ID3D11Device, description: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D, Error> {
    let mut texture = None;
    // SAFETY: a descrição e o ponteiro de saída vivem durante a chamada.
    unsafe { device.CreateTexture2D(description, None, Some(&mut texture)) }.map_err(capture_error("CreateTexture2D"))?;
    texture.ok_or_else(|| Error::Capture("CreateTexture2D não devolveu a textura".into()))
}

/// O desenhista de reserva do Windows, pelo processador: existe em qualquer máquina, inclusive na do CI.
#[cfg(test)]
pub(crate) fn software_device() -> (ID3D11Device, windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext) {
    use windows::Win32::{Foundation::HMODULE, Graphics::Direct3D::D3D_DRIVER_TYPE_WARP, Graphics::Direct3D11::*};

    let (mut device, mut context) = (None, None);
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    // SAFETY: os ponteiros de saída são variáveis nossas.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .unwrap();
    device.zip(context).unwrap()
}
