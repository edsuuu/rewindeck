use crate::contract::{SECOND, Tick};

/// Instante do quadro `index`. Arredonda para cima para `index_at` devolver o mesmo índice.
pub fn tick_of(index: u64, fps: u32) -> Tick {
    (u128::from(index) * SECOND as u128).div_ceil(u128::from(fps)) as Tick
}

/// Quadro que já devia estar pronto em `now`.
pub fn index_at(now: Tick, fps: u32) -> u64 {
    (now.max(0) as u128 * u128::from(fps) / SECOND as u128) as u64
}

/// O próximo quadro sai do relógio, nunca da contagem: se o tique atrasou, o índice pula.
pub fn next_index(last: Option<u64>, now: Tick, fps: u32) -> u64 {
    last.map_or(0, |last| last + 1).max(index_at(now, fps))
}

/// O primeiro quadro de cada segundo é quadro-chave, mesmo que o múltiplo exato tenha sido pulado.
pub fn starts_second(last: Option<u64>, index: u64, fps: u32) -> bool {
    last.is_none_or(|last| last / u64::from(fps) != index / u64::from(fps))
}

/// Posição do quadro que vale em `until`: o mais novo já capturado. Os que chegaram antes dele são descartados.
pub fn newest(stamps: &[Tick], until: Tick) -> Option<usize> {
    stamps.partition_point(|&stamp| stamp <= until).checked_sub(1)
}

/// Disco atrasado: o tique é pulado antes de codificar, porque pacote codificado não pode ser descartado.
pub fn must_skip(waiting: usize, limit: usize) -> bool {
    waiting > limit / 4 * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Índice e quadro mostrado em cada tique. O tique `(a, b)` de `delays` só acorda `b` depois da hora.
    fn play(stamps: &[Tick], fps: u32, ticks: usize, delays: &[(usize, Tick)]) -> Vec<(u64, Option<usize>)> {
        let mut now = 0;
        let mut last = None;
        let mut played = Vec::new();
        for tick in 0..ticks {
            let index = next_index(last, now, fps);
            let due = tick_of(index, fps);
            played.push((index, newest(stamps, due)));
            last = Some(index);
            now = due + delays.iter().find(|(delayed, _)| *delayed == tick).map_or(0, |(_, delay)| *delay);
        }
        played
    }

    #[test]
    fn a_still_screen_repeats_the_only_frame() {
        assert_eq!(play(&[0], 60, 4, &[]), [(0, Some(0)), (1, Some(0)), (2, Some(0)), (3, Some(0))]);
    }

    #[test]
    fn nothing_is_shown_before_the_first_capture() {
        assert_eq!(play(&[tick_of(2, 60)], 60, 3, &[]), [(0, None), (1, None), (2, Some(0))]);
    }

    #[test]
    fn a_burst_keeps_only_the_newest_frame() {
        let burst: Vec<Tick> = (0..10).map(|frame| tick_of(1, 60) + frame * 1_000).collect();
        assert_eq!(play(&burst, 60, 3, &[]), [(0, None), (1, Some(0)), (2, Some(9))]);
    }

    #[test]
    fn twenty_frames_per_second_fill_sixty() {
        let stamps: Vec<Tick> = (0..20).map(|frame| tick_of(frame, 20)).collect();
        let shown: Vec<_> = play(&stamps, 60, 60, &[]).into_iter().map(|(_, frame)| frame).collect();
        assert_eq!(shown, (0..60).map(|index| Some(index / 3)).collect::<Vec<_>>());
    }

    #[test]
    fn a_late_tick_jumps_to_the_clock_at_every_rate() {
        for fps in [30, 60, 120] {
            let stamps: Vec<Tick> = (0..u64::from(fps)).map(|frame| tick_of(frame, fps)).collect();
            let played = play(&stamps, fps, 4, &[(1, SECOND * 3 / 10)]);
            let late = index_at(tick_of(1, fps) + SECOND * 3 / 10, fps);
            let expected = [0, 1, late, late + 1].map(|index| (index, Some(index as usize)));
            assert_eq!(played, expected, "{fps} quadros");
        }
    }

    #[test]
    fn frames_are_skipped_only_above_three_quarters_of_the_queue() {
        assert!(!must_skip(0, 100));
        assert!(!must_skip(75, 100));
        assert!(must_skip(76, 100));
    }

    #[test]
    fn index_and_tick_are_inverse() {
        for fps in [30, 60, 120] {
            for index in 0..fps as u64 * 1_800 {
                assert_eq!(index_at(tick_of(index, fps), fps), index);
            }
        }
    }

    #[test]
    fn a_late_tick_skips_instead_of_stretching_time() {
        assert_eq!(next_index(None, 0, 60), 0);
        assert_eq!(next_index(Some(9), tick_of(10, 60), 60), 10);
        assert_eq!(next_index(Some(9), tick_of(40, 60), 60), 40);
        assert_eq!(next_index(Some(9), 0, 60), 10);
    }

    #[test]
    fn a_skipped_second_still_starts_with_a_key_frame() {
        assert!(starts_second(None, 7, 60));
        assert!(!starts_second(Some(7), 8, 60));
        assert!(starts_second(Some(58), 63, 60));
    }
}
