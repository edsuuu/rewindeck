//! Abrir o programa de novo chama o que já está na bandeja, em vez de abrir outro.

use std::thread;

use rewindeck_core::contract::Error;
use windows::{
    Win32::Foundation::{HLOCAL, LocalFree, WAIT_OBJECT_0},
    Win32::Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    },
    Win32::System::Threading::{CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject},
    core::{HSTRING, Owned, w},
};

use crate::capture_error;

/// Campainha entre dois processos da mesma pessoa: um evento do Windows com nome.
pub struct Doorbell {
    name: HSTRING,
}

impl Doorbell {
    pub fn new(name: &str) -> Self {
        Self { name: HSTRING::from(format!("Local\\{name}")) }
    }

    /// Chama `answer` a cada toque, até o programa acabar.
    pub fn listen(&self, answer: impl Fn() + Send + 'static) -> Result<(), Error> {
        let name = self.name.clone();
        // Quem está na bandeja é administrador, e quem toca pelo ícone não: sem isto o Windows não o deixaria tocar.
        // Administradores e o sistema mandam no evento; a pessoa que está no computador só toca (0x2) e espera (0x100000).
        let access = w!("D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x100002;;;IU)S:(ML;;NW;;;ME)");
        // SAFETY: os ponteiros são de variáveis nossas, o descritor é liberado uma vez, depois do uso, e o evento é fechado
        // uma vez, por `Owned`.
        let bell = unsafe {
            let mut descriptor = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(access, SDDL_REVISION_1, &mut descriptor, None)
                .map_err(capture_error("ConvertStringSecurityDescriptor"))?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            };
            let bell = CreateEventW(Some(&attributes), false, false, &name).map(|bell| Owned::new(bell));
            LocalFree(Some(HLOCAL(descriptor.0)));
            bell.map_err(capture_error("CreateEventW"))?
        };
        let bell = Bell(bell);
        thread::spawn(move || {
            let bell = bell;
            // SAFETY: o evento é desta thread, que é a última a usá-lo.
            while unsafe { WaitForSingleObject(*bell.0, INFINITE) } == WAIT_OBJECT_0 {
                answer();
            }
        });
        Ok(())
    }

    /// Falso quando ninguém escuta.
    pub fn ring(&self) -> bool {
        // SAFETY: o nome vive durante a chamada, e o evento é fechado uma vez, por `Owned`.
        unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &self.name).map(|bell| Owned::new(bell)).and_then(|bell| SetEvent(*bell)).is_ok() }
    }
}

struct Bell(Owned<windows::Win32::Foundation::HANDLE>);

// SAFETY: um HANDLE de evento vale em qualquer thread do processo.
unsafe impl Send for Bell {}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn every_ring_is_answered_and_nobody_answers_an_unknown_bell() {
        let bell = Doorbell::new(&format!("Rewindeck.Teste.{}", std::process::id()));
        assert!(!bell.ring());
        let (sender, answers) = mpsc::channel();
        bell.listen(move || sender.send(()).unwrap()).unwrap();
        for _ in 0..3 {
            assert!(bell.ring());
            answers.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
}
