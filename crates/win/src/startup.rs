//! Abrir com o Windows, já como administrador: uma tarefa do Agendador que começa quando a pessoa entra.
//!
//! Criar a tarefa exige administrador, e é o instalador que faz isso. Depois, nem o começo da sessão nem o ícone pedem
//! confirmação: quem abre o programa é a tarefa.

use std::{
    path::{Path, PathBuf},
    thread,
};

use windows::{
    Win32::System::{
        Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
        TaskScheduler::{
            IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler,
        },
        Variant::VARIANT,
    },
    core::{BSTR, Interface},
};

use crate::{describe, elevation::Identity};

/// O que a tarefa põe na linha de comando, para o programa saber que já foi ela quem o abriu.
pub const FROM_TASK: &str = "--from-task";

/// O que a tarefa guardada diz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub program: PathBuf,
    /// Começa com o Windows. Desligada, a tarefa continua servindo para abrir pelo ícone.
    pub at_logon: bool,
}

pub struct LogonTask {
    name: String,
}

impl LogonTask {
    pub fn new(name: &str) -> Self {
        Self { name: name.into() }
    }

    /// `None`: não há tarefa, ou ela é de outra conta.
    pub fn read(&self) -> Option<Registered> {
        self.with_folder(|folder| {
            // SAFETY: interfaces vivas durante as chamadas.
            unsafe {
                let definition = self.task(folder)?.Definition()?;
                let (mut path, mut enabled) = (BSTR::new(), Default::default());
                definition.Actions()?.get_Item(1)?.cast::<IExecAction>()?.Path(&mut path)?;
                definition.Triggers()?.get_Item(1)?.Enabled(&mut enabled)?;
                Ok(Registered { program: PathBuf::from(String::from_utf16_lossy(&path).trim_matches('"')), at_logon: enabled.as_bool() })
            }
        })
        .ok()
    }

    /// Cria ou troca a tarefa. Só como administrador.
    pub fn register(&self, wanted: &Registered) -> Result<(), String> {
        let account = Identity::current().and_then(|identity| identity.account()).map_err(|error| describe("conta", &error))?;
        let definition = definition(wanted, &account);
        // A pessoa pode ler e iniciar a tarefa. Mudar o que ela abre, só um administrador.
        let access = format!("D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{account})");
        self.with_folder(|folder| {
            let nobody = VARIANT::default();
            // SAFETY: os textos vivem durante a chamada.
            unsafe {
                folder.RegisterTask(
                    &BSTR::from(&self.name),
                    &BSTR::from(&definition),
                    TASK_CREATE_OR_UPDATE.0,
                    &nobody,
                    &nobody,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &VARIANT::from(access.as_str()),
                )
            }
            .map(drop)
        })
        .map_err(|error| describe("RegisterTask", &error))
    }

    /// Abre o programa pela tarefa, como administrador e sem confirmação.
    pub fn run(&self) -> Result<(), String> {
        // SAFETY: interfaces vivas durante as chamadas.
        self.with_folder(|folder| unsafe { self.task(folder)?.Run(&VARIANT::default()) }.map(drop))
            .map_err(|error| describe("IRegisteredTask::Run", &error))
    }

    /// Só como administrador.
    pub fn remove(&self) -> Result<(), String> {
        // SAFETY: o nome vive durante a chamada.
        self.with_folder(|folder| unsafe { folder.DeleteTask(&BSTR::from(&self.name), 0) }).map_err(|error| describe("DeleteTask", &error))
    }

    fn task(&self, folder: &ITaskFolder) -> windows::core::Result<IRegisteredTask> {
        // SAFETY: o nome vive durante a chamada.
        unsafe { folder.GetTask(&BSTR::from(&self.name)) }
    }

    /// Numa thread só dela: a das janelas usa o COM de outro modo.
    fn with_folder<T: Send>(&self, act: impl FnOnce(&ITaskFolder) -> windows::core::Result<T> + Send) -> windows::core::Result<T> {
        let work = || {
            // SAFETY: o COM é iniciado e encerrado nesta thread, e nada dele sobra depois de `open`.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
            let result = open().and_then(|folder| act(&folder));
            // SAFETY: par do `CoInitializeEx` acima.
            unsafe { CoUninitialize() };
            result
        };
        thread::scope(|scope| scope.spawn(work).join()).unwrap_or_else(|_| Err(windows::Win32::Foundation::E_UNEXPECTED.into()))
    }
}

fn open() -> windows::core::Result<ITaskFolder> {
    let here = VARIANT::default();
    // SAFETY: os argumentos vivem durante as chamadas.
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&here, &here, &here, &here)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

/// Sem os limites de fábrica do Agendador: 72 horas de vida, prioridade baixa e parar na bateria.
fn definition(wanted: &Registered, account: &str) -> String {
    let program = escape(&wanted.program);
    let folder = escape(wanted.program.parent().unwrap_or(Path::new("")));
    let at_logon = wanted.at_logon;
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Abre o Rewindeck na bandeja, como administrador.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>{at_logon}</Enabled><UserId>{account}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author">
    <UserId>{account}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel>
  </Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec>
    <Command>{program}</Command><Arguments>{FROM_TASK}</Arguments><WorkingDirectory>{folder}</WorkingDirectory>
  </Exec></Actions>
</Task>"#
    )
}

fn escape(path: &Path) -> String {
    path.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_definition_has_no_time_limit_and_escapes_the_path() {
        let wanted = Registered { program: r"C:\Jogos & Cia\rewindeck.exe".into(), at_logon: false };
        let text = definition(&wanted, "S-1-5-21-1");
        assert!(text.contains(r"<Command>C:\Jogos &amp; Cia\rewindeck.exe</Command>"));
        assert!(text.contains(r"<WorkingDirectory>C:\Jogos &amp; Cia</WorkingDirectory>"));
        assert!(text.contains("<LogonTrigger><Enabled>false</Enabled>") && text.contains("<ExecutionTimeLimit>PT0S<"));
    }

    #[test]
    fn a_task_that_does_not_exist_is_nothing() {
        assert_eq!(LogonTask::new("Rewindeck.Teste.Ausente").read(), None);
    }

    /// Cria uma tarefa de teste, que nunca é iniciada, e a apaga no fim.
    #[test]
    #[ignore = "requer administrador"]
    fn a_registered_task_is_read_back_and_removed() {
        let task = LogonTask::new(&format!("Rewindeck.Teste.{}", std::process::id()));
        let program = PathBuf::from(r"C:\Pasta que não existe & cia\rewindeck.exe");
        for at_logon in [true, false] {
            let wanted = Registered { program: program.clone(), at_logon };
            task.register(&wanted).unwrap();
            assert_eq!(task.read(), Some(wanted));
        }
        task.remove().unwrap();
        assert_eq!(task.read(), None);
    }
}
