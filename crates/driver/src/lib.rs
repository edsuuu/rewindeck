//! O driver NVIDIA: qual está instalado, qual é o mais novo, baixar e abrir o instalador oficial. Sem tela nenhuma.
#![cfg(windows)]

mod address;
mod board;
mod catalog;
mod center;
mod download;
#[cfg(test)]
mod fake;
mod http;
mod inspector;
mod launcher;
mod machine;
mod news;
mod notes;
mod problem;
mod shelf;
mod signature;
mod state;
mod version;
mod watcher;
mod worker;

pub use center::DriverCenter;
pub use state::{Installed, Release, State};
