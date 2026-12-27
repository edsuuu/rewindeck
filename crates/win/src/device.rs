//! Placas, monitores e versão do Windows.

use std::path::PathBuf;

use rewindeck_core::contract::Error;
use windows::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{HMODULE, POINT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Multithread,
            },
            Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1},
            Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW, MonitorFromPoint},
        },
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            SystemInformation::{GetSystemDirectoryW, OSVERSIONINFOW},
        },
    },
    core::{Interface, Owned, w},
};

use crate::capture_error;

/// Windows 10 versão 2004: o primeiro que deixa tirar as nossas janelas da captura.
pub const OLDEST_BUILD: u32 = 19_041;
const NVIDIA: u32 = 0x10DE;

pub struct Adapter {
    pub name: String,
    pub nvidia: bool,
    /// Desenha pelo processador: é o que existe em máquina sem placa de vídeo.
    pub software: bool,
    /// Placa NVIDIA com a biblioteca do NVENC instalada pelo driver. Quais codecs ela aceita é outra pergunta.
    pub nvenc: bool,
    pub monitors: Vec<Monitor>,
    handle: IDXGIAdapter1,
}

pub struct Monitor {
    /// Nome que o Windows dá à saída, como `DISPLAY1`.
    pub name: String,
    pub size: (u32, u32),
    pub primary: bool,
    pub(crate) handle: HMONITOR,
    pub(crate) output: IDXGIOutput1,
}

pub fn windows_build() -> u32 {
    let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: a estrutura é nossa e diz o próprio tamanho. Diferente de `GetVersionEx`, não mente sobre a versão.
    let _ = unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

/// A pasta de sistema, como `C:\Windows\System32`. As variáveis de ambiente também dizem, mas qualquer programa as muda.
pub fn system_folder() -> PathBuf {
    let mut buffer = [0; 260];
    // SAFETY: a saída é nossa, e a função recebe o tamanho dela.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    PathBuf::from(String::from_utf16_lossy(buffer.get(..length).unwrap_or_default()))
}

/// Se há processo com um destes nomes de arquivo. A lista do Windows basta: nenhum processo é aberto.
pub fn is_running(names: &[&str]) -> bool {
    // SAFETY: a lista é fechada uma vez, por `Owned`, e a estrutura diz o próprio tamanho.
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(|list| Owned::new(list)) else { return false };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = Process32FirstW(*list, &mut entry);
        while found.is_ok() {
            let file = text(&entry.szExeFile);
            if names.iter().any(|name| name.eq_ignore_ascii_case(&file)) {
                return true;
            }
            found = Process32NextW(*list, &mut entry);
        }
    }
    false
}

pub fn adapters() -> Result<Vec<Adapter>, Error> {
    // SAFETY: chamadas COM sobre objetos que esta função acabou de receber.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(capture_error("CreateDXGIFactory1"))?;
        let mut adapters = Vec::new();
        while let Ok(handle) = factory.EnumAdapters1(adapters.len() as u32) {
            let description = handle.GetDesc1().map_err(capture_error("IDXGIAdapter1::GetDesc1"))?;
            let software = description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let nvidia = description.VendorId == NVIDIA;
            let nvenc = nvidia && nvenc_library().is_ok();
            let monitors = monitors(&handle)?;
            adapters.push(Adapter { name: text(&description.Description), software, nvidia, nvenc, monitors, handle });
        }
        Ok(adapters)
    }
}

