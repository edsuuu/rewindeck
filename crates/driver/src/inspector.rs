//! Comparar o que está instalado com o que a NVIDIA publicou.

use crate::{
    catalog::Catalog,
    http::Net,
    machine::Machine,
    problem::Problem,
    state::{Installed, Offer},
    version::Version,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Finding {
    NoCard,
    Current { installed: Installed, offer: Offer },
    Newer { installed: Installed, offer: Offer },
}

/// Só consulta: não muda nada no computador.
pub(crate) struct Inspector {
    pub net: Box<dyn Net>,
    pub machine: Box<dyn Machine>,
}

impl Inspector {
    pub fn inspect(&self) -> Result<Finding, Problem> {
        let Some(computer) = self.machine.look()? else { return Ok(Finding::NoCard) };
        let offer = Catalog::new(&*self.net).latest(&computer)?;
        let is_newer = offer.version > computer.driver;
        let installed = Installed { version: Version::to_string(&computer.driver), card: computer.card };
        Ok(if is_newer { Finding::Newer { installed, offer } } else { Finding::Current { installed, offer } })
    }
}
