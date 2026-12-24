use std::{
    env, io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use clap::{Args, value_parser};
use rewindeck_core::contract::{Config, Error, Event, Folders, Request};
use rewindeck_engine::{replay::clean, session::Engine};

use crate::record::{Input, count, describe};

#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    input: Input,
    /// Quanto do passado fica guardado, de 15 segundos a 30 minutos
    #[arg(long, default_value_t = 300, value_parser = value_parser!(u32).range(15..=1_800))]
    seconds: u32,
    /// Pasta dos trechos temporários. Sem a opção, a do sistema
    #[arg(long)]
    temporary: Option<PathBuf>,
    /// Pasta dos vídeos salvos. Sem a opção, a atual
    #[arg(long, default_value = ".")]
    videos: PathBuf,
}

/// Liga o replay em tempo real e obedece à entrada até ela fechar. Cada aviso é uma linha na saída.
///
/// Se o replay cair com uma gravação em curso, ela segue até alguém parar.
pub fn run(options: Options) -> Result<(), Error> {
    let Options { input, seconds, temporary, videos } = options;
    let temporary = temporary.unwrap_or_else(env::temp_dir);
    let config = Config {
        replay_seconds: seconds,
        folders: Folders { temporary: Some(temporary.clone()), videos: Some(videos.clone()) },
        ..Default::default()
    };
    let folder = videos.clone();
    let mut names = (1..).map(move |number: u32| folder.join(format!("Rewindeck {number}.mp4")));
    let new_path = move || names.by_ref().find(|path| !path.exists()).unwrap_or_default();
    let (mut engine, _) = input.engine(true, config, Box::new(new_path))?;
    clean(&temporary, &videos);

    engine.handle(Request::ReplayOn)?;
    let commands = commands();
    let mut result = Ok(());
    while engine.snapshot().replay.is_some() || engine.snapshot().recording.is_some() {
        match commands.try_recv().map(|command| request(&command)) {
            Ok(Some(Request::Quit)) | Err(TryRecvError::Disconnected) => break,
            Ok(Some(request)) => result = report(engine.handle(request)).and(result),
            Ok(None) => println!("comandos: salvar, gravar, parar, sair"),
            Err(TryRecvError::Empty) => {}
        }
        result = step(&mut engine).and(result);
    }
    if engine.snapshot().replay.is_none() {
        result = result.and(Err(io::Error::other("o replay desligou").into()));
    }
    result = report(engine.handle(Request::Quit)).and(result);
    // Os avisos do que terminou agora.
    result = step(&mut engine).and(result);
    println!("{}", count(&engine));
    result
}

/// Um erro não acaba com o que ainda está ligado: aparece na hora e decide só o código de saída.
fn report<T>(result: Result<T, Error>) -> Result<T, Error> {
    result.inspect_err(|error| println!("não deu certo: {error}"))
}

fn step(engine: &mut Engine) -> Result<(), Error> {
    for event in report(engine.step())? {
        if let Event::Notice(notice) = event
            && let Some(text) = describe(&notice)
        {
            println!("{text}");
        }
    }
    Ok(())
}

fn request(command: &str) -> Option<Request> {
    match command.trim() {
        "salvar" => Some(Request::SaveReplay),
        "gravar" => Some(Request::StartRecording),
        "parar" => Some(Request::StopRecording),
        "sair" => Some(Request::Quit),
        _ => None,
    }
}

/// Uma linha por comando. O canal fecha com a entrada.
fn commands() -> Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || io::stdin().lines().map_while(Result::ok).try_for_each(|line| sender.send(line)));
    receiver
}
