//! Abrir como administrador sem perguntar nada: a tarefa que o instalador cria, e os recados que ele e a janela dão ao programa.

use std::{
    env,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use clap::Subcommand;
use rewindeck_ui::{Outcome, Startup};
use rewindeck_win::{
    capture::nvfbc_driver::NvFbcDriver,
    elevation::{is_elevated, run_as_admin},
    instance::Doorbell,
    startup::{FROM_TASK, LogonTask, Registered},
};

use crate::{DOORBELL, NAME, only_instance, places::Places};

/// Quanto o programa aberto pela tarefa tem para aparecer.
const OPENING: Duration = Duration::from_secs(15);
/// Quanto a gravação em curso tem para terminar antes de a placa reiniciar.
const CLOSING: Duration = Duration::from_secs(60);
/// Quanto a placa leva para voltar depois de reiniciada.
const RESTARTING: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(100);

/// O que o programa faz e sai, sem abrir janela.
#[derive(Subcommand, Clone, Copy, PartialEq, Eq)]
pub enum Errand {
    /// Cria a tarefa que abre o programa. Quem chama é o instalador
    #[command(hide = true)]
    StartupInstall,
    /// Apaga a tarefa. Quem chama é o desinstalador
    #[command(hide = true)]
    StartupRemove,
    /// Liga o NvFBC no driver, o que reinicia a placa de vídeo, e abre o programa de novo
    #[command(hide = true)]
    NvfbcOn,
}

impl Errand {
    /// O instalador mostra o erro dele. Os outros não têm quem mostre.
    pub fn is_silent(self) -> bool {
        self != Self::NvfbcOn
    }

    pub fn run(self) -> Result<(), String> {
        match self {
            Self::StartupInstall => AdminStartup::new()?.install(),
            Self::StartupRemove => AdminStartup::new()?.remove(),
            Self::NvfbcOn => turn_on_nvfbc(),
        }
    }
}

/// A tarefa do Windows que abre esta cópia do programa.
pub struct AdminStartup {
    task: LogonTask,
    program: PathBuf,
    /// O que a tarefa dizia na última leitura.
    on: Option<bool>,
}

impl AdminStartup {
    pub fn new() -> Result<Self, String> {
        let program = env::current_exe().map_err(|error| format!("O Windows não disse onde está o Rewindeck: {error}"))?;
        let mut startup = Self { task: LogonTask::new(NAME), program, on: None };
        startup.on = startup.registered().map(|registered| registered.at_logon);
        Ok(startup)
    }

    /// Só se a tarefa abre esta cópia: a de desenvolvimento não mexe na instalada.
    fn registered(&self) -> Option<Registered> {
        self.task.read().filter(|registered| registered.program == self.program)
    }

    /// Ligada de fábrica. Numa atualização, vale o que a pessoa já tinha escolhido.
    fn install(&self) -> Result<(), String> {
        let at_logon = self.task.read().is_none_or(|registered| registered.at_logon);
        self.task.register(&Registered { program: self.program.clone(), at_logon })
    }

    fn remove(&self) -> Result<(), String> {
        if self.registered().is_some() { self.task.remove() } else { Ok(()) }
    }

    /// Verdadeiro quando o programa já está aberto como administrador e mostrando a janela, e este processo pode sair.
    pub fn hand_over(&self) -> bool {
        if is_elevated() || self.on.is_none() {
            return false;
        }
        if let Err(error) = self.task.run() {
            tracing::warn!("abrindo sem ser administrador: {error}");
            return false;
        }
        let (since, bell) = (Instant::now(), Doorbell::new(DOORBELL));
        while since.elapsed() < OPENING {
            if bell.ring() {
                return true;
            }
            thread::sleep(PAUSE);
        }
        tracing::warn!("a tarefa não abriu o programa a tempo");
        false
    }
}

impl Startup for AdminStartup {
    fn is_on(&self) -> Option<bool> {
        self.on
    }

    fn set(&mut self, on: bool) -> Outcome {
        if !is_elevated() {
            return Err("O Windows só deixa mudar isto com o Rewindeck aberto como administrador. Feche e abra pelo ícone.".into());
        }
        self.task.register(&Registered { program: self.program.clone(), at_logon: on })?;
        self.on = Some(on);
        Ok(())
    }
}

/// Abre o ajudante que liga o NvFBC. Quem chama fecha o programa em seguida: a placa vai reiniciar.
pub fn ask_for_nvfbc() -> Outcome {
    let program = env::current_exe().map_err(|error| error.to_string())?;
    if is_elevated() {
        return Command::new(program).arg("nvfbc-on").spawn().map(drop).map_err(|error| format!("O ajudante não abriu: {error}"));
    }
    run_as_admin(&program, "nvfbc-on")
}

fn turn_on_nvfbc() -> Result<(), String> {
    let places = Places::system().ok_or("O Windows não disse onde fica a pasta desta pessoa.")?;
    let since = Instant::now();
    let only = loop {
        if let Some(only) = only_instance(&places.local)? {
            break only;
        }
        if since.elapsed() > CLOSING {
            return Err("O Rewindeck não fechou a tempo, e o NvFBC continua desligado.".into());
        }
        thread::sleep(PAUSE);
    };
    let turned = NvFbcDriver::load().and_then(|driver| driver.turn_on());
    thread::sleep(RESTARTING);
    drop(only);
    let program = env::current_exe().map_err(|error| error.to_string())?;
    let opened = Command::new(program).arg(FROM_TASK).spawn();
    turned.map_err(|error| format!("O driver não ligou o NvFBC: {error}"))?;
    opened.map(drop).map_err(|error| format!("O Rewindeck não abriu de novo: {error}"))
}

/// Sem saber onde está o programa, não há o que ligar.
pub struct NoStartup;

impl Startup for NoStartup {
    fn is_on(&self) -> Option<bool> {
        None
    }

    fn set(&mut self, _: bool) -> Outcome {
        Err("O Windows não disse onde está o Rewindeck.".into())
    }
}
