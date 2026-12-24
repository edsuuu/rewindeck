use std::path::PathBuf;

use clap::Args;
use rewindeck_core::contract::Error;
use rewindeck_engine::{mp4, recording};

#[derive(Args)]
pub struct Options {
    file: PathBuf,
    /// Falha se a quantidade de quadros for outra
    #[arg(long)]
    frames: Option<u64>,
    /// Termina um arquivo que ficou pela metade
    #[arg(long)]
    repair: bool,
}

pub fn run(options: Options) -> Result<(), Error> {
    if options.repair {
        let repaired = recording::repair(&options.file)?;
        println!("{}", if repaired { "consertado: a gravação interrompida agora é um MP4 comum" } else { "o arquivo já estava inteiro" });
    }
    let summary = mp4::inspect(&options.file)?;
    let boxes: Vec<_> = summary.boxes.iter().map(|(name, size)| format!("{name} {size}")).collect();
    println!("caixas: {}", boxes.join(", "));
    println!("quadros: {}", summary.frames);
    match options.frames {
        Some(wanted) if wanted != summary.frames => Err(Error::InvalidFile(format!("esperava {wanted} quadros e tem {}", summary.frames))),
        _ => Ok(()),
    }
}
