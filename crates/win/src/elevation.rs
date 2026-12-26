//! Se o processo é de administrador, e como pedir para ser.

use std::path::Path;

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, Owned, PWSTR, w},
};

/// A identidade deste processo.
pub struct Identity {
    token: Owned<HANDLE>,
}

impl Identity {
    pub fn current() -> windows::core::Result<Self> {
        let mut token = HANDLE::default();
        // SAFETY: a saída é uma variável nossa, e `Owned` fecha o HANDLE uma vez.
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            Ok(Self { token: Owned::new(token) })
        }
    }

    pub fn is_elevated(&self) -> bool {
        let mut elevation = TOKEN_ELEVATION::default();
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        // SAFETY: a saída tem o tamanho informado e vive durante a chamada.
        let read = unsafe { GetTokenInformation(*self.token, TokenElevation, Some((&raw mut elevation).cast()), size, &mut 0) };
        read.is_ok() && elevation.TokenIsElevated != 0
    }

    /// O identificador da conta, como `S-1-5-21-…`.
    pub fn account(&self) -> windows::core::Result<String> {
        // Em `u64` para o endereço servir a uma struct com ponteiro.
        let mut buffer = [0_u64; 32];
        let mut text = PWSTR::null();
        // SAFETY: o SID aponta para dentro de `buffer`, vivo até o fim, e o texto é liberado uma vez, depois de copiado.
        unsafe {
            GetTokenInformation(*self.token, TokenUser, Some(buffer.as_mut_ptr().cast()), size_of_val(&buffer) as u32, &mut 0)?;
            ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
            let account = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            Ok(account?)
        }
    }
}

/// Se este processo é de administrador.
pub fn is_elevated() -> bool {
    Identity::current().is_ok_and(|identity| identity.is_elevated())
}

/// Abre `program` como administrador, com a confirmação do Windows. Só volta depois da resposta da pessoa.
pub fn run_as_admin(program: &Path, arguments: &str) -> Result<(), String> {
    let (program, arguments) = (HSTRING::from(program), HSTRING::from(arguments));
    // SAFETY: os textos vivem durante a chamada.
    let code = unsafe { ShellExecuteW(None, w!("runas"), &program, &arguments, None, SW_SHOWNORMAL) }.0 as isize;
    // Até 32 é código de erro, por herança do Windows de 16 bits.
    if code > 32 {
        return Ok(());
    }
    let error = windows::core::Error::from_thread();
    if error.code() == ERROR_CANCELLED.to_hresult() {
        return Err("O Windows não recebeu a sua confirmação.".into());
    }
    Err(format!("O Windows não abriu o Rewindeck como administrador (código {code})."))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_account_is_a_sid() {
        assert!(Identity::current().unwrap().account().unwrap().starts_with("S-1-5-"));
    }
}
