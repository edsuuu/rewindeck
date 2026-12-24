//! NvFBCToSys v3, com os dados de habilitação publicados pelo wrapper keylase.
//! Não modifica arquivos do driver. Fonte: keylase/nvidia-patch/win/nvfbcwrp/nvfbcwrp_main.cpp.
use super::{nvfbc_keylase_abi::*, readback::Reader};
use crate::{
    capture_error,
    clock::SystemClock,
    device::{Adapter, Monitor},
};
use rewindeck_core::{
    black::{Grid, Limits},
    contract::{Error, Probe, Tick},
};
use rewindeck_engine::{capture::CaptureMethod, sources::Frame};
use std::{ffi::c_void, mem, ptr::NonNull, sync::Arc};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Graphics::{
            Direct3D9::{D3D_SDK_VERSION, D3DADAPTER_IDENTIFIER9, Direct3DCreate9},
            Direct3D11::{ID3D11DeviceContext, ID3D11Texture2D},
            Dwm::DwmFlush,
            Gdi::{RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow},
        },
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{s, w},
};

const GEFORCE_DATA: [u32; 4] = [0xAEF5_7AC5, 0x401D_1A39, 0x1B85_6BBE, 0x9ED0_CEBA];

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: referência de LoadLibraryExW; o objeto já foi liberado.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}
struct Session {
    object: NonNull<Object>,
    _library: Library,
}
impl Session {
    fn table(&self) -> &Vtable {
        // SAFETY: objeto criado pelo driver, vivo até Drop, ABI INvFBCToSys_v3.
        unsafe { &*self.object.as_ref().vtable }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: Release é chamado uma vez, antes de descarregar a DLL.
        let code = unsafe { (self.table().release)(self.object.as_ptr()) };
        if code != 0 {
            tracing::warn!("NvFBCToSysRelease: {} ({code})", result_name(code));
        }
    }
}

pub struct NvFbc {
    // Ordem de Drop: Release antes de invalidar o endereço do buffer.
    session: Session,
    buffer: Box<*mut c_void>,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    reader: Reader,
    size: (u32, u32),
    max_size: (u32, u32),
    received: bool,
    confirmed: bool,
    at: Tick,
}
// SAFETY: posse exclusiva da sessão/buffer, chamadas serializadas por &mut self.
// Adapter::create_device protege o contexto D3D11 para uso entre threads.
unsafe impl Send for NvFbc {}

fn check(call: &str, code: i32, internal: u32) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(Error::Capture(format!("{call}: {} ({code}), driver=0x{internal:08X}", result_name(code)))) }
}

/// Uma sessão criada num desktop parado pode esperar um segundo e devolver só zeros.
/// Pede uma pintura inicial, sem ativar janelas nem mexer no foco.
fn refresh_desktop() {
    // SAFETY: HWND ausente indica o desktop; nenhuma memória é emprestada.
    if !unsafe { RedrawWindow(None, None, None, RDW_INVALIDATE | RDW_ALLCHILDREN) }.as_bool() {
        tracing::debug!("NvFBC: o desktop não aceitou a solicitação de pintura inicial");
    }
    // SAFETY: sincroniza a composição pendente. Sem DWM, o erro não impede tentar NvFBC.
    if let Err(error) = unsafe { DwmFlush() } {
        tracing::debug!("NvFBC: DwmFlush: {error}");
    }
}

fn ordinal(monitor: &Monitor) -> Result<u32, Error> {
    // SAFETY: versão pública do runtime, sem ponteiros emprestados.
    let d3d = unsafe { Direct3DCreate9(D3D_SDK_VERSION) }.ok_or_else(|| Error::Capture("Direct3DCreate9 sem objeto".into()))?;
    // Ordinais D3D9 não são necessariamente os índices DXGI.
    for index in 0..unsafe { d3d.GetAdapterCount() } {
        let mut description = D3DADAPTER_IDENTIFIER9::default();
        // SAFETY: índice na contagem e saída local.
        unsafe { d3d.GetAdapterIdentifier(index, 0, &mut description) }.map_err(capture_error("GetAdapterIdentifier"))?;
        let bytes: Vec<u8> = description.DeviceName.iter().map(|byte| *byte as u8).take_while(|byte| *byte != 0).collect();
        if String::from_utf8_lossy(&bytes).trim_start_matches(r"\\.\").eq_ignore_ascii_case(&monitor.name) {
            return Ok(index);
        }
    }
    Err(Error::Capture(format!("NvFBC: monitor {} sem ordinal D3D9", monitor.name)))
}

