//! Sonda de viabilidade do NvFBC: carrega `NvFBC64.dll` e pergunta ao driver se
//! ele libera a captura por NvFBC para este processo. Não grava nada.
//!
//! Cada responsabilidade é um tipo: [`ResultCode`] (um NVFBCRESULT com nome),
//! [`Nvfbc`] (a DLL do driver e suas chamadas) e [`Status`]/[`Probe`] (a resposta
//! de `GetStatusEx`, já decodificada).

use std::ffi::c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn GetLastError() -> u32;
}

/// Um código `NVFBCRESULT` do cabeçalho público do Capture SDK.
#[derive(Clone, Copy)]
struct ResultCode(i32);

impl ResultCode {
    fn name(self) -> &'static str {
        match self.0 {
            0 => "NVFBC_SUCCESS",
            -1 => "NVFBC_ERROR_GENERIC",
            -2 => "NVFBC_ERROR_INVALID_PARAM",
            -3 => "NVFBC_ERROR_INVALIDATED_SESSION",
            -4 => "NVFBC_ERROR_PROTECTED_CONTENT",
            -5 => "NVFBC_ERROR_DRIVER_FAILURE",
            -6 => "NVFBC_ERROR_CUDA_FAILURE",
            -7 => "NVFBC_ERROR_UNSUPPORTED",
            -8 => "NVFBC_ERROR_HW_ENC_FAILURE",
            -9 => "NVFBC_ERROR_INCOMPATIBLE_DRIVER",
            -10 => "NVFBC_ERROR_UNSUPPORTED_PLATFORM",
            -11 => "NVFBC_ERROR_OUT_OF_MEMORY",
            -12 => "NVFBC_ERROR_INVALID_PTR",
            -13 => "NVFBC_ERROR_INCOMPATIBLE_VERSION",
            -14 => "NVFBC_ERROR_OPT_CAPTURE_FAILURE",
            -15 => "NVFBC_ERROR_INSUFFICIENT_PRIVILEGES",
            -16 => "NVFBC_ERROR_INVALID_CALL",
            -17 => "NVFBC_ERROR_SYSTEM_ERROR",
            -18 => "NVFBC_ERROR_INVALID_TARGET",
            -19 => "NVFBC_ERROR_NVAPI_FAILURE",
            -20 => "NVFBC_ERROR_DYNAMIC_DISABLE",
            -21 => "NVFBC_ERROR_IPC_FAILURE",
            -22 => "NVFBC_ERROR_CURSOR_CAPTURE_FAILURE",
            _ => "código desconhecido",
        }
    }
}

impl std::fmt::Display for ResultCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.name(), self.0)
    }
}

/// A `NvFBC64.dll` do driver, com as três chamadas que a sondagem usa.
struct Nvfbc {
    module: *mut c_void,
}

impl Nvfbc {
    /// Carrega a DLL de onde o Windows a encontrar. `Err` traz o `GetLastError`.
    fn load() -> Result<Self, u32> {
        let name: Vec<u16> = "NvFBC64.dll\0".encode_utf16().collect();
        // SAFETY: nome fixo terminado em zero.
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module.is_null() {
            // SAFETY: sem argumentos.
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self { module })
        }
    }

    /// Resolve um símbolo exportado. `name` precisa terminar em zero.
    fn symbol(&self, name: &[u8]) -> Option<*const c_void> {
        // SAFETY: `name` termina em zero (todos os chamadores passam literais `\0`).
        let address = unsafe { GetProcAddress(self.module, name.as_ptr()) };
        (!address.is_null()).then_some(address)
    }

    /// `NvFBC_GetSDKVersion`: a geração do NvFBC que este driver implementa.
    fn sdk_version(&self) -> Option<(ResultCode, u32)> {
        type Call = unsafe extern "system" fn(*mut u32) -> i32;
        let address = self.symbol(b"NvFBC_GetSDKVersion\0")?;
        // SAFETY: assinatura do cabeçalho; o ponteiro é de uma variável local.
        let call: Call = unsafe { std::mem::transmute(address) };
        let mut version = 0u32;
        let code = unsafe { call(&mut version) };
        Some((ResultCode(code), version))
    }

    /// `NvFBC_Enable(NVFBC_STATE_ENABLE)`: em muitas placas só a NVIDIA tem privilégio.
    fn enable(&self) -> Option<ResultCode> {
        type Call = unsafe extern "system" fn(u32) -> i32;
        let address = self.symbol(b"NvFBC_Enable\0")?;
        // SAFETY: assinatura do cabeçalho. NVFBC_STATE_ENABLE = 1.
        let call: Call = unsafe { std::mem::transmute(address) };
        let code = unsafe { call(1) };
        Some(ResultCode(code))
    }

    /// `NvFBC_GetStatusEx`: a resposta que importa. Sem o cabeçalho, a versão da
    /// struct é `sizeof | (ver << 16)`; montamos a struct como um bloco de `u32` e
    /// varremos tamanho e número de versão até o driver aceitar um — aí os bits de
    /// saída (segunda palavra) valem.
    fn status(&self) -> Probe {
        type Call = unsafe extern "system" fn(*mut u32) -> i32;
        let Some(address) = self.symbol(b"NvFBC_GetStatusEx\0") else {
            return Probe::Missing;
        };
        // SAFETY: assinatura do cabeçalho.
        let call: Call = unsafe { std::mem::transmute(address) };
        for version in 1..=4u32 {
            for words in 8..=320usize {
                let mut buffer = vec![0u32; words];
                buffer[0] = (words as u32 * 4) | (version << 16);
                // SAFETY: o buffer tem `words` palavras; o driver escreve dentro dele.
                let code = unsafe { call(buffer.as_mut_ptr()) };
                if code == 0 {
                    return Probe::Accepted(Status { version, bytes: words * 4, bits: buffer[1] });
                }
            }
        }
        Probe::Refused
    }
}

