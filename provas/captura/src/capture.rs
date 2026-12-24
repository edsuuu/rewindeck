//! Os dois métodos. Cada um cria o próprio device, na placa que desenha o monitor principal.

use std::time::{Duration, Instant};

use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, *},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, factory},
};

use crate::Result;

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub struct Image {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
    /// Tempo desde o último quadro novo. Tela parada também envelhece.
    pub age: Duration,
    /// Só a Desktop Duplication informa.
    pub protected: bool,
}

pub trait Source: Sized {
    fn open() -> Result<Self>;
    /// Espera um pouco por quadros novos e devolve quantos vieram.
    fn poll(&mut self, events: &mut Vec<String>) -> Result<u32>;
    fn image(&mut self) -> Result<Option<Image>>;
}

struct Screen {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput1,
    monitor: HMONITOR,
}

fn primary() -> Result<Screen> {
    // SAFETY: chamadas COM sobre objetos recém-criados; os ponteiros de saída são variáveis locais.
    unsafe {
        let dxgi: IDXGIFactory1 = CreateDXGIFactory1()?;
        for adapter in (0..).map_while(|index| dxgi.EnumAdapters1(index).ok()) {
            for output in (0..).map_while(|index| adapter.EnumOutputs(index).ok()) {
                let description = output.GetDesc()?;
                let area = description.DesktopCoordinates;
                if !description.AttachedToDesktop.as_bool() || (area.left, area.top) != (0, 0) {
                    continue;
                }
                let (mut device, mut context) = (None, None);
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
                let (device, context) = device.zip(context).ok_or("sem device")?;
                return Ok(Screen { device, context, output: output.cast()?, monitor: description.Monitor });
            }
        }
    }
    Err("nenhum monitor principal".into())
}

/// O último quadro, numa cópia que o processador lê uma vez por segundo.
struct Latest {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    at: Instant,
    protected: bool,
}

impl Latest {
    fn new(screen: &Screen) -> Self {
        Self { device: screen.device.clone(), context: screen.context.clone(), staging: None, at: Instant::now(), protected: false }
    }

    fn keep(&mut self, texture: &ID3D11Texture2D) -> Result<()> {
        // SAFETY: a cópia é recriada sempre que o tamanho muda, então as duas texturas são iguais.
        unsafe {
            let mut description = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut description);
            if description.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                return Err(format!("formato inesperado: {:?}", description.Format).into());
            }
            let (width, height) = (description.Width, description.Height);
            if self.staging.as_ref().is_none_or(|(_, w, h)| (*w, *h) != (width, height)) {
                description.Usage = D3D11_USAGE_STAGING;
                description.BindFlags = 0;
                description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                description.MiscFlags = 0;
                let mut staging = None;
                self.device.CreateTexture2D(&description, None, Some(&mut staging))?;
                self.staging = Some((staging.ok_or("sem textura")?, width, height));
            }
            if let Some((staging, ..)) = &self.staging {
                self.context.CopyResource(staging, texture);
            }
        }
        self.at = Instant::now();
        Ok(())
    }

    fn image(&self) -> Result<Option<Image>> {
        let Some((staging, width, height)) = &self.staging else { return Ok(None) };
        let (width, height) = (*width as usize, *height as usize);
        let mut bgra = Vec::with_capacity(width * height * 4);
        // SAFETY: cada linha lida tem `width * 4` bytes a partir de `RowPitch * linha`, dentro do que `Map` devolveu.
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for row in 0..height {
                let line = mapped.pData.cast::<u8>().add(row * mapped.RowPitch as usize);
                bgra.extend_from_slice(std::slice::from_raw_parts(line, width * 4));
            }
            self.context.Unmap(staging, 0);
        }
        Ok(Some(Image { width, height, bgra, age: self.at.elapsed(), protected: self.protected }))
    }
}

pub struct Wgc {
    runtime: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    latest: Latest,
}

enum Target {
    Monitor,
    Window(HWND),
}

