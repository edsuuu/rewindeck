//! Quadros por segundo do programa da frente, contados pelos eventos do próprio Windows. Nada entra no jogo nem abre o
//! processo dele. Só funciona para administrador ou para quem está no grupo de usuários de log de desempenho.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    thread::{self, JoinHandle},
    time::Instant,
};

use rewindeck_core::contract::Error;
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, WIN32_ERROR},
        System::{Diagnostics::Etw::*, Threading::GetCurrentProcessId},
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
    core::{GUID, PCWSTR, PWSTR, w},
};

use crate::capture_error;

/// Uma sessão por computador: a que sobrou de um processo morto é encerrada pelo nome.
const SESSION: PCWSTR = w!("Rewindeck FPS");
/// Microsoft-Windows-DxgKrnl, a palavra-chave dos eventos de apresentação e o evento de cada quadro apresentado.
const PROVIDER: GUID = GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d);
const PRESENT_KEYWORD: u64 = 0x800_0000;
const PRESENT: u16 = 184;

type Counts = Mutex<HashMap<u32, u32>>;

pub struct PresentCounter {
    session: CONTROLTRACE_HANDLE,
    trace: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    counts: Arc<Counts>,
    /// O último programa na frente que não é este.
    game: u32,
    read_at: Instant,
}

/// O Windows guarda o nome da sessão logo depois da estrutura.
#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

impl Properties {
    fn new() -> Self {
        let mut head = EVENT_TRACE_PROPERTIES {
            LogFileMode: EVENT_TRACE_REAL_TIME_MODE,
            // Entrega a cada segundo, que é de quanto em quanto tempo o contador muda.
            FlushTimer: 1,
            LoggerNameOffset: size_of::<EVENT_TRACE_PROPERTIES>() as u32,
            ..Default::default()
        };
        head.Wnode.BufferSize = size_of::<Self>() as u32;
        head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        head.Wnode.ClientContext = 1;
        Self { head, name: [0; 64] }
    }
}

impl PresentCounter {
    pub fn start() -> Result<Self, Error> {
        let mut session = CONTROLTRACE_HANDLE::default();
        // SAFETY: as propriedades têm o tamanho que dizem, com o lugar do nome no fim.
        let mut open = || unsafe { StartTraceW(&mut session, SESSION, std::ptr::from_mut(&mut Properties::new()).cast()) };
        let mut opened = open();
        if opened == ERROR_ALREADY_EXISTS {
            stop(CONTROLTRACE_HANDLE::default());
            opened = open();
        }
        check("StartTraceW", opened)?;
        let counts = Arc::new(Counts::default());
        let mut counter = Self { session, trace: PROCESSTRACE_HANDLE::default(), thread: None, counts, game: 0, read_at: Instant::now() };
        counter.listen()?;
        Ok(counter)
    }

    fn listen(&mut self) -> Result<(), Error> {
        let enable = EVENT_CONTROL_CODE_ENABLE_PROVIDER.0;
        // SAFETY: a sessão está aberta, e o GUID vale durante a chamada.
        let enabled =
            unsafe { EnableTraceEx2(self.session, &PROVIDER, enable, TRACE_LEVEL_INFORMATION as u8, PRESENT_KEYWORD, 0, 0, None) };
        check("EnableTraceEx2", enabled)?;
        let mut log = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(SESSION.0.cast_mut()),
            // Vive até o `Drop`, que só solta depois de a thread acabar.
            Context: Arc::as_ptr(&self.counts).cast_mut().cast(),
            ..Default::default()
        };
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(count);
        // SAFETY: o nome é uma constante, e a estrutura é nossa.
        let trace = unsafe { OpenTraceW(&mut log) };
        if trace.Value == u64::MAX {
            return Err(capture_error("OpenTraceW")(windows::core::Error::from_thread()));
        }
        self.trace = trace;
        // SAFETY: volta quando a sessão é encerrada, no `Drop`.
        self.thread = Some(thread::spawn(move || {
            let ended = unsafe { ProcessTrace(&[trace], None, None) };
            tracing::debug!("a leitura dos eventos de FPS acabou: {}", ended.0);
        }));
        Ok(())
    }

    /// Quadros por segundo desde a leitura anterior. `None`: o programa da frente não apresentou nenhum.
    pub fn read(&mut self) -> Option<u32> {
        let mut process = 0;
        // SAFETY: escreve num inteiro nosso. Janela nula devolve zero.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
        // SAFETY: sem ponteiros.
        if process != 0 && process != unsafe { GetCurrentProcessId() } {
            self.game = process;
        }
        let seconds = self.read_at.elapsed().as_secs_f64();
        self.read_at = Instant::now();
        let counts = std::mem::take(&mut *self.counts.lock().unwrap_or_else(PoisonError::into_inner));
        counts.get(&self.game).map(|frames| (f64::from(*frames) / seconds).round() as u32)
    }
}

impl Drop for PresentCounter {
    fn drop(&mut self) {
        stop(self.session);
        if let Some(thread) = self.thread.take() {
            // SAFETY: o rastro foi aberto por este objeto e é fechado uma vez.
            let _ = unsafe { CloseTrace(self.trace) };
            let _ = thread.join();
        }
    }
}

/// Sem número de sessão, encerra a que tem o nosso nome.
fn stop(session: CONTROLTRACE_HANDLE) {
    // SAFETY: as propriedades têm o tamanho que dizem, com o lugar do nome no fim.
    let stopped = unsafe { ControlTraceW(session, SESSION, std::ptr::from_mut(&mut Properties::new()).cast(), EVENT_TRACE_CONTROL_STOP) };
    if stopped.is_err() {
        tracing::warn!("a sessão de FPS não encerrou: erro {}", stopped.0);
    }
}

fn check(call: &str, result: WIN32_ERROR) -> Result<(), Error> {
    result.ok().map_err(capture_error(call))
}

/// Roda na thread de `ProcessTrace`.
unsafe extern "system" fn count(record: *mut EVENT_RECORD) {
    // SAFETY: o Windows entrega um registro válido durante a chamada, com o `Context` de `listen`.
    let (header, counts) = unsafe { (&(*record).EventHeader, &*(*record).UserContext.cast::<Counts>()) };
    if header.ProviderId == PROVIDER && header.EventDescriptor.Id == PRESENT {
        *counts.lock().unwrap_or_else(PoisonError::into_inner).entry(header.ProcessId).or_default() += 1;
    }
}