/// O que `NvFBC_GetStatusEx` respondeu.
enum Probe {
    /// O símbolo não existe nesta DLL.
    Missing,
    /// Nenhuma versão/tamanho varrido foi aceito.
    Refused,
    /// Aceito; os bits de saída estão decodificados em [`Status`].
    Accepted(Status),
}

/// O status do NvFBC, já decodificado dos bits de `GetStatusEx`.
struct Status {
    version: u32,
    bytes: usize,
    bits: u32,
}

impl Status {
    fn bit(&self, n: u32) -> bool {
        (self.bits >> n) & 1 == 1
    }

    fn capture_possible(&self) -> bool {
        self.bit(0)
    }
    fn currently_capturing(&self) -> bool {
        self.bit(1)
    }
    fn can_create_now(&self) -> bool {
        self.bit(2)
    }
    fn multi_head(&self) -> bool {
        self.bit(3)
    }
    fn configurable_diff_map(&self) -> bool {
        self.bit(4)
    }
}

fn main() {
    let nvfbc = match Nvfbc::load() {
        Ok(nvfbc) => nvfbc,
        Err(error) => {
            println!("NvFBC64.dll não carregou (GetLastError = {error}).");
            println!("Sem a DLL do driver não há o que sondar. Veredito: NvFBC indisponível.");
            std::process::exit(2);
        }
    };
    println!("NvFBC64.dll carregada.\n");

    match nvfbc.sdk_version() {
        Some((code, version)) => println!("NvFBC_GetSDKVersion -> {code}; versão = {version}"),
        None => println!("NvFBC_GetSDKVersion ausente."),
    }

    // Ligar reinicia a placa de vídeo: a tela pisca, e jogos e programas podem fechar.
    if std::env::args().any(|argument| argument == "--ligar") {
        match nvfbc.enable() {
            Some(code) => println!("NvFBC_Enable(ENABLE) -> {code}"),
            None => println!("NvFBC_Enable ausente."),
        }
    } else {
        println!("NvFBC_Enable não foi chamado: --ligar o chama, e isso reinicia a placa de vídeo.");
    }

    match nvfbc.status() {
        Probe::Missing => println!("NvFBC_GetStatusEx ausente."),
        Probe::Refused => {
            println!("\nNvFBC_GetStatusEx recusou todas as versões varridas (1..=4, 8..=320 palavras).");
            println!("Provável trava de versão/ABI ou de privilégio no driver.");
        }
        Probe::Accepted(status) => {
            println!("\nNvFBC_GetStatusEx aceito (versão nº {}, {} bytes):", status.version, status.bytes);
            println!("  bIsCapturePossible           = {}", status.capture_possible());
            println!("  bCurrentlyCapturing          = {}", status.currently_capturing());
            println!("  bCanCreateNow                = {}", status.can_create_now());
            println!("  bSupportMultiHead            = {}", status.multi_head());
            println!("  bSupportConfigurableDiffMap  = {}", status.configurable_diff_map());
            println!("\n== VEREDITO ==");
            if status.capture_possible() && status.can_create_now() {
                println!("O driver PERMITE NvFBC para este processo. Dá para implementar a captura por NvFBC.");
            } else if status.capture_possible() {
                println!("NvFBC é possível, mas não agora (bCanCreateNow = false): algo está capturando ou falta privilégio.");
            } else {
                println!("O driver NÃO permite NvFBC para este processo (bIsCapturePossible = false).");
                println!("É o comportamento esperado em GeForce fora dos binários assinados da NVIDIA.");
            }
        }
    }
}
