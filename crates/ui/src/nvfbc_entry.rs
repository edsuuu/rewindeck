//! O NvFBC nas telas de diagnóstico: como ele está, e a pergunta antes de ligá-lo no driver. Serve à sobreposição e à janela.

use rewindeck_core::contract::{CaptureStatus, Method, NvFbcState};

use crate::{kit::Kit, shell::Shell};

#[derive(Debug, Default)]
pub(crate) struct NvFbcEntry {
    asking: bool,
    refusal: Option<String>,
}

impl NvFbcEntry {
    pub fn is_asking(&self) -> bool {
        self.asking
    }

    pub fn ask(&mut self) {
        (self.asking, self.refusal) = (true, None);
    }

    /// Verdadeiro se havia uma pergunta aberta.
    pub fn cancel(&mut self) -> bool {
        std::mem::take(&mut self.asking)
    }

    /// A pessoa leu o que acontece e aceitou.
    pub fn confirm(&mut self, shell: &mut dyn Shell) {
        self.asking = false;
        self.refusal = shell.turn_on_nvfbc().err();
    }

    /// Por que não deu para ligar.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// O que acontece ao ligar. Um jogo aberto pode fechar, e isso não se descobre depois.
    pub fn warning(kit: &Kit) -> &'static str {
        kit.t(
            "A tela pisca e a placa de vídeo reinicia: feche os jogos antes. O Rewindeck abre de novo sozinho, mas os minutos guardados no Replay se perdem.",
            "The screen blinks and the graphics card restarts: close your games first. Rewindeck reopens by itself, but the minutes kept by Replay are lost.",
        )
    }

    pub fn state(kit: &Kit, capture: &CaptureStatus) -> &'static str {
        match capture.nvfbc {
            _ if capture.method == Some(Method::NvFbc) => kit.t("Em uso", "In use"),
            NvFbcState::Off => kit.t("Desligado no driver", "Off in the driver"),
            NvFbcState::Blocked => kit.t("Parado por janela protegida", "Stopped by a protected window"),
            NvFbcState::Unavailable if capture.method.is_some() => kit.t("Sem placa NVIDIA", "No NVIDIA card"),
            NvFbcState::Unavailable | NvFbcState::Ready => kit.t("Em espera", "Standing by"),
        }
    }
}
