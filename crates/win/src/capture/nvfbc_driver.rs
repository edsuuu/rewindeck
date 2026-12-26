//! O NvFBC no driver da NVIDIA: se está ligado, e como ligar. Quem captura é `nvfbc_keylase`.

use std::mem;

use rewindeck_core::contract::{Error, NvFbcState};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{PCSTR, s, w},
};

use super::{affinity::blocks_nvfbc, nvfbc_keylase_abi::result_name};
use crate::capture_error;

/// `NVFBC_STATE_ENABLE`.
const ENABLE: u32 = 1;
/// `bIsCapturePossible`, o primeiro bit da resposta de `NvFBC_GetStatusEx`.
const CAPTURE_POSSIBLE: u32 = 1;

/// A `NvFBC64.dll` do sistema, solta quando ninguém mais a usa.
pub(super) struct Library(HMODULE);

// SAFETY: um HMODULE vale em qualquer thread do processo, e as funções da DLL não guardam estado por thread.
unsafe impl Send for Library {}

impl Library {
    pub fn load() -> Result<Self, Error> {
        // SAFETY: nome fixo, busca restrita à pasta do sistema.
        unsafe { LoadLibraryExW(w!("NvFBC64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map(Self).map_err(capture_error("NvFBC64.dll"))
    }

    pub fn symbol(&self, name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
        // SAFETY: a DLL está carregada enquanto `self` existe, e o nome é um literal terminado em zero.
        unsafe { GetProcAddress(self.0, name) }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: referência de LoadLibraryExW; o que veio dela já foi liberado.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

/// `NvFBCStatusEx`, revisão 1.
#[repr(C)]
#[derive(Default)]
struct StatusEx {
    version: u32,
    bits: u32,
    reserved: [u32; 6],
}

/// O interruptor do NvFBC no driver.
pub struct NvFbcDriver(Library);

impl NvFbcDriver {
    pub fn load() -> Result<Self, Error> {
        Library::load().map(Self)
    }

    /// Só pergunta, e não mexe em nada. `None`: este driver não respondeu.
    pub fn is_on(&self) -> Option<bool> {
        type Call = unsafe extern "system" fn(*mut StatusEx) -> i32;
        let address = self.0.symbol(s!("NvFBC_GetStatusEx"))?;
        // SAFETY: assinatura do SDK.
        let call: Call = unsafe { mem::transmute(address) };
        let mut status = StatusEx { version: size_of::<StatusEx>() as u32 | 1 << 16, ..Default::default() };
        // SAFETY: a struct tem o tamanho declarado em `version` e vive durante a chamada.
        let code = unsafe { call(&mut status) };
        (code == 0).then_some(status.bits & CAPTURE_POSSIBLE != 0)
    }

    /// Liga. **Reinicia a placa de vídeo**: a tela pisca, e jogos e programas que a usam podem fechar. Só como
    /// administrador, e só quando a pessoa pediu.
    pub fn turn_on(&self) -> Result<(), Error> {
        type Call = unsafe extern "system" fn(u32) -> i32;
        let address = self.0.symbol(s!("NvFBC_Enable")).ok_or_else(|| Error::Capture("NvFBC_Enable ausente".into()))?;
        // SAFETY: assinatura do SDK.
        let call: Call = unsafe { mem::transmute(address) };
        // SAFETY: sem ponteiros.
        match unsafe { call(ENABLE) } {
            0 => Ok(()),
            code => Err(Error::Capture(format!("NvFBC_Enable: {} ({code})", result_name(code)))),
        }
    }
}

/// Acompanha o que impede o NvFBC: o driver ou uma janela na tela.
#[derive(Default)]
pub struct NvFbcWatch {
    driver: Option<NvFbcDriver>,
}

impl NvFbcWatch {
    pub fn state(&mut self) -> NvFbcState {
        if self.driver.is_none() {
            self.driver = NvFbcDriver::load().ok();
        }
        match self.driver.as_ref().and_then(NvFbcDriver::is_on) {
            Some(false) => NvFbcState::Off,
            _ if blocks_nvfbc() => NvFbcState::Blocked,
            _ => NvFbcState::Ready,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_status_has_the_size_the_driver_expects() {
        assert_eq!(size_of::<StatusEx>(), 32);
    }

    /// Só a pergunta: nenhum teste liga nada, porque isso reinicia a placa.
    #[test]
    #[ignore = "requer placa NVIDIA"]
    fn the_driver_says_whether_nvfbc_is_on() {
        let driver = NvFbcDriver::load().unwrap();
        let started = std::time::Instant::now();
        let on = (0..100).map(|_| driver.is_on()).next_back().unwrap();
        println!("ligado: {on:?}, {:?} por pergunta", started.elapsed() / 100);
        assert!(on.is_some());
    }
}
