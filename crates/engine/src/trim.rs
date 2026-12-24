//! Corte sem recodificar: arquivo novo, original intacto.

use std::path::{Path, PathBuf};

use rewindeck_core::contract::{Error, Tick};

use crate::excerpt::Excerpt;

/// Do quadro-chave em ou antes de `from` até o quadro que está na tela logo antes de `to`. Devolve o arquivo novo, com número se
/// `wanted` já existe. `pause` é chamada antes de cada bloco copiado.
pub fn trim(source: &Path, wanted: &Path, from: Tick, to: Tick, pause: &mut dyn FnMut()) -> Result<PathBuf, Error> {
    Excerpt::open(source, from, to, true)?.copy(wanted, &mut |_| {
        pause();
        Ok(())
    })
}
