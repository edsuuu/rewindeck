//! O que pode dar errado, nas palavras que a pessoa vai ler.

use std::io;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Problem {
    /// Vale tentar de novo. O texto é só para o registro.
    #[error("Não deu para falar com o site da NVIDIA. Confira a internet e tente de novo.")]
    Network(String),
    /// O serviço não é documentado e pode mudar sem aviso. O texto é só para o registro.
    #[error("O site da NVIDIA respondeu de um jeito inesperado. Veja o driver na página oficial.")]
    Answer(String),
    #[error("A NVIDIA não lista a placa {0} na busca de drivers. Veja o driver na página oficial.")]
    UnknownCard(String),
    #[error("A NVIDIA não tem driver publicado para a placa {0} nesta versão do Windows.")]
    NoDriver(String),
    #[error("Não deu para ler a versão do driver instalado.")]
    Machine(String),
    #[error("O arquivo baixado veio com o tamanho errado e foi apagado. Tente de novo.")]
    WrongSize,
    #[error("O arquivo baixado não tem a assinatura da NVIDIA e foi apagado.")]
    Signature(String),
    #[error("{}", disk(.0))]
    Disk(#[from] io::Error),
    #[error("O Windows não abriu o instalador (código {0}).")]
    Launch(isize),
    #[error("Cancelado.")]
    Canceled,
}

fn disk(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull => "Falta espaço no disco para o driver.".into(),
        io::ErrorKind::NotFound => "O instalador baixado não está mais na pasta. Procure de novo.".into(),
        _ => format!("Não deu para usar o arquivo do driver no disco: {error}"),
    }
}
