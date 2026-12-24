use std::{io, path::PathBuf};

use clap::Args;
use rewindeck_core::contract::{Error, SECOND, Tick};
use rewindeck_engine::{mp4, trim::trim};

#[derive(Args)]
pub struct Options {
    file: PathBuf,
    /// Começo do trecho, em segundos. O corte começa no quadro-chave em ou antes dele
    #[arg(long, value_parser = seconds)]
    from: Tick,
    /// Fim do trecho, em segundos
    #[arg(long, value_parser = seconds)]
    to: Tick,
    /// Arquivo novo. O original não muda
    #[arg(long)]
    out: PathBuf,
}

fn seconds(text: &str) -> Result<Tick, String> {
    let seconds = text.parse::<f64>().ok().filter(|seconds| (0.0..=1e6).contains(seconds));
    seconds.map(|seconds| (seconds * SECOND as f64).round() as Tick).ok_or_else(|| "precisa ser um número de segundos".into())
}

pub fn run(options: Options) -> Result<(), Error> {
    if options.out.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "o arquivo de saída já existe").into());
    }
    let path = trim(&options.file, &options.out, options.from, options.to, &mut || {})?;
    println!("{}: {} quadros", path.display(), mp4::inspect(&path)?.frames);
    Ok(())
}
