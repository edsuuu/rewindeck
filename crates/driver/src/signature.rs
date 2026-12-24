//! Quem assinou um arquivo.

use std::{ffi::c_void, fs::File, os::windows::io::AsRawHandle, path::Path};

use windows::{
    Win32::{
        Foundation::{
            CERT_E_REVOCATION_FAILURE, CRYPT_E_NO_REVOCATION_CHECK, CRYPT_E_REVOCATION_OFFLINE, HANDLE, HWND, INVALID_HANDLE_VALUE,
        },
        Security::{
            Cryptography::{CERT_CONTEXT, CERT_NAME_ATTR_TYPE, CertGetNameStringW, szOID_ORGANIZATION_NAME},
            WinTrust::{
                WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
                WTD_DISABLE_MD2_MD4, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
                WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
                WTHelperProvDataFromStateData, WinVerifyTrust,
            },
        },
    },
    core::{HRESULT, HSTRING, PCWSTR},
};

use crate::problem::Problem;

const SIGNER: &str = "NVIDIA Corporation";

/// A conferência da assinatura, para os testes escolherem o resultado.
pub(crate) trait Seal: Send + Sync {
    /// `file` é o mesmo arquivo de `path`, aberto por quem chama para ninguém trocá-lo no meio.
    fn check(&self, path: &Path, file: &File) -> Result<(), Problem>;
}

/// Só aceita assinatura dentro do próprio arquivo, válida para o Windows e feita pela NVIDIA.
pub(crate) struct NvidiaSeal;

impl Seal for NvidiaSeal {
    fn check(&self, path: &Path, file: &File) -> Result<(), Problem> {
        let mut verdict = Verdict::ask(path, file, true);
        // Sem a lista de certificados cancelados à mão, a assinatura ainda vale: sem internet também se instala.
        if matches!(verdict.code, CERT_E_REVOCATION_FAILURE | CRYPT_E_REVOCATION_OFFLINE | CRYPT_E_NO_REVOCATION_CHECK) {
            tracing::warn!("não deu para saber se o certificado foi cancelado (0x{:08X})", verdict.code.0);
            verdict = Verdict::ask(path, file, false);
        }
        if verdict.code.is_err() {
            return Err(Problem::Signature(format!("WinVerifyTrust: 0x{:08X}", verdict.code.0)));
        }
        match verdict.signer {
            Some(signer) if signer == SIGNER => Ok(()),
            signer => Err(Problem::Signature(format!("assinado por {signer:?}"))),
        }
    }
}

struct Verdict {
    code: HRESULT,
    /// Organização no certificado de quem assinou. Só vale se `code` for de sucesso.
    signer: Option<String>,
}

impl Verdict {
    fn ask(path: &Path, file: &File, revocation: bool) -> Self {
        let path = HSTRING::from(path);
        let mut subject = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(path.as_ptr()),
            hFile: HANDLE(file.as_raw_handle()),
            ..Default::default()
        };
        let (checks, provider) = if revocation {
            (WTD_REVOKE_WHOLECHAIN, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT)
        } else {
            (WTD_REVOKE_NONE, WTD_REVOCATION_CHECK_NONE)
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: checks,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut subject },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: provider | WTD_DISABLE_MD2_MD4,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // Ninguém na frente da tela: o Windows não pode perguntar nada.
        let nobody = HWND(INVALID_HANDLE_VALUE.0);
        // SAFETY: as estruturas são nossas, dizem o próprio tamanho e vivem até o fim da função, como o nome e o arquivo.
        // O estado que a primeira chamada cria é lido antes da segunda, que o fecha uma vez.
        unsafe {
            let data: *mut WINTRUST_DATA = &mut data;
            let code = HRESULT(WinVerifyTrust(nobody, &mut action, data.cast::<c_void>()));
            let signer = Self::signer((*data).hWVTStateData);
            (*data).dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(nobody, &mut action, data.cast::<c_void>());
            Self { code, signer }
        }
    }

    /// # Safety
    /// `state` tem de ser nulo ou o estado ainda aberto de um `WinVerifyTrust`.
    unsafe fn signer(state: HANDLE) -> Option<String> {
        if state.is_invalid() {
            return None;
        }
        // SAFETY: o estado está aberto, e cada ponteiro que sai dele é conferido antes de usado. A primeira
        // posição da corrente é o certificado de quem assinou.
        unsafe {
            let provider = WTHelperProvDataFromStateData(state);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0).as_ref()?;
            if signer.csCertChain == 0 {
                return None;
            }
            organization(signer.pasCertChain.as_ref()?.pCert.as_ref()?)
        }
    }
}

fn organization(certificate: &CERT_CONTEXT) -> Option<String> {
    let mut name = [0_u16; 256];
    let field = szOID_ORGANIZATION_NAME.0.cast::<c_void>();
    // SAFETY: o certificado está vivo, o campo é um texto fixo e o Windows escreve no máximo o tamanho de `name`.
    let length = unsafe { CertGetNameStringW(certificate, CERT_NAME_ATTR_TYPE, 0, Some(field), Some(&mut name)) };
    // O tamanho conta o zero do fim: 1 é nome vazio.
    let name = name.get(..(length as usize).checked_sub(1)?)?;
    (!name.is_empty()).then(|| String::from_utf16_lossy(name))
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    fn check(path: &Path) -> Result<(), Problem> {
        NvidiaSeal.check(path, &File::open(path).unwrap())
    }

    fn system32(name: &str) -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join(name)
    }

    #[test]
    fn an_unsigned_file_is_refused() {
        assert!(matches!(check(&std::env::current_exe().unwrap()), Err(Problem::Signature(_))));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.exe");
        fs::write(&path, b"isto nem programa e").unwrap();
        assert!(matches!(check(&path), Err(Problem::Signature(_))));
        fs::write(&path, b"").unwrap();
        assert!(matches!(check(&path), Err(Problem::Signature(_))));
    }

    #[test]
    #[ignore = "precisa do driver NVIDIA instalado"]
    fn a_file_signed_by_nvidia_is_accepted_until_a_byte_changes() {
        let original = system32("nvidia-smi.exe");
        check(&original).unwrap();

        // É com este nome que o arquivo baixado é conferido.
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("nvidia-621.47.exe.partial");
        let mut bytes = fs::read(&original).unwrap();
        fs::write(&copy, &bytes).unwrap();
        check(&copy).unwrap();

        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        fs::write(&copy, &bytes).unwrap();
        let error = check(&copy).unwrap_err();
        println!("{error:?}");
        assert!(matches!(error, Problem::Signature(_)));
    }

    #[test]
    #[ignore = "precisa do Edge instalado"]
    fn another_company_and_a_catalog_signature_are_refused() {
        let edge = PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap()).join(r"Microsoft\Edge\Application\msedge.exe");
        let error = check(&edge).unwrap_err();
        println!("{error:?}");
        assert!(matches!(&error, Problem::Signature(why) if why.contains("Microsoft Corporation")));
        // O Bloco de Notas não traz a assinatura dentro dele: ela fica num catálogo do Windows.
        assert!(matches!(check(&system32("notepad.exe")), Err(Problem::Signature(_))));
    }
}
