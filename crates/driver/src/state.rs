//! O que a tela enxerga.

use crate::version::Version;

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    /// Nome da placa sem a marca, como `GeForce RTX 5070 Ti`.
    pub card: String,
    /// Como a NVIDIA escreve: `621.47`.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// Pronta para mostrar, como `1 de dezembro de 2026`.
    pub date: String,
    /// Aproximado: o site só diz algo como "1.04 GB". O tamanho exato aparece no `total` do download.
    pub bytes: Option<u64>,
    /// Texto puro, sem HTML.
    pub notes: String,
    /// Página oficial desta versão, para abrir no navegador.
    pub page: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Idle,
    Checking,
    /// Sem placa NVIDIA.
    Unsupported,
    UpToDate {
        installed: Installed,
        release: Release,
    },
    Available {
        installed: Installed,
        release: Release,
    },
    /// Até o site responder, `total` é o tamanho aproximado, ou zero se nem isso se sabe.
    Downloading {
        release: Release,
        received: u64,
        total: u64,
    },
    Verifying {
        release: Release,
    },
    /// Baixado e com a assinatura conferida.
    Ready {
        release: Release,
    },
    /// Pedido de permissão do Windows na tela ou instalador oficial aberto. Sai daqui com um novo `check()`,
    /// ou quando a busca automática vê o driver novo instalado.
    Installing {
        release: Release,
    },
    Failed {
        reason: String,
        /// Página oficial, para abrir no navegador.
        page: String,
    },
}

/// A versão publicada e o que a tela não precisa saber dela.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Offer {
    pub version: Version,
    pub url: String,
    pub release: Release,
}
