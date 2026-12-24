//! Abrir o instalador oficial.

use std::path::Path;

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, GetLastError},
        System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        UI::{
            Shell::{SE_ERR_ACCESSDENIED, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::problem::Problem;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Launch {
    Opened,
    /// A pessoa disse não ao pedido de permissão do Windows.
    Refused,
}

/// Quem abre programas, para os testes não abrirem nenhum.
pub(crate) trait Launcher: Send + Sync {
    /// Só volta depois da resposta da pessoa ao Windows.
    fn launch(&self, installer: &Path) -> Result<Launch, Problem>;
}

pub(crate) struct ShellLauncher;

impl Launcher for ShellLauncher {
    fn launch(&self, installer: &Path) -> Result<Launch, Problem> {
        let installer = HSTRING::from(installer);
        // SAFETY: os textos vivem durante a chamada, e o COM só é encerrado se foi esta função que o iniciou nesta thread.
        let (code, error) = unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            // Sem argumentos: o instalador aparece e pergunta tudo à pessoa.
            let code = ShellExecuteW(None, w!("runas"), &installer, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize;
            let error = GetLastError();
            if com.is_ok() {
                CoUninitialize();
            }
            (code, error)
        };
        // Até 32 é código de erro, por herança do Windows de 16 bits.
        match code {
            33.. => Ok(Launch::Opened),
            _ if error == ERROR_CANCELLED || code == SE_ERR_ACCESSDENIED as isize => Ok(Launch::Refused),
            _ => Err(Problem::Launch(code)),
        }
    }
}