impl NvFbc {
    pub fn open(adapter: &Adapter, monitor: &Monitor, video: Option<(u32, u32)>, _clock: Arc<SystemClock>) -> Result<Self, Error> {
        if !cfg!(target_pointer_width = "64") {
            return Err(Error::Capture("NvFBC requer Windows x64".into()));
        }
        let (device, context) = adapter.create_device()?;
        if !crate::device::is_nvidia(&device) {
            return Err(Error::Capture("NvFBC requer monitor conectado à GPU NVIDIA".into()));
        }
        let adapter_index = ordinal(monitor)?;
        // SAFETY: nome fixo, busca restrita à pasta do sistema.
        let library = Library(
            unsafe { LoadLibraryExW(w!("NvFBC64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(capture_error("NvFBC64.dll"))?,
        );
        // SAFETY: assinatura NvFBC_CreateEx do SDK Windows. Library mantém o endereço válido.
        let create: Create = unsafe {
            mem::transmute(GetProcAddress(library.0, s!("NvFBC_CreateEx")).ok_or_else(|| Error::Capture("NvFBC_CreateEx ausente".into()))?)
        };
        let mut private = GEFORCE_DATA;
        // SAFETY: struct C de escalares/ponteiros; reservados devem ser zero.
        let mut params: CreateParams = unsafe { mem::zeroed() };
        params.version = version::<CreateParams>(2);
        params.interface_type = TO_SYS;
        params.adapter = adapter_index;
        params.private_data = private.as_mut_ptr().cast();
        params.private_size = size_of_val(&private) as u32;
        // SAFETY: struct exata e dados privados vivos durante a chamada.
        check("NvFBC_CreateEx", unsafe { create(&mut params) }, 0)?;
        let object = NonNull::new(params.object).ok_or_else(|| Error::Capture("NvFBC_CreateEx sem objeto".into()))?;
        let session = Session { object, _library: library };
        let mut buffer = Box::new(std::ptr::null_mut());
        // SAFETY: struct C de escalares/ponteiros, reservados zerados.
        let mut setup: SetupParams = unsafe { mem::zeroed() };
        setup.version = version::<SetupParams>(2);
        setup.buffer = &mut *buffer;
        // ARGB=0: bytes BGRA no Windows little endian. O driver desenha o cursor no quadro, como o WGC.
        setup.flags = WITH_CURSOR;
        // SAFETY: ABI v3, buffer estável até Release.
        check("NvFBCToSysSetUp", unsafe { (session.table().setup)(object.as_ptr(), &mut setup) }, 0)?;
        let size = monitor.size;
        let texture = super::create_texture(&device, &super::screen_texture(size))?;
        let reader = Reader::new(device, context.clone(), size, video);
        refresh_desktop();
        Ok(Self {
            session,
            buffer,
            context,
            texture,
            reader,
            size,
            max_size: (params.max_width, params.max_height),
            received: false,
            confirmed: false,
            at: 0,
        })
    }
    fn small_image(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if !self.received {
            return Ok(None);
        }
        let bgra = self.reader.probe(&self.texture)?;
        // Como no DDA, o primeiro buffer preto não prova que a captura começou.
        if !self.confirmed && Grid::new(&bgra).0.iter().all(|&luma| luma <= Limits::default().black_max) {
            return Ok(None);
        }
        self.confirmed = true;
        Ok(Some(bgra))
    }
}
impl CaptureMethod for NvFbc {
    fn poll(&mut self, until: Tick) -> Result<bool, Error> {
        self.received = false;
        // SAFETY: structs C de escalares/ponteiros, reservados zerados.
        let (mut info, mut grab): (GrabInfo, GrabParams) = unsafe { (mem::zeroed(), mem::zeroed()) };
        grab.version = version::<GrabParams>(1);
        // NOWAIT não evita a espera de abertura sem nenhuma imagem apresentada. Na
        // abertura, usa o timeout documentado; depois, o relógio do motor dita o ritmo.
        grab.flags = if self.confirmed { NOWAIT } else { WAIT_WITH_TIMEOUT };
        grab.wait = if self.confirmed { 0 } else { 16 };
        grab.info = &mut info;
        // SAFETY: objeto e saídas válidos, chamada exclusiva nesta instância.
        let code = unsafe { (self.session.table().grab)(self.session.object.as_ptr(), &mut grab) };
        check("NvFBCToSysGrabFrame", code, info.driver_error)?;
        if info.protected != 0 {
            return check("NvFBCToSysGrabFrame", PROTECTED_CONTENT, info.driver_error).map(|_| false);
        }
        if info.recreate != 0 || (info.width, info.height) != self.size {
            return check("NvFBCToSysGrabFrame", INVALIDATED_SESSION, info.driver_error).map(|_| false);
        }
        if self.buffer.is_null()
            || info.width == 0
            || info.height == 0
            || info.buffer_width < info.width
            || info.buffer_width > self.max_size.0
            || info.height > self.max_size.1
        {
            return Err(Error::Capture("NvFBC entregou buffer ou dimensões inválidos".into()));
        }
        let pitch = info.buffer_width.checked_mul(4).ok_or_else(|| Error::Capture("NvFBC: pitch inválido".into()))?;
        // SAFETY: sucesso fornece buffer BGRA com o pitch informado. UpdateSubresource copia antes de voltar.
        unsafe { self.context.UpdateSubresource(&self.texture, 0, None, *self.buffer, pitch, 0) };
        self.received = true;
        self.at = until;
        Ok(true)
    }
    fn frame(&mut self) -> Result<Option<Frame>, Error> {
        if !self.received || !self.confirmed && self.small_image()?.is_none() {
            return Ok(None);
        }
        self.reader.frame(&self.texture, self.at).map(Some)
    }
    fn probe(&mut self) -> Result<Option<Probe>, Error> {
        Ok(self.small_image()?.map(|bgra| Probe { bgra, protected: false }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rewindeck_engine::sources::Clock;
    use std::time::{Duration, Instant};
    #[test]
    #[ignore = "diagnóstico visual do desktop real; salva BGRA e NV12 do mesmo quadro"]
    fn nvfbc_clock_snapshot() {
        crate::start().unwrap();
        let clock = Arc::new(SystemClock::start());
        let (adapter, monitor) = crate::device::find(None).unwrap();
        let mut capture = NvFbc::open(&adapter, &monitor, None, clock.clone()).unwrap();
        let frame = (0..120).find_map(|_| {
            capture.poll(clock.now()).unwrap();
            capture.frame().unwrap()
        });
        let frame = frame.expect("sem imagem inicial");
        let rewindeck_engine::sources::Image::Bgra(bgra) = &frame.image else {
            panic!("esperado BGRA sem conversão");
        };
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        super::super::readback::save_png(std::fs::File::create(folder.join("nvfbc-clock-raw.png")).unwrap(), bgra, monitor.size).unwrap();
        // SAFETY: contexto vivo, criado por esta captura; GetDevice devolve referência COM própria.
        let device = unsafe { capture.context.GetDevice() }.unwrap();
        let mut reader = Reader::new(device, capture.context.clone(), monitor.size, Some(monitor.size));
        let converted = reader.frame(&capture.texture, frame.at).unwrap();
        std::fs::write(folder.join("nvfbc-clock-converted.nv12"), converted.nv12().unwrap().as_ref()).unwrap();
        println!("quadro {}x{} salvo em BGRA e NV12 sem perda", monitor.size.0, monitor.size.1);
    }
    #[test]
    #[ignore = "requer desktop visível, com imagem, conectado à GPU NVIDIA"]
    fn nvfbc_hardware_smoke() {
        crate::start().unwrap();
        let clock = Arc::new(SystemClock::start());
        let (adapter, monitor) = crate::device::find(None).unwrap();
        let mut capture = NvFbc::open(&adapter, &monitor, Some(monitor.size), clock.clone()).unwrap();
        let mut times = Vec::with_capacity(120);
        for _ in 0..120 {
            let started = Instant::now();
            let at = clock.now();
            capture.poll(at).unwrap();
            let frame = capture.frame().unwrap();
            times.push(started.elapsed());
            assert!(frame.is_some(), "driver não entregou imagem inicial verificável; sessão aceita não valida gravação");
            let frame = frame.unwrap();
            assert_eq!((frame.width, frame.height), monitor.size);
            clock.sleep_until(at + rewindeck_core::contract::SECOND / 60);
        }
        times.sort_unstable();
        let p95 = times[times.len() * 95 / 100];
        println!(
            "NvFBC {:?}: {} quadros válidos, mediana={:?}, p95={p95:?}, máximo={:?}",
            capture.size,
            times.len(),
            times[times.len() / 2],
            times.last().unwrap()
        );
        assert!(p95 < Duration::from_millis(50), "captura voltou a bloquear: p95={p95:?}");
    }
}