pub(crate) fn nvenc_library() -> windows::core::Result<HMODULE> {
    // SAFETY: nome fixo, procurado só na pasta do sistema. Fica carregada até o processo acabar.
    unsafe { LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
}

/// Em notebook o monitor costuma ser da outra placa, e aí a textura da captura não serve ao NVENC.
pub(crate) fn is_nvidia(device: &ID3D11Device) -> bool {
    // SAFETY: chamadas COM sobre objetos vivos.
    let vendor = || unsafe { Ok::<_, windows::core::Error>(device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.VendorId) };
    vendor().is_ok_and(|vendor| vendor == NVIDIA)
}

/// O nome e o tamanho do monitor principal de agora, sem abrir a placa: serve para perguntar a cada segundo.
pub fn primary() -> Option<(String, (u32, u32))> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a saída é local e tem o tamanho declarado, que é o da estrutura com o nome.
    let read = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), (&raw mut info).cast()) };
    let area = info.monitorInfo.rcMonitor;
    let size = ((area.right - area.left) as u32, (area.bottom - area.top) as u32);
    read.as_bool().then(|| (text(&info.szDevice).trim_start_matches(r"\\.\").to_owned(), size))
}

/// O monitor com este nome, ou o principal, e a placa que o desenha. Lista tudo de novo a cada chamada:
/// depois que o Windows muda a tela, o que foi listado antes não vale mais.
pub fn find(name: Option<&str>) -> Result<(Adapter, Monitor), Error> {
    for mut adapter in adapters()? {
        let is_wanted = |monitor: &Monitor| name.map_or(monitor.primary, |name| monitor.name.eq_ignore_ascii_case(name));
        if let Some(index) = adapter.monitors.iter().position(is_wanted) {
            let monitor = adapter.monitors.swap_remove(index);
            return Ok((adapter, monitor));
        }
    }
    Err(Error::Capture(name.map_or("nenhum monitor ligado".into(), |name| format!("o monitor {name} não está ligado"))))
}

fn monitors(adapter: &IDXGIAdapter1) -> Result<Vec<Monitor>, Error> {
    let mut monitors = Vec::new();
    // SAFETY: chamadas COM sobre objetos vivos.
    unsafe {
        for index in 0.. {
            let Ok(output) = adapter.EnumOutputs(index) else { break };
            let description = output.GetDesc().map_err(capture_error("IDXGIOutput::GetDesc"))?;
            if !description.AttachedToDesktop.as_bool() {
                continue;
            }
            let area = description.DesktopCoordinates;
            monitors.push(Monitor {
                name: text(&description.DeviceName).trim_start_matches(r"\\.\").to_owned(),
                size: ((area.right - area.left) as u32, (area.bottom - area.top) as u32),
                primary: (area.left, area.top) == (0, 0),
                handle: description.Monitor,
                output: output.cast().map_err(capture_error("IDXGIOutput1"))?,
            });
        }
    }
    Ok(monitors)
}

pub(crate) fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&unit| unit == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

impl Adapter {
    pub(crate) fn create_device(&self) -> Result<(ID3D11Device, ID3D11DeviceContext), Error> {
        let (mut device, mut context) = (None, None);
        // SAFETY: os dois ponteiros de saída são variáveis nossas. Com placa explícita o tipo tem de ser UNKNOWN.
        unsafe {
            D3D11CreateDevice(
                &self.handle,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(capture_error("D3D11CreateDevice"))?;
        let (device, context) = device.zip(context).ok_or_else(|| Error::Capture("D3D11CreateDevice não devolveu o device".into()))?;
        // O Windows Graphics Capture usa este mesmo device em threads dele.
        let lock = context.cast::<ID3D11Multithread>().map_err(capture_error("ID3D11Multithread"))?;
        // SAFETY: sem ponteiros. Devolve o valor de antes, que não interessa.
        let _ = unsafe { lock.SetMultithreadProtected(true) };
        Ok((device, context))
    }

    /// Abre e fecha uma Desktop Duplication, só para saber se o Windows deixa.
    pub fn try_duplication(&self, monitor: &Monitor) -> Result<(), Error> {
        let (device, _) = self.create_device()?;
        // SAFETY: device e saída são da mesma placa, como a chamada exige.
        unsafe { monitor.output.DuplicateOutput(&device) }.map_err(capture_error("DuplicateOutput"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_program_is_found_by_its_file_name() {
        let this = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_uppercase();
        assert!(is_running(&[&this]) && !is_running(&["nao-existe.exe"]));
    }

    #[test]
    fn an_unknown_monitor_is_refused_by_name() {
        let error = find(Some("DISPLAY99")).err().unwrap();
        assert!(error.to_string().contains("DISPLAY99"), "{error}");
    }
}
