use std::{thread, time::Duration};

use rewindeck_core::contract::{SECOND, Tick};
use rewindeck_engine::sources::Clock;
use windows::Win32::System::{
    Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    SystemInformation::GetLocalTime,
};

/// Contador de desempenho do Windows, o mesmo relógio dos carimbos da captura.
pub struct SystemClock {
    frequency: i64,
    start: Tick,
}

impl SystemClock {
    pub fn start() -> Self {
        let mut frequency = 0;
        // SAFETY: escreve num inteiro nosso. Não falha desde o Windows XP.
        let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
        let mut clock = Self { frequency: frequency.max(1), start: 0 };
        clock.start = clock.now();
        clock
    }

    /// Converte um carimbo do Windows, em 100 ns desde que a máquina ligou.
    pub fn from_system(&self, stamp: i64) -> Tick {
        stamp - self.start
    }

    /// Converte uma leitura crua do contador de desempenho.
    pub fn from_counter(&self, counter: i64) -> Tick {
        (i128::from(counter) * i128::from(SECOND) / i128::from(self.frequency)) as Tick - self.start
    }
}

/// Ano, mês, dia, hora, minuto, segundo e milésimo do relógio da pessoa.
pub fn local_time() -> [u16; 7] {
    // SAFETY: devolve uma estrutura preenchida, sem ponteiro nosso.
    let now = unsafe { GetLocalTime() };
    [now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, now.wMilliseconds]
}

impl Clock for SystemClock {
    fn now(&self) -> Tick {
        let mut counter = 0;
        // SAFETY: escreve num inteiro nosso.
        let _ = unsafe { QueryPerformanceCounter(&mut counter) };
        self.from_counter(counter)
    }

    fn sleep_until(&self, tick: Tick) {
        let missing = tick - self.now();
        if missing > 0 {
            thread::sleep(Duration::from_nanos(missing as u64 * 100));
        }
    }
}
