//! Do quadro decodificado para o quadro que o codificador recebe: o pedaço certo, no tamanho certo.

use std::ptr;

use rewindeck_core::contract::{Error, Tick};
use rewindeck_engine::sources::{Frame, Image};
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};

use super::{decoder::Picture, layout::Layout, scale::Scaler};
use crate::capture::{
    Pool,
    convert::{Converter, Target},
};

/// Prepara o que cada tipo de quadro precisa no primeiro que chega.
pub struct Framing {
    layout: Layout,
    card: Option<OnCard>,
    scaler: Option<Scaler>,
}

impl Framing {
    pub fn new(layout: Layout) -> Self {
        Self { layout, card: None, scaler: None }
    }

    pub fn frame(&mut self, picture: &Picture, at: Tick) -> Result<Frame, Error> {
        match picture {
            Picture::Card { texture, slice, .. } => {
                let card = match &mut self.card {
                    Some(card) => card,
                    none => none.insert(OnCard::new(texture, self.layout)?),
                };
                card.frame(texture, *slice, at)
            }
            Picture::Memory { bytes, size } => self.in_memory(bytes, *size, at),
        }
    }

    fn in_memory(&mut self, bytes: &[u8], size: (u32, u32), at: Tick) -> Result<Frame, Error> {
        let Layout { area: [left, top, width, height], size: video } = self.layout;
        if left + width > size.0 || top + height > size.1 {
            return Err(too_small(size));
        }
        let whole = (size.0 as usize, size.1 as usize);
        let nv12 = if self.layout.keeps_scale() {
            piece(bytes, whole, self.layout.area.map(|side| side as usize))
        } else {
            self.scaler.get_or_insert_with(|| Scaler::new(self.layout.area, video)).resize(bytes, whole)
        };
        Ok(Frame { width: video.0, height: video.1, at, image: Image::Nv12(nv12.into()) })
    }
}

/// Só recorta. No NV12 as linhas de cor vêm depois das de luz, com metade da altura e a mesma largura em bytes.
fn piece(bytes: &[u8], (width, height): (usize, usize), [left, top, wide, high]: [usize; 4]) -> Vec<u8> {
    let lines = (top..top + high).chain(height + top / 2..height + (top + high) / 2);
    lines.flat_map(|line| &bytes[line * width + left..][..wide]).copied().collect()
}

/// O trabalho feito inteiro na placa, sem a imagem passar pela memória.
struct OnCard {
    context: ID3D11DeviceContext,
    layout: Layout,
    converter: Converter,
    pool: Pool,
}

impl OnCard {
    fn new(texture: &ID3D11Texture2D, layout: Layout) -> Result<Self, Error> {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: escreve numa estrutura nossa, e a textura está viva.
        let (device, context) = unsafe {
            texture.GetDesc(&mut description);
            let device: ID3D11Device = texture.GetDevice().map_err(crate::capture_error("GetDevice"))?;
            let context = device.GetImmediateContext().map_err(crate::capture_error("GetImmediateContext"))?;
            (device, context)
        };
        let size = (description.Width, description.Height);
        let [left, top, width, height] = layout.area;
        if left + width > size.0 || top + height > size.1 {
            return Err(too_small(size));
        }
        let converter = Converter::crop(&device, &context, size, layout.area, layout.size)?;
        Ok(Self { pool: Pool::new(device, context.clone()), context, layout, converter })
    }

    fn frame(&mut self, texture: &ID3D11Texture2D, slice: u32, at: Tick) -> Result<Frame, Error> {
        let Self { context, layout, converter, pool } = self;
        pool.frame(converter, at, |target| {
            if layout.keeps_scale() {
                copy(context, layout.area, texture, slice, target);
                return Ok(());
            }
            converter.convert(texture, slice, target)
        })
    }
}

/// Sem mudança de tamanho os pixels passam como estão, sem o processador de vídeo tocar neles.
fn copy(context: &ID3D11DeviceContext, [left, top, width, height]: [u32; 4], texture: &ID3D11Texture2D, slice: u32, target: &Target) {
    let area = D3D11_BOX { left, top, front: 0, right: left + width, bottom: top + height, back: 1 };
    // SAFETY: as duas texturas são NV12 do mesmo device, a área é par e cabe nas duas, e a estrutura vive durante a chamada.
    unsafe { context.CopySubresourceRegion(&target.texture, 0, 0, 0, 0, texture, slice, Some(ptr::from_ref(&area))) };
}

fn too_small((width, height): (u32, u32)) -> Error {
    Error::Player(format!("o decodificador entregou {width} × {height}, menor que o vídeo"))
}
