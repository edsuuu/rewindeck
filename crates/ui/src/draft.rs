//! O que a pessoa mudou nos ajustes e o motor ainda não devolveu.

use rewindeck_core::contract::{Config, Request, Snapshot};

/// O `Config` de antes e o pedido.
#[derive(Debug, Default)]
pub(crate) struct Draft(Option<(Config, Config)>);

impl Draft {
    /// Os ajustes em vigor, contando o que ainda está a caminho.
    pub fn current(&mut self, snapshot: &Snapshot) -> Config {
        if self.0.as_ref().is_some_and(|(base, _)| *base != snapshot.config) {
            self.0 = None;
        }
        self.0.as_ref().map_or(&snapshot.config, |(_, wanted)| wanted).clone()
    }

    /// Guarda o que a tela mudou e devolve os pedidos.
    pub fn settle(&mut self, snapshot: &Snapshot, before: &Config, wanted: Config) -> Vec<Request> {
        if wanted == *before {
            return Vec::new();
        }
        let requests = changes(before, &wanted);
        self.0 = Some((snapshot.config.clone(), wanted));
        requests
    }
}

/// Cada mudança pelo pedido próprio dela, para o motor não reabrir o que não mudou.
fn changes(before: &Config, wanted: &Config) -> Vec<Request> {
    let mut requests = Vec::new();
    let mut rest = before.clone();
    if wanted.audio.microphone != before.audio.microphone {
        rest.audio.microphone = wanted.audio.microphone;
        requests.push(Request::Mic(wanted.audio.microphone));
    }
    if wanted.capture.choice != before.capture.choice {
        rest.capture.choice = wanted.capture.choice;
        requests.push(Request::SwitchMethod(wanted.capture.choice));
    }
    if rest != *wanted {
        requests.push(Request::Apply(Box::new(wanted.clone())));
    }
    requests
}
