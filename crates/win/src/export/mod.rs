//! Exporta um trecho de um vídeo nosso para um arquivo novo, que começa e acaba no quadro pedido. O original só é lido.
//!
//! ```text
//! Excerpt ─ copia como está ─────────────────────────────────────────→ arquivo
//!    └──── Footage (Decoder → Framing) → codificador → Rewrite (som copiado) → arquivo
//! ```

mod decoder;
pub mod filmstrip;
mod footage;
mod framing;
mod layout;
mod scale;
mod transcoder;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use rewindeck_core::contract::{Error, Tick};
use rewindeck_engine::excerpt::Excerpt;
use windows::Win32::System::{
    Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_BELOW_NORMAL},
    WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
};

use self::{layout::Layout, transcoder::Transcoder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Original,
    /// 9:16, para celular. Vídeo que já é mais alto que largo sai como está.
    Vertical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Export {
    pub source: PathBuf,
    /// Ganha número se já existe.
    pub wanted: PathBuf,
    /// O primeiro quadro é o que está na tela em `from`; o último, o que está logo antes de `to`.
    pub from: Tick,
    pub to: Tick,
    pub sound: bool,
    pub shape: Shape,
    /// Qual pedaço da imagem fica no vertical: 0,0 é a esquerda, 0,5 o centro e 1,0 a direita.
    pub focus: f32,
}

impl Export {
    /// Só volta quando o arquivo está pronto, e devolve o caminho dele. Não use na thread da janela.
    ///
    /// `progress` recebe quanto já foi, de 0 a 1, e chega a 1 só com o arquivo pronto. Se ela devolve `false`, a exportação para com
    /// `Error::Cancelled`. Cancelar ou falhar não deixa arquivo para trás.
    ///
    /// Sem mudança na imagem e com um quadro-chave no começo, tudo é copiado sem recodificar, no codec do original. Nos outros casos
    /// a imagem sai em H.264.
    pub fn run(&self, progress: &mut dyn FnMut(f32) -> bool) -> Result<PathBuf, Error> {
        let _turn = LowPriority::enter();
        let mut step = |done: f32| if progress(done) { Ok(()) } else { Err(Error::Cancelled) };
        step(0.0)?;
        let excerpt = Excerpt::open(&self.source, self.from, self.to, self.sound)?;
        let layout = Layout::new(excerpt.size(), self.shape, self.focus);
        let path = if excerpt.starts_on_key() && !layout.crops(excerpt.size()) {
            excerpt.copy(&self.wanted, &mut step)?
        } else {
            start_com();
            Transcoder::new(&excerpt, layout).run(&self.wanted, &mut step)?
        };
        progress(1.0);
        Ok(path)
    }
}

fn start_com() {
    // SAFETY: sem ponteiros. Falha se a thread já escolheu outro modelo de COM, que também serve. Não é desfeito, como em
    // `crate::start`: o Media Foundation continua com threads dele depois daqui.
    if let Err(error) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        tracing::debug!("COM: {error}");
    }
}

/// Enquanto vive, esta thread cede a vez às da gravação.
struct LowPriority(THREAD_PRIORITY);

impl LowPriority {
    fn enter() -> Self {
        // SAFETY: o identificador é o da própria thread e não precisa ser fechado.
        let before = THREAD_PRIORITY(unsafe { GetThreadPriority(GetCurrentThread()) });
        Self::set(THREAD_PRIORITY_BELOW_NORMAL);
        Self(before)
    }

    fn set(priority: THREAD_PRIORITY) {
        // SAFETY: como em `enter`.
        if let Err(error) = unsafe { SetThreadPriority(GetCurrentThread(), priority) } {
            tracing::warn!("SetThreadPriority: {error}");
        }
    }
}

impl Drop for LowPriority {
    fn drop(&mut self) {
        Self::set(self.0);
    }
}
