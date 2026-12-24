//! O gravador pela linha de comando, sobre o mesmo motor do aplicativo.
#![forbid(unsafe_code)]

mod capture;
mod check;
mod diagnose;
mod probe;
mod record;
mod replay;
#[cfg(any(windows, test))]
mod report;
mod sync_test;
mod trim;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rewindeck_core::contract::Error;

#[derive(Parser)]
#[command(name = "rewindeck-cli", version, about = "Grava a tela e confere gravações pela linha de comando")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Grava por alguns segundos num MP4
    Record(record::Options),
    /// Liga o replay e espera comandos
    Replay(replay::Options),
    /// Confere um MP4: caixas de topo e quantidade de quadros
    Check(check::Options),
    /// Corta um trecho sem recodificar
    Trim(trim::Options),
    /// Mostra o que este computador oferece para gravar
    Probe,
    /// Compara os dois métodos de captura do mesmo monitor
    Diagnose(diagnose::Options),
    /// Mede a distância entre um clarão e um bipe
    SyncTest(sync_test::Options),
}

fn main() -> ExitCode {
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_max_level(tracing_subscriber::filter::LevelFilter::WARN).init();
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("erro: {error}");
            // 2 separa "não dá aqui" de "deu errado".
            ExitCode::from(if matches!(error, Error::NotImplemented(_) | Error::OldWindows(_)) { 2 } else { 1 })
        }
    }
}

fn run(command: Command) -> Result<(), Error> {
    #[cfg(windows)]
    rewindeck_win::start()?;
    match command {
        Command::Record(options) => record::run(options),
        Command::Replay(options) => replay::run(options),
        Command::Check(options) => check::run(options),
        Command::Trim(options) => trim::run(options),
        Command::Probe => probe::run(),
        Command::Diagnose(options) => diagnose::run(options),
        Command::SyncTest(options) => sync_test::run(options),
    }
}
