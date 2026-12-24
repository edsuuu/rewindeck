//! Opções de captura que valem para mais de um comando.

use clap::Args;
use rewindeck_core::{
    black::Limits,
    contract::{Error, Method, Tick},
};

#[derive(Args)]
pub struct CaptureOptions {
    /// Monitor, pelo nome que o `probe` mostra. Sem a opção, o principal
    #[arg(long)]
    pub monitor: Option<String>,
    /// Luminância até a qual um bloco da imagem conta como preto
    #[arg(long, default_value_t = Limits::default().black_max)]
    black_max: u8,
    /// Luminância a partir da qual o outro método prova que havia imagem
    #[arg(long, default_value_t = Limits::default().lit_min)]
    lit_min: u8,
}

impl CaptureOptions {
    pub fn limits(&self, probe_every: Tick) -> Result<Limits, Error> {
        if self.black_max >= self.lit_min {
            return Err(Error::Capture("--black-max precisa ser menor que --lit-min".into()));
        }
        Ok(Limits { black_max: self.black_max, lit_min: self.lit_min, probe_every })
    }
}

pub fn method_name(method: Method) -> &'static str {
    match method {
        Method::Wgc => "Windows Graphics Capture",
        Method::Dda => "Desktop Duplication",
        Method::NvFbc => "NVIDIA Framebuffer Capture",
    }
}
