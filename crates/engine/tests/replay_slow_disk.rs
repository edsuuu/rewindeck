//! Critério 39, salvando: 30 minutos copiados no mesmo disco lento em que a gravação escreve, e nenhum pacote se perde.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/studio.rs"]
mod studio;
mod support;

use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    thread,
    time::Duration,
};

use rewindeck_core::{
    contract::{Notice, Request, SECOND, Tick},
    pacing,
};
use rewindeck_engine::{
    disk::{OpenFile, Storage},
    sim::{SimClock, WallClock},
    sources::{Clock, Output},
};
use studio::{FPS, Setup, Studio};

/// Simulado até alguém pedir o tempo de verdade: enche 30 minutos em segundos e depois grava em tempo real.
#[derive(Default)]
struct HybridClock {
    simulated: SimClock,
    real: OnceLock<(Tick, WallClock)>,
}

impl HybridClock {
    fn go_real(&self) {
        self.real.get_or_init(|| (self.simulated.now(), WallClock::start()));
    }
}

impl Clock for HybridClock {
    fn now(&self) -> Tick {
        self.real.get().map_or_else(|| self.simulated.now(), |(start, wall)| start + wall.now())
    }

    fn sleep_until(&self, tick: Tick) {
        match self.real.get() {
            Some((start, wall)) => wall.sleep_until(tick - start),
            None => self.simulated.sleep_until(tick),
        }
    }

    fn simulated(&self) -> bool {
        self.real.get().is_none()
    }
}

/// Uma cabeça só: enquanto escreve um arquivo, os outros esperam. Rápido até o relógio ficar de verdade.
#[derive(Clone)]
struct SlowDisk {
    head: Arc<Mutex<()>>,
    clock: Arc<HybridClock>,
}

const BYTES_PER_SECOND: u64 = 30_000_000;

struct SlowFile {
    file: File,
    disk: SlowDisk,
}

impl Write for SlowFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let _head = self.disk.head.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.disk.clock.simulated() {
            thread::sleep(Duration::from_micros(bytes.len() as u64 * 1_000_000 / BYTES_PER_SECOND));
        }
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for SlowFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl Output for SlowFile {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
#[ignore = "meia hora simulada e meio minuto de verdade: roda na prova"]
fn saving_thirty_minutes_does_not_cost_a_packet_of_the_recording() {
    let clock = Arc::new(HybridClock::default());
    let disk = SlowDisk { head: Arc::default(), clock: clock.clone() };
    let open = || -> OpenFile {
        let disk = disk.clone();
        Box::new(move |path: &Path| Ok(Box::new(SlowFile { file: File::create_new(path)?, disk: disk.clone() })))
    };
    // A fila pequena faz cada bloco da cópia, de 140 ms, chegar perto do teto.
    let storage = Storage { open: open(), segment: open(), limit: 96_000, ..Default::default() };
    let mut studio: Studio = Setup { clock: clock.clone(), storage, ..Setup::new(1_800) }.build();
    studio.ask(Request::ReplayOn);
    studio.run_until(1_805 * SECOND);

    clock.go_real();
    studio.ask(Request::StartRecording);
    studio.run_until(1_807 * SECOND);
    studio.ask(Request::SaveReplay);
    let asked = studio.clock.now();
    let end = pacing::tick_of(pacing::index_at(studio.seen(0, Tick::MAX).last().unwrap().pts, FPS) + 1, FPS);
    let (saved, length) = studio.saved();
    let copying = studio.clock.now() - asked;
    let until = studio.clock.now() + SECOND;
    studio.run_until(until);
    let recording = studio.engine.snapshot().recording.unwrap();
    studio.ask(Request::StopRecording);
    let recorded = studio.recorded();
    println!("copiou em {:.1} s, com {:?}", copying as f64 / SECOND as f64, studio.engine.snapshot().frames);

    assert!(copying > 10 * SECOND, "a cópia acabou antes de disputar o disco");
    assert_eq!(studio.notices.iter().filter(|notice| !matches!(notice, Notice::FramesDropped { .. })).count(), 2);
    assert!((1_800 * SECOND..=1_801 * SECOND).contains(&length));
    // Tudo que saiu do codificador enquanto a gravação esteve ligada está nela, na ordem.
    let start = studio.seen(1_805 * SECOND, Tick::MAX)[0].pts;
    studio.assert_same_packets(&recorded, start, start + recording);
    let first = studio.seen(0, end - 1_800 * SECOND + 1).into_iter().rfind(|seen| seen.key).unwrap().pts;
    assert_eq!(length, end - first);
    studio.assert_same_packets(&saved, first, end);
}
