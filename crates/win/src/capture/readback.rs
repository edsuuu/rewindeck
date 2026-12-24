//! Da textura da placa para a memória: o quadro inteiro e a imagem reduzida da sonda.

use std::{
    any::Any,
    fs::File,
    io::BufWriter,
    slice,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use rewindeck_core::{
    black::{self, PROBE_SIZE},
    contract::{Error, Tick},
};
use rewindeck_engine::sources::{Frame, GpuImage, Image};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_NV12};

use super::convert::{Converter, Target};
use crate::capture_error;

/// Lê as texturas de uma captura. Vale para um tamanho de tela: quando ele muda, a captura inteira é aberta de novo.
pub struct Reader {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    screen: (u32, u32),
    converter: Option<Converter>,
    converted: Pool,
    chain: Option<Chain>,
    full_copy: Option<ID3D11Texture2D>,
    small_copy: Option<ID3D11Texture2D>,
}

/// Quadro em NV12 que continua na placa.
pub struct Converted {
    target: Target,
    size: (u32, u32),
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    copy: Arc<Mutex<Option<ID3D11Texture2D>>>,
    bytes: OnceLock<Vec<u8>>,
}

impl Converted {
    /// O quadro como textura, se ele ainda está na placa.
    pub fn of(frame: &Frame) -> Option<&Self> {
        let Image::Gpu(image) = &frame.image else { return None };
        let image: &dyn Any = image.as_ref();
        image.downcast_ref()
    }

    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.target.texture
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }
}

impl GpuImage for Converted {
    /// Lido uma vez só, mesmo que o quadro se repita.
    fn nv12(&self) -> Result<&[u8], Error> {
        if let Some(bytes) = self.bytes.get() {
            return Ok(bytes);
        }
        let mut copy = self.copy.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = read(&self.device, &self.context, &mut copy, self.texture(), 0, self.size)?;
        Ok(self.bytes.get_or_init(|| bytes))
    }
}

/// Quadros convertidos. O que ninguém mais segura recebe o próximo, e assim quem guarda um quadro não o vê mudar.
pub(crate) struct Pool {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    converted: Vec<Arc<Converted>>,
    copy: Arc<Mutex<Option<ID3D11Texture2D>>>,
}

impl Pool {
    pub fn new(device: ID3D11Device, context: ID3D11DeviceContext) -> Self {
        Self { device, context, converted: Vec::new(), copy: Arc::default() }
    }

    /// Um quadro novo de `converter`, com a imagem que `draw` puser na textura dele.
    pub fn frame(&mut self, converter: &Converter, at: Tick, draw: impl FnOnce(&Target) -> Result<(), Error>) -> Result<Frame, Error> {
        let free = self.converted.iter_mut().position(|converted| Arc::get_mut(converted).is_some());
        let index = free.unwrap_or(self.converted.len());
        if free.is_none() {
            self.converted.push(Arc::new(Converted {
                target: converter.target(&self.device)?,
                size: converter.size,
                device: self.device.clone(),
                context: self.context.clone(),
                copy: self.copy.clone(),
                bytes: OnceLock::new(),
            }));
        }
        let converted = &mut self.converted[index];
        if let Some(converted) = Arc::get_mut(converted) {
            converted.bytes.take();
        }
        draw(&converted.target)?;
        let (width, height) = converter.size;
        Ok(Frame { width, height, at, image: Image::Gpu(converted.clone()) })
    }
}

/// Cópia da tela com as reduções pela metade que a placa calcula.
struct Chain {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    /// A menor redução que ainda cobre a imagem da sonda.
    level: u32,
}

impl Reader {
    /// Com `video`, a placa converte para NV12 neste tamanho. Se ela não souber, a imagem sai como veio e o motor converte.
    pub fn new(device: ID3D11Device, context: ID3D11DeviceContext, screen: (u32, u32), video: Option<(u32, u32)>) -> Self {
        let converter = video.and_then(|video| {
            Converter::new(&device, &context, screen, video)
                .inspect_err(|error| tracing::warn!("a placa não converte a imagem, e o processador vai converter: {error}"))
                .ok()
        });
        let converted = Pool::new(device.clone(), context.clone());
        Self { device, context, screen, converter, converted, chain: None, full_copy: None, small_copy: None }
    }

