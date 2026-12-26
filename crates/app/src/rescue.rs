//! O que fazer quando o desenho das janelas quebra: seguir, se dá, ou abrir o programa de novo.
//!
//! De fábrica qualquer erro da placa derruba a thread das janelas, e o programa fica na tela sem responder. Um tamanho recusado
//! no meio de uma troca de monitor passa no quadro seguinte. Placa reiniciada não volta: só outro processo a abre de novo.

use std::{
    env, panic,
    process::{self, Command},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::{CreationContext, wgpu};

/// Quanto este processo tem para terminar o vídeo e sair sozinho.
const GOODBYE: Duration = Duration::from_secs(20);
/// Quem quebra antes disso quebraria de novo, e abrir outro não teria fim.
const HEALTHY: Duration = Duration::from_secs(60);
/// Na linha de comando do substituto: ele espera este processo soltar a trava.
pub const AGAIN: &str = "--again";

/// Ligado uma vez, no começo do programa de verdade. A demonstração não o usa.
static STARTED: OnceLock<Instant> = OnceLock::new();
static CALLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
pub struct Rescue {
    lost: Arc<AtomicBool>,
}

impl Rescue {
    /// Chame na thread das janelas, depois de o registro abrir.
    pub fn arm(&self) {
        let _ = STARTED.set(Instant::now());
        let (windows, report, lost) = (thread::current().id(), panic::take_hook(), self.lost.clone());
        panic::set_hook(Box::new(move |info| {
            report(info);
            // Defeito numa thread de trabalho já é tratado por quem espera por ela.
            if thread::current().id() == windows {
                lost.store(true, Ordering::Relaxed);
                call();
            }
        }));
    }

    /// Passa a ouvir os erros da placa que desenha as janelas.
    pub fn watch(&self, creation: &CreationContext) {
        // Com o OpenGL não há o que ouvir.
        let Some(state) = &creation.wgpu_render_state else { return };
        let (lost, context, last) = (self.lost.clone(), creation.egui_ctx.clone(), Mutex::new(String::new()));
        let give_up = move || {
            if !lost.swap(true, Ordering::Relaxed) {
                call();
                context.request_repaint();
            }
        };
        let give_up = Arc::new(give_up);
        let gone = give_up.clone();
        state.device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let text = error.to_string();
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            // O mesmo erro volta a cada quadro.
            if *last != text {
                tracing::error!("desenho das janelas: {text}");
                last.clone_from(&text);
            }
            if is_final(&error, &text) {
                gone();
            }
        }));
        state.device.set_device_lost_callback(move |reason, text| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                tracing::error!("a placa de vídeo reiniciou: {text}");
                give_up();
            }
        });
    }

    /// As janelas não desenham mais, e o substituto já foi chamado.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

fn is_final(error: &wgpu::Error, text: &str) -> bool {
    !matches!(error, wgpu::Error::Validation { .. }) || text.contains("Invalid surface") || text.contains("device is lost")
}

/// Chama o substituto, uma vez só, e garante que este processo acaba.
fn call() {
    let Some(started) = STARTED.get() else { return };
    if CALLED.swap(true, Ordering::Relaxed) {
        return;
    }
    if started.elapsed() > HEALTHY {
        match env::current_exe().and_then(|program| Command::new(program).arg(AGAIN).spawn()) {
            Ok(_) => tracing::info!("abrindo o Rewindeck de novo"),
            Err(error) => tracing::error!("abrir o Rewindeck de novo: {error}"),
        }
    }
    thread::spawn(|| {
        thread::sleep(GOODBYE);
        tracing::error!("o programa não terminou sozinho");
        process::exit(1);
    });
}