impl Wgc {
    /// Só o conteúdo desta janela, sem nada do resto da tela.
    pub fn window(window: HWND) -> Result<Self> {
        Self::start(Target::Window(window))
    }

    fn start(target: Target) -> Result<Self> {
        let screen = primary()?;
        // SAFETY: device e monitor vivos; as chamadas só devolvem objetos COM novos.
        let (runtime, item) = unsafe {
            let dxgi: IDXGIDevice = screen.device.cast()?;
            let runtime: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let items = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match target {
                Target::Monitor => items.CreateForMonitor(screen.monitor)?,
                Target::Window(window) => items.CreateForWindow(window)?,
            };
            (runtime, item)
        };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&runtime, FORMAT, 3, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.StartCapture()?;
        Ok(Self { runtime, pool, session, size, latest: Latest::new(&screen) })
    }
}

impl Source for Wgc {
    fn open() -> Result<Self> {
        Self::start(Target::Monitor)
    }

    fn poll(&mut self, events: &mut Vec<String>) -> Result<u32> {
        let mut count = 0;
        loop {
            let frame = match self.pool.TryGetNextFrame() {
                Ok(frame) => frame,
                // Fila vazia: a chamada dá certo e devolve um objeto nulo.
                Err(error) if error.code().is_ok() => break,
                Err(error) => return Err(error.into()),
            };
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            // SAFETY: a superfície da captura é uma textura D3D11 do nosso device.
            let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
            self.latest.keep(&texture)?;
            count += 1;
            let size = frame.ContentSize()?;
            frame.Close()?;
            if size != self.size {
                events.push(format!("tamanho mudou de {}x{} para {}x{}", self.size.Width, self.size.Height, size.Width, size.Height));
                self.size = size;
                self.pool.Recreate(&self.runtime, FORMAT, 3, size)?;
            }
        }
        std::thread::sleep(Duration::from_millis(4));
        Ok(count)
    }

    fn image(&mut self) -> Result<Option<Image>> {
        self.latest.image()
    }
}

impl Drop for Wgc {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub struct Dda {
    duplication: IDXGIOutputDuplication,
    latest: Latest,
    /// Esperas sem nada e avisos sem imagem nova desde a última leitura.
    timeouts: u32,
    unpresented: u32,
}

impl Source for Dda {
    fn open() -> Result<Self> {
        let screen = primary()?;
        // SAFETY: device e saída são da mesma placa, como a chamada exige.
        let duplication = unsafe { screen.output.DuplicateOutput(&screen.device)? };
        Ok(Self { duplication, latest: Latest::new(&screen), timeouts: 0, unpresented: 0 })
    }

    fn poll(&mut self, events: &mut Vec<String>) -> Result<u32> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: os ponteiros de saída são locais; todo quadro obtido é devolvido antes do próximo.
        unsafe {
            match self.duplication.AcquireNextFrame(20, &mut info, &mut resource) {
                Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    self.timeouts += 1;
                    if self.timeouts.is_multiple_of(40) {
                        events.push(format!("{} esperas sem nada e {} avisos sem imagem", self.timeouts, self.unpresented));
                    }
                    return Ok(0);
                }
                result => result?,
            }
            // Zero: só o mouse mudou, ou é o quadro inicial, que pode vir preto sem ser defeito.
            let presented = info.LastPresentTime != 0;
            self.unpresented += u32::from(!presented);
            let kept = match &resource {
                Some(resource) if presented => resource.cast::<ID3D11Texture2D>().map_err(Into::into).and_then(|t| self.latest.keep(&t)),
                _ => Ok(()),
            };
            self.duplication.ReleaseFrame()?;
            kept?;
            let protected = info.ProtectedContentMaskedOut.as_bool();
            if presented && protected != self.latest.protected {
                events.push(format!("conteúdo protegido: {protected}"));
                self.latest.protected = protected;
            }
            Ok(u32::from(presented))
        }
    }

    fn image(&mut self) -> Result<Option<Image>> {
        self.latest.image()
    }
}