    pub fn frame(&mut self, texture: &ID3D11Texture2D, at: Tick) -> Result<Frame, Error> {
        if let Some(converter) = &self.converter {
            match self.converted.frame(converter, at, |target| converter.convert(texture, 0, target)) {
                Ok(frame) => return Ok(frame),
                Err(error) => tracing::warn!("a placa parou de converter a imagem, e o processador assume: {error}"),
            }
            self.converter = None;
            self.converted.converted.clear();
        }
        // Os codificadores só aceitam lado par.
        let (width, height) = (self.screen.0 & !1, self.screen.1 & !1);
        let bytes = read(&self.device, &self.context, &mut self.full_copy, texture, 0, (width, height))?;
        Ok(Frame { width, height, at, image: Image::Bgra(bytes.into()) })
    }

    /// A placa reduz pela metade até chegar perto e o processador termina: pouca memória atravessa, e todo pixel conta.
    pub fn probe(&mut self, texture: &ID3D11Texture2D) -> Result<Vec<u8>, Error> {
        let chain = match &mut self.chain {
            Some(chain) => chain,
            none => none.insert(Chain::new(&self.device, self.screen)?),
        };
        // SAFETY: as duas texturas são do mesmo device, em BGRA, e o nível 0 tem o tamanho da tela.
        unsafe {
            self.context.CopySubresourceRegion(&chain.texture, 0, 0, 0, 0, texture, 0, None);
            self.context.GenerateMips(&chain.view);
        }
        let size = (self.screen.0 >> chain.level, self.screen.1 >> chain.level);
        let bytes = read(&self.device, &self.context, &mut self.small_copy, &chain.texture, chain.level, size)?;
        Ok(black::shrink(&bytes, (size.0 as usize, size.1 as usize)))
    }
}

impl Chain {
    fn new(device: &ID3D11Device, (width, height): (u32, u32)) -> Result<Self, Error> {
        let covers = |level: &u32| width >> level >= PROBE_SIZE.0 as u32 && height >> level >= PROBE_SIZE.1 as u32;
        let level = (1..).take_while(covers).last().unwrap_or(0);
        let description = D3D11_TEXTURE2D_DESC {
            MipLevels: level + 1,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..super::screen_texture((width, height))
        };
        let texture = super::create_texture(device, &description)?;
        let mut view = None;
        // SAFETY: a textura aceita ser lida por shader, e o ponteiro de saída é nosso.
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }.map_err(capture_error("CreateShaderResourceView"))?;
        let view = view.ok_or_else(|| Error::Capture("CreateShaderResourceView não devolveu nada".into()))?;
        Ok(Self { texture, view, level })
    }
}

/// Um nível da textura, sem a sobra no fim de cada linha. `copy` guarda a cópia que o processador pode ler:
/// a cada chamada com a mesma `copy`, o formato e o tamanho têm de ser os mesmos.
pub(crate) fn read(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    copy: &mut Option<ID3D11Texture2D>,
    texture: &ID3D11Texture2D,
    level: u32,
    (width, height): (u32, u32),
) -> Result<Vec<u8>, Error> {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: escreve numa estrutura nossa.
    unsafe { texture.GetDesc(&mut description) };
    let (whole_width, whole_height) = (description.Width >> level, description.Height >> level);
    if whole_width < width || whole_height < height {
        return Err(Error::Capture("a textura é menor que a imagem pedida".into()));
    }
    let copy = match copy {
        Some(copy) => copy,
        none => none.insert(super::create_texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                Width: whole_width,
                Height: whole_height,
                MipLevels: 1,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..description
            },
        )?),
    };
    // No NV12 a cor vem logo depois da luz, com metade das linhas. Aí a altura pedida é sempre a da textura.
    let (line, lines) = match description.Format {
        DXGI_FORMAT_NV12 if whole_height == height => (width as usize, height as usize * 3 / 2),
        DXGI_FORMAT_NV12 => return Err(Error::Capture("NV12 só é lido inteiro".into())),
        _ => (width as usize * 4, height as usize),
    };
    let mut bytes = Vec::with_capacity(line * lines);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: `copy` tem o tamanho e o formato do nível lido. Cada linha começa em `RowPitch × linha` e tem `line` bytes,
    // dentro do que `Map` devolveu, e nada é lido depois de `Unmap`.
    unsafe {
        context.CopySubresourceRegion(&*copy, 0, 0, 0, 0, texture, level, None);
        context.Map(&*copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(capture_error("Map"))?;
        for row in 0..lines {
            let start = mapped.pData.cast::<u8>().add(row * mapped.RowPitch as usize);
            bytes.extend_from_slice(slice::from_raw_parts(start, line));
        }
        context.Unmap(&*copy, 0);
    }
    Ok(bytes)
}

