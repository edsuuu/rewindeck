//! Versão nova do próprio Rewindeck: procurar nas releases do GitHub, baixar e conferir. Sem tela nenhuma, e igual no Windows
//! e no Linux: o que muda é só o arquivo que serve a cada um.
#![forbid(unsafe_code)]

mod folder;
mod net;
mod problem;
mod release;
mod updater;
mod version;

pub use net::Curl;
pub use release::page;
pub use updater::{State, Updater};
pub use version::Version;
