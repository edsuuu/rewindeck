//! Abrir como administrador sem perguntar nada: a tarefa que o instalador cria, e os recados que ele e a janela dão ao programa.

use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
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
    /// Espera o programa fechar, roda o instalador baixado e abre o programa de novo. Quem chama é a atualização
    #[command(hide = true)]
    UpdateInstall,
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
            Self::UpdateInstall => install_update(),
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

/// Espera o programa fechar e segura a trava dele. `None`: não fechou a tempo.
fn wait_for_exit() -> Result<Option<File>, String> {
    let places = Places::system().ok_or("O Windows não disse onde fica a pasta desta pessoa.")?;
    let since = Instant::now();
    while since.elapsed() < CLOSING {
        if let Some(only) = only_instance(&places.local)? {
            return Ok(Some(only));
        }
        thread::sleep(PAUSE);
    }
    Ok(None)
}

fn turn_on_nvfbc() -> Result<(), String> {
    let only = wait_for_exit()?.ok_or("O Rewindeck não fechou a tempo, e o NvFBC continua desligado.")?;
    let turned = NvFbcDriver::load().and_then(|driver| driver.turn_on());
    thread::sleep(RESTARTING);
    drop(only);
    let program = env::current_exe().map_err(|error| error.to_string())?;
    let opened = Command::new(program).arg(FROM_TASK).spawn();
    turned.map_err(|error| format!("O driver não ligou o NvFBC: {error}"))?;
    opened.map(drop).map_err(|error| format!("O Rewindeck não abriu de novo: {error}"))
}

/// Põe ao lado do instalador uma cópia deste programa, que é quem faz a troca. Quem chama fecha o programa em seguida.
pub fn ask_for_update(installer: &Path) -> Outcome {
    let program = env::current_exe().map_err(|error| error.to_string())?;
    // O programa em uso não pode ser trocado, e a cópia dele pode ficar aberta.
    let helper = installer.with_file_name(program.file_name().unwrap_or_default());
    fs::copy(program, &helper).map_err(|error| format!("O ajudante não foi copiado: {error}"))?;
    Command::new(helper).arg("update-install").spawn().map(drop).map_err(|error| format!("O ajudante não abriu: {error}"))
}

/// Roda na cópia. Com ou sem a versão nova, o programa volta a abrir.
fn install_update() -> Result<(), String> {
    let helper = env::current_exe().map_err(|error| error.to_string())?;
    let folder = helper.parent().ok_or("O ajudante está fora do lugar.")?;
    let program = folder.parent().ok_or("O ajudante está fora do lugar.")?.join(helper.file_name().unwrap_or_default());
    let only = wait_for_exit()?.ok_or("O Rewindeck não fechou a tempo.")?;
    let installed = run_installer(folder);
    drop(only);
    let opened = Command::new(program).arg(FROM_TASK).spawn();
    installed?;
    opened.map(drop).map_err(|error| format!("O Rewindeck não abriu de novo: {error}"))
}

/// A pasta tem um instalador só.
fn run_installer(folder: &Path) -> Result<(), String> {
    /// O programa ainda está aberto.
    const BUSY: i32 = 2;
    /// Instalou, mas a tarefa que abre o programa com o Windows ficou como estava.
    const NO_TASK: i32 = 4;
    let files = fs::read_dir(folder).map_err(|error| error.to_string())?.flatten().map(|entry| entry.path());
    let is_installer = |path: &PathBuf| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("Rewindeck-setup-"));
    let installer = files.into_iter().find(is_installer).ok_or("O instalador sumiu.")?;
    let since = Instant::now();
    loop {
        let result = Command::new(&installer).arg("/S").status().map_err(|error| format!("O instalador não abriu: {error}"))?;
        match result.code() {
            Some(0 | NO_TASK) => return Ok(()),
            // A trava sai um instante antes de o programa acabar.
            Some(BUSY) if since.elapsed() < CLOSING => thread::sleep(PAUSE),
            code => return Err(format!("O instalador parou com o código {code:?}.")),
        }
    }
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
