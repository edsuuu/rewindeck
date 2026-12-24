//! A placa, o driver e o Windows deste computador.

use windows::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1},
        System::{
            Power::{POWER_PLATFORM_ROLE_V2, PlatformRoleMobile, PlatformRoleSlate, PowerDeterminePlatformRoleEx},
            SystemInformation::OSVERSIONINFOW,
        },
    },
    core::Interface,
};

use crate::{problem::Problem, version::Version};

const NVIDIA: u32 = 0x10DE;
const FIRST_WINDOWS_11: u32 = 22_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Computer {
    /// Nome da placa sem a marca.
    pub card: String,
    pub driver: Version,
    pub windows_11: bool,
    pub notebook: bool,
}

/// O computador, para os testes escolherem um.
pub(crate) trait Machine: Send + Sync {
    /// `None` sem placa NVIDIA.
    fn look(&self) -> Result<Option<Computer>, Problem>;
}

pub(crate) struct ThisMachine;

impl Machine for ThisMachine {
    fn look(&self) -> Result<Option<Computer>, Problem> {
        let card = Self::card().map_err(|error| Problem::Machine(format!("DXGI: {error}")))?;
        Ok(card.map(|(card, driver)| Computer {
            card,
            driver,
            windows_11: Self::windows_build() >= FIRST_WINDOWS_11,
            notebook: Self::is_notebook(),
        }))
    }
}

impl ThisMachine {
    /// Com mais de uma placa NVIDIA vale a primeira: o driver é um só para todas.
    fn card() -> windows::core::Result<Option<(String, Version)>> {
        // SAFETY: chamadas COM sobre objetos que esta função acabou de receber.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(index) {
                index += 1;
                let description = adapter.GetDesc1()?;
                if description.VendorId != NVIDIA {
                    continue;
                }
                let version = Version::from_windows(adapter.CheckInterfaceSupport(&IDXGIDevice::IID)?);
                let name = String::from_utf16_lossy(&description.Description);
                return Ok(Some((without_brand(name.trim_end_matches('\0')).into(), version)));
            }
            Ok(None)
        }
    }

    fn windows_build() -> u32 {
        let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        // SAFETY: a estrutura é nossa e diz o próprio tamanho.
        let _ = unsafe { RtlGetVersion(&mut version) };
        version.dwBuildNumber
    }

    fn is_notebook() -> bool {
        // SAFETY: sem ponteiros.
        let role = unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) };
        role == PlatformRoleMobile || role == PlatformRoleSlate
    }
}

/// `NVIDIA GeForce RTX 5070` e `GeForce RTX 5070` são a mesma placa: a lista do site usa os dois jeitos.
pub(crate) fn without_brand(name: &str) -> &str {
    let name = name.trim();
    match name.split_at_checked(7) {
        Some((brand, rest)) if brand.eq_ignore_ascii_case("NVIDIA ") => rest.trim_start(),
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brand_is_left_out() {
        assert_eq!(without_brand(" nvidia GeForce RTX 5070 Ti "), "GeForce RTX 5070 Ti");
        assert_eq!(without_brand("GeForce GTX 1060"), "GeForce GTX 1060");
        assert_eq!(without_brand("ação"), "ação");
    }

    #[test]
    #[ignore = "precisa de placa NVIDIA"]
    fn the_card_and_driver_agree_with_nvidia_smi() {
        let output =
            std::process::Command::new("nvidia-smi").args(["--query-gpu=name,driver_version", "--format=csv,noheader"]).output().unwrap();
        let output = String::from_utf8(output.stdout).unwrap();
        let (name, version) = output.lines().next().unwrap().split_once(", ").unwrap();
        let computer = ThisMachine.look().unwrap().unwrap();
        println!("{computer:?}");
        assert_eq!(computer.card, without_brand(name));
        assert_eq!(computer.driver.to_string(), version.trim());
    }
}