/// Grava uma imagem BGRA em PNG, sem transparência.
pub fn save_png(file: File, bgra: &[u8], (width, height): (u32, u32)) -> Result<(), Error> {
    let rgb: Vec<u8> = bgra.as_chunks::<4>().0.iter().flat_map(|&[blue, green, red, _]| [red, green, blue]).collect();
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let write = |encoder: png::Encoder<'_, _>| {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgb)?;
        writer.finish()
    };
    write(encoder).map_err(|error| Error::Capture(format!("PNG: {error}")))
}

#[cfg(test)]
mod tests {
    use rewindeck_core::black::{GRID_SIZE, Grid};

    use super::{super::software_device, *};

    /// Uma tela com a metade esquerda preta e a direita branca.
    fn half_black(device: &ID3D11Device, (width, height): (u32, u32)) -> ID3D11Texture2D {
        let pixels: Vec<u8> = (0..width * height).flat_map(|index| [if index % width < width / 2 { 0 } else { 255 }; 4]).collect();
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 };
        let mut texture = None;
        // SAFETY: `pixels` tem `SysMemPitch × height` bytes e vive até o fim da chamada.
        unsafe { device.CreateTexture2D(&super::super::screen_texture((width, height)), Some(&data), Some(&mut texture)) }.unwrap();
        texture.unwrap()
    }

    #[test]
    fn a_probe_shows_each_half_of_the_screen_in_its_place() {
        for screen in [(1920, 1080), (1366, 768), (640, 361), (100, 60)] {
            let (device, context) = software_device();
            let texture = half_black(&device, screen);
            let bgra = Reader::new(device, context, screen, None).probe(&texture).unwrap();
            assert_eq!(bgra.len(), PROBE_SIZE.0 * PROBE_SIZE.1 * 4);
            let grid = Grid::new(&bgra).0;
            let last = grid.len() - 1;
            assert_eq!((grid[0], grid[last - GRID_SIZE.0 + 1]), (0, 0), "{screen:?}");
            assert_eq!((grid[GRID_SIZE.0 - 1], grid[last]), (255, 255), "{screen:?}");
        }
    }

    #[test]
    fn a_frame_keeps_the_picture_with_or_without_a_video_processor() {
        let (screen, video) = ((640, 360), (320, 180));
        for asked in [None, Some(video)] {
            let (device, context) = software_device();
            let texture = half_black(&device, screen);
            let frame = Reader::new(device, context, screen, asked).frame(&texture, 7).unwrap();
            let converted = matches!(frame.image, Image::Gpu(_));
            assert!(!converted || asked.is_some());
            assert_eq!(
                (frame.width, frame.height, frame.at),
                (if converted { video } else { screen }.0, if converted { video } else { screen }.1, 7)
            );
            let nv12 = frame.nv12().unwrap();
            assert!(
                nv12[0].abs_diff(16) <= 1 && nv12[frame.width as usize - 1].abs_diff(235) <= 1,
                "{} {}",
                nv12[0],
                nv12[frame.width as usize - 1]
            );
        }
    }

    #[test]
    fn a_png_opens_with_the_same_colors() {
        let path = std::env::temp_dir().join(format!("rewindeck-{}.png", std::process::id()));
        save_png(File::create_new(&path).unwrap(), &[1, 2, 3, 255, 4, 5, 6, 0], (2, 1)).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap())).read_info().unwrap();
        let mut rgb = [0; 6];
        reader.next_frame(&mut rgb).unwrap();
        drop(reader);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(rgb, [3, 2, 1, 6, 5, 4]);
    }
}
