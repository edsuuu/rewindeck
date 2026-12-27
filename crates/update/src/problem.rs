//! O que pode dar errado. Só o registro lê: sem atualização o programa segue igual, e a busca se repete sozinha.

use std::io;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Problem {
    #[error("rede: {0}")]
    Network(String),
    #[error("resposta inesperada do GitHub: {0}")]
    Answer(String),
    #[error("o arquivo baixado não é igual ao publicado e foi apagado")]
    Damaged,
    #[error("disco: {0}")]
    Disk(#[from] io::Error),
}
