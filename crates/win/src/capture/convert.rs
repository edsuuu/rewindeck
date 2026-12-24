//! Imagem para NV12 dentro da placa, com escala. O processador de vídeo faz as duas contas de uma vez.

use std::mem::ManuallyDrop;

use rewindeck_core::contract::Error;
use rewindeck_engine::capture::inner_area;
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D11::*,
            Dxgi::{
                Common::{
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_TYPE, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL,
                },
                DXGI_ERROR_UNSUPPORTED,
            },
        },
    },
    core::Interface,
};

use crate::capture_error;

pub struct Converter {
    pub size: (u32, u32),
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    modes: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

/// O que entra no conversor: o tamanho da textura, o pedaço dela que interessa e onde ele fica no vídeo. Cada retângulo é
/// esquerda, topo, largura e altura.
struct Input {
    size: (u32, u32),
    area: [u32; 4],
    place: [u32; 4],
    format: DXGI_FORMAT,
    color: DXGI_COLOR_SPACE_TYPE,
}

/// Textura em NV12 onde o processador de vídeo escreve.
pub struct Target {
    pub texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

impl Converter {
    /// Da tela inteira em BGRA para o vídeo, sem esticar. Falha onde não há processador de vídeo, como na máquina do CI.
    pub fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, screen: (u32, u32), video: (u32, u32)) -> Result<Self, Error> {
        let input = Input {
            size: screen,
            area: [0, 0, screen.0, screen.1],
            place: inner_area(screen, video),
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            color: DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        };
        Self::build(device, context, &input, video)
    }

    /// De um pedaço de um quadro decodificado, que já está em NV12, para o vídeo inteiro. `size` é o da textura.
    pub fn crop(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        size: (u32, u32),
        area: [u32; 4],
        video: (u32, u32),
    ) -> Result<Self, Error> {
        let color = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
        Self::build(device, context, &Input { size, area, place: [0, 0, video.0, video.1], format: DXGI_FORMAT_NV12, color }, video)
    }

    fn build(device: &ID3D11Device, context: &ID3D11DeviceContext, input: &Input, video: (u32, u32)) -> Result<Self, Error> {
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.size.0,
            InputHeight: input.size.1,
            OutputFrameRate: rate,
            OutputWidth: video.0,
            OutputHeight: video.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let rect = |[left, top, width, height]: [u32; 4]| RECT {
            left: left as i32,
            top: top as i32,
            right: (left + width) as i32,
            bottom: (top + height) as i32,
        };
        // SAFETY: chamadas COM sobre objetos vivos. As estruturas passadas por ponteiro vivem durante cada chamada.
        let build = || unsafe {
            let device: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext1 = context.cast()?;
            let modes = device.CreateVideoProcessorEnumerator(&content)?;
            let accepts = |format, support: D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT| {
                modes.CheckVideoProcessorFormat(format).is_ok_and(|flags| flags & support.0 as u32 != 0)
            };
            if !accepts(input.format, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT)
                || !accepts(DXGI_FORMAT_NV12, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT)
            {
                return Err(DXGI_ERROR_UNSUPPORTED.into());
            }
            let processor = device.CreateVideoProcessor(&modes, 0)?;
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, input.color);
            context.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            // Sem os "melhoramentos" de imagem do driver.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect(input.area)));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect(input.place)));
            let black = D3D11_VIDEO_COLOR_0 { RGBA: D3D11_VIDEO_COLOR_RGBA { R: 0.0, G: 0.0, B: 0.0, A: 1.0 } };
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &D3D11_VIDEO_COLOR { Anonymous: black });
            Ok((device, context, modes, processor))
        };
        let (device, context, modes, processor) = build().map_err(capture_error("ID3D11VideoProcessor"))?;
        Ok(Self { size: video, device, context, modes, processor })
    }

    /// `device` é o mesmo de `new`.
    pub fn target(&self, device: &ID3D11Device) -> Result<Target, Error> {
        let texture = super::create_texture(device, &super::nv12_texture(self.size))?;
        let description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut view = None;
        // SAFETY: a textura é do mesmo device e aceita ser desenhada. O ponteiro de saída é nosso.
        unsafe { self.device.CreateVideoProcessorOutputView(&texture, &self.modes, &description, Some(&mut view)) }
            .map_err(capture_error("CreateVideoProcessorOutputView"))?;
        let view = view.ok_or_else(|| Error::Capture("CreateVideoProcessorOutputView não devolveu nada".into()))?;
        Ok(Target { texture, view })
    }

    /// `slice` é a posição da imagem na textura, que no decodificador guarda várias. Na captura é sempre zero.
    pub fn convert(&self, texture: &ID3D11Texture2D, slice: u32, target: &Target) -> Result<(), Error> {
        let description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: slice } },
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: textura e processador são do mesmo device. A vista de entrada é solta uma vez, com sucesso ou com erro.
        unsafe {
            self.device
                .CreateVideoProcessorInputView(texture, &self.modes, &description, Some(&mut view))
                .map_err(capture_error("CreateVideoProcessorInputView"))?;
            let stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(view), ..Default::default() };
            let mut streams = [stream];
            let result = self.context.VideoProcessorBlt(&self.processor, &target.view, 0, &streams);
            ManuallyDrop::drop(&mut streams[0].pInputSurface);
            result.map_err(capture_error("VideoProcessorBlt"))
        }
    }
}
