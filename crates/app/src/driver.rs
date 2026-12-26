//! O driver da NVIDIA com a cara do que a tela espera.

use std::{process, sync::Arc};

use rewindeck_driver::{DriverCenter, State};
use rewindeck_ui::{Driver, DriverState, Installed, Outcome, Release};

const SITE: &str = "https://www.nvidia.com/";
const DRIVERS: &str = "https://www.nvidia.com/pt-br/drivers/";

pub struct Nvidia(pub Arc<DriverCenter>);

fn installed(installed: rewindeck_driver::Installed) -> Installed {
    let rewindeck_driver::Installed { card, version } = installed;
    Installed { card, version }
}

fn release(release: rewindeck_driver::Release) -> Release {
    let rewindeck_driver::Release { version, date, bytes, notes, page: _ } = release;
    Release { version, date, bytes, notes }
}

impl Driver for Nvidia {
    fn state(&self) -> DriverState {
        match self.0.state() {
            State::Idle => DriverState::Idle,
            State::Checking => DriverState::Checking,
            State::Unsupported => DriverState::Unsupported,
            State::UpToDate { installed: old, release: new } => DriverState::UpToDate { installed: installed(old), release: release(new) },
            State::Available { installed: old, release: new } => {
                DriverState::Available { installed: installed(old), release: release(new) }
            }
            State::Downloading { release: new, received, total } => DriverState::Downloading { release: release(new), received, total },
            State::Verifying { release: new } => DriverState::Verifying { release: release(new) },
            State::Ready { release: new } => DriverState::Ready { release: release(new) },
            State::Installing { release: new } => DriverState::Installing { release: release(new) },
            State::Failed { reason, .. } => DriverState::Failed(reason),
        }
    }

    fn check(&mut self) {
        self.0.check();
    }

    fn download(&mut self) {
        self.0.download();
    }

    fn cancel(&mut self) {
        self.0.cancel();
    }

    fn install(&mut self) {
        self.0.install();
    }

    fn open_page(&mut self) -> Outcome {
        let page = match self.0.state() {
            State::Idle | State::Checking | State::Unsupported => String::new(),
            State::Failed { page, .. } => page,
            State::UpToDate { release, .. }
            | State::Available { release, .. }
            | State::Downloading { release, .. }
            | State::Verifying { release }
            | State::Ready { release }
            | State::Installing { release } => release.page,
        };
        // O endereço veio da internet: só o site da NVIDIA abre.
        let safe = page.starts_with(SITE) && page.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_./:".contains(&byte));
        let page = if safe { page.as_str() } else { DRIVERS };
        // Pelo Explorador, o navegador abre com os direitos da pessoa, e não como administrador.
        let opened = process::Command::new("explorer.exe").arg(page).spawn();
        opened.map(drop).map_err(|error| format!("O navegador não abriu: {error}"))
    }
}
