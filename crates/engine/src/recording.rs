//! Gravação manual: o arquivo, a trava que diz que ele está em uso e o conserto do que ficou pela metade.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use rewindeck_core::contract::{Error, Packet, Tick};

use crate::{
    mp4::{SoundTrack, Writer},
    sources::{CodecConfig, Output},
};

/// O que o arquivo precisa saber antes do primeiro pacote.
pub(crate) struct Start {
    pub path: PathBuf,
    pub video: CodecConfig,
    pub fps: u32,
    pub sound: Vec<SoundTrack>,
    pub at: Tick,
}

pub(crate) struct Recording {
    path: PathBuf,
    writer: Writer,
}

impl Recording {
    pub fn create(start: Start, output: Box<dyn Output>) -> Result<Self, Error> {
        let Start { path, video, fps, sound, at } = start;
        Ok(Self { path, writer: Writer::new(output, &video, fps, &sound, at)? })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn push(&mut self, packet: &Packet) -> Result<(), Error> {
        self.writer.push(packet)
    }

    pub fn finish(&mut self, end: Tick) -> Result<(), Error> {
        self.writer.finish(end)
    }

    /// Depois de uma escrita que falhou: solta o arquivo, tira o pedaço escrito pela metade e termina com o que já estava no disco.
    /// Se nem isso couber, ele continua um fragmentado válido, e a próxima abertura tenta de novo.
    pub fn rescue(self) -> Result<(), Error> {
        let Self { path, writer } = self;
        let length = writer.length();
        drop(writer);
        OpenOptions::new().write(true).open(&path)?.set_len(length)?;
        repair(&path).map(drop)
    }
}

/// Cria o arquivo já com a trava, que fica presa até ele ser fechado. Nunca escreve por cima do que existe.
pub fn create(path: &Path) -> io::Result<Box<dyn Output>> {
    let file = File::create_new(path)?;
    match file.lock() {
        // Pasta de rede pode não ter trava. Sem ela ninguém conserta o arquivo por engano, porque o conserto também não consegue a dele.
        Err(error) if error.kind() == io::ErrorKind::Unsupported => tracing::warn!("esta pasta não permite travar arquivos"),
        result => result?,
    }
    Ok(Box::new(file))
}

/// Termina uma gravação que o processo morto deixou pela metade. Devolve `false` se o arquivo já estava inteiro.
///
/// A trava vem antes de qualquer leitura: enquanto alguém grava, o arquivo não é tocado e a resposta é `Error::InUse`.
pub fn repair(path: &Path) -> Result<bool, Error> {
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => Error::InUse,
        TryLockError::Error(error) => error.into(),
    })?;
    let result = finish_interrupted(file.try_clone()?);
    // Se houve conserto, o `Writer` já soltou a trava, que é a mesma nos dois. Soltar de novo é erro no Windows, e não muda o resultado.
    let _ = file.unlock();
    result
}

fn finish_interrupted(file: File) -> Result<bool, Error> {
    let Some(mut writer) = Writer::resume(file)? else { return Ok(false) };
    writer.seal()?;
    Ok(true)
}
