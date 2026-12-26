//! Os dois métodos e o relógio são simulados: aqui se mede quanto tempo o buraco fica no vídeo.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/screen.rs"]
mod screen;
mod support;

use rewindeck_core::{
    black::Verdict,
    contract::{Error, Method, MethodChoice, Notice, NvFbcState, SECOND, Tick},
    pacing,
};
use rewindeck_engine::{
    capture::{Setup, Switcher},
    sources::{Frame, Image, VideoSource},
};
use screen::{DDA_NUMBERS, FPS, Moment, SIZE, good, number, setup};

/// Um quadro que saiu do `Switcher`, com o instante em que foi pedido.
struct Shown {
    at: Tick,
    method: Method,
}

struct Run {
    switcher: Switcher,
    index: u64,
    shown: Vec<Shown>,
    /// Instantes em que o pedido devolveu erro.
    errors: Vec<Tick>,
    notices: Vec<(Tick, Notice)>,
}

impl Run {
    fn new(setup: Setup) -> Self {
        Self { switcher: Switcher::new(setup), index: 0, shown: Vec::new(), errors: Vec::new(), notices: Vec::new() }
    }

    /// Pede um quadro por período até `end`, como a sessão faz.
    fn until(&mut self, end: Tick) -> &mut Self {
        while pacing::tick_of(self.index, FPS) < end {
            let at = pacing::tick_of(self.index, FPS);
            match self.switcher.latest(at) {
                Ok(Some(frame)) => {
                    assert_eq!((frame.width, frame.height), SIZE);
                    let method = if number(&frame) >= DDA_NUMBERS { Method::Dda } else { Method::Wgc };
                    self.shown.push(Shown { at, method });
                }
                Ok(None) => {}
                Err(_) => self.errors.push(at),
            }
            self.notices.extend(self.switcher.take_notices().into_iter().map(|notice| (at, notice)));
            self.index += 1;
        }
        self
    }

    fn first_from(&self, method: Method) -> Option<Tick> {
        self.shown.iter().find(|shown| shown.method == method).map(|shown| shown.at)
    }

    fn switches(&self) -> Vec<(Tick, Method)> {
        let to = |(at, notice): &(Tick, Notice)| match notice {
            Notice::MethodSwitched { monitor, to, .. } => {
                assert_eq!(monitor, "DISPLAY1");
                Some((*at, *to))
            }
            _ => None,
        };
        self.notices.iter().filter_map(to).collect()
    }
}

#[test]
fn automatic_starts_with_nvfbc_and_leaves_the_others_closed() {
    let (mut setup, log) = setup(good, good);
    setup.nvfbc = Some(screen::open(Method::NvFbc, good, &log));
    setup.config.last_good.insert("DISPLAY1".into(), Method::Dda);
    let mut run = Run::new(setup);
    run.until(2 * SECOND);
    assert_eq!(run.shown.first().map(|shown| shown.at), Some(0));
    assert_eq!(run.shown.len(), 120);
    assert!(run.notices.is_empty() && run.errors.is_empty());
    let status = run.switcher.status();
    assert_eq!((status.method, status.choice), (Some(Method::NvFbc), MethodChoice::Auto));
    assert!(status.probes.is_none());
    assert_eq!(log.lock().unwrap().opened, [Method::NvFbc]);
}

#[test]
fn nvfbc_that_never_works_gives_way_to_the_last_good_windows_method() {
    let silent = |_| Moment { silent: true, ..Moment::default() };
    let fails = |_| Moment { fails: true, ..Moment::default() };
    for script in [silent as screen::Script, fails] {
        let (mut setup, log) = setup(good, good);
        setup.nvfbc = Some(screen::open(Method::NvFbc, script, &log));
        setup.config.last_good.insert("DISPLAY1".into(), Method::Dda);
        let mut run = Run::new(setup);
        run.until(2 * SECOND);
        assert_eq!(run.switches().iter().map(|(_, to)| *to).collect::<Vec<_>>(), [Method::Dda], "um aviso só");
        assert!(run.first_from(Method::Dda).unwrap() <= SECOND, "{:?}", run.first_from(Method::Dda));
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(run.switcher.status().method, Some(Method::Dda));
    }
}

#[test]
fn nvfbc_that_breaks_midway_gives_way_and_comes_back_by_itself() {
    let (mut setup, log) = setup(good, good);
    let script = |at| Moment { fails: (SECOND..3 * SECOND).contains(&at), ..good(at) };
    setup.nvfbc = Some(screen::open(Method::NvFbc, script, &log));
    let mut run = Run::new(setup);
    run.until(8 * SECOND);
    let switches = run.switches();
    assert_eq!(switches.iter().map(|(_, to)| *to).collect::<Vec<_>>(), [Method::Wgc, Method::NvFbc]);
    assert!((SECOND..=SECOND + SECOND / 2).contains(&switches[0].0), "{switches:?}");
    assert!(run.errors.is_empty());
    let status = run.switcher.status();
    assert_eq!((status.method, status.probes, status.verdict), (Some(Method::NvFbc), None, Verdict::NotChecked));
    assert!(run.shown.windows(2).all(|pair| pair[1].at - pair[0].at <= SECOND), "a volta não congela o vídeo");
}

/// Uma janela protegida na tela: ninguém insiste com o driver, e um segundo depois de ela sair o NvFBC está de volta.
#[test]
fn nvfbc_returns_as_soon_as_the_protected_window_leaves() {
    let (mut setup, log) = setup(good, good);
    let blocked = |at: Tick| (SECOND..40 * SECOND).contains(&at);
    setup.nvfbc = Some(screen::open(Method::NvFbc, |at| Moment { fails: (SECOND..40 * SECOND).contains(&at), ..good(at) }, &log));
    let now = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let clock = now.clone();
    setup.nvfbc_state =
        Box::new(move || if blocked(clock.load(std::sync::atomic::Ordering::SeqCst)) { NvFbcState::Blocked } else { NvFbcState::Ready });
    let mut run = Run::new(setup);
    let mut opened = 0;
    for step in 1..=90 {
        now.store((step - 1) * SECOND / 2, std::sync::atomic::Ordering::SeqCst);
        run.until(step * SECOND / 2);
        if step == 10 {
            opened = log.lock().unwrap().opened.iter().filter(|method| **method == Method::NvFbc).count();
        }
    }
    let switches = run.switches();
    assert_eq!(switches.iter().map(|(_, to)| *to).collect::<Vec<_>>(), [Method::Wgc, Method::NvFbc]);
    assert!((40 * SECOND..=42 * SECOND).contains(&switches[1].0), "{switches:?}");
    let total = log.lock().unwrap().opened.iter().filter(|method| **method == Method::NvFbc).count();
    assert_eq!(total, opened + 1, "bloqueado, ele não é aberto à toa");
}

/// Um driver recém-instalado vem com o NvFBC desligado. A pessoa é avisada uma vez, e ele volta sozinho quando é ligado,
/// mesmo num driver que não sabe responder se está ligado.
#[test]
fn nvfbc_off_in_the_driver_is_told_once_and_comes_back_when_turned_on() {
    for driver_answers in [true, false] {
        let (mut setup, log) = setup(good, good);
        setup.nvfbc = Some(screen::open(Method::NvFbc, |at| Moment { off: at < 40 * SECOND, ..good(at) }, &log));
        let now = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
        let clock = now.clone();
        setup.nvfbc_state = Box::new(move || {
            let off = driver_answers && clock.load(std::sync::atomic::Ordering::SeqCst) < 40 * SECOND;
            if off { NvFbcState::Off } else { NvFbcState::Ready }
        });
        let mut run = Run::new(setup);
        for second in 0..110 {
            now.store(second * SECOND, std::sync::atomic::Ordering::SeqCst);
            run.until((second + 1) * SECOND);
            if second == 20 {
                assert_eq!(run.switcher.status().nvfbc, NvFbcState::Off);
                assert_eq!(run.switcher.status().method, Some(Method::Wgc));
            }
        }
        assert_eq!(run.notices.iter().filter(|(_, notice)| *notice == Notice::NvFbcOff).count(), 1);
        let status = run.switcher.status();
        assert_eq!((status.method, status.nvfbc), (Some(Method::NvFbc), NvFbcState::Ready), "responde: {driver_answers}");
    }
}

/// O Windows liga esse sinal com a tela inteira visível: sem janela protegida, não há o que avisar.
#[test]
fn the_protected_signal_without_a_window_is_not_a_notice() {
    let (setup, _) = setup(good, |at| Moment { protected: at / (3 * SECOND) % 2 == 1, ..Default::default() });
    let mut run = Run::new(setup);
    run.until(60 * SECOND);
    assert!(run.notices.is_empty(), "{:?}", run.notices);
}

#[test]
fn a_short_nvfbc_failure_is_not_worth_a_switch() {
    let (mut setup, log) = setup(good, good);
    let script = |at| Moment { fails: (SECOND..SECOND + SECOND / 10).contains(&at), ..good(at) };
    setup.nvfbc = Some(screen::open(Method::NvFbc, script, &log));
    let mut run = Run::new(setup);
    run.until(3 * SECOND);
    assert!(run.notices.is_empty() && run.errors.is_empty(), "{:?}", run.notices);
    assert!(run.shown.last().unwrap().at > 2 * SECOND);
    assert_eq!(run.switcher.status().method, Some(Method::NvFbc));
}

#[test]
fn choosing_a_method_and_going_back_to_automatic_returns_to_nvfbc() {
    let (mut setup, log) = setup(good, good);
    setup.nvfbc = Some(screen::open(Method::NvFbc, good, &log));
    let mut capture = Switcher::new(setup);
    assert!(capture.latest(0).unwrap().is_some());
    capture.select(MethodChoice::Fixed(Method::Wgc));
    assert!(capture.latest(SECOND / 60).unwrap().is_some());
    assert_eq!(capture.status().method, Some(Method::Wgc));
    capture.select(MethodChoice::Auto);
    assert!(capture.latest(SECOND / 30).unwrap().is_some());
    assert_eq!(capture.status().method, Some(Method::NvFbc));
    assert!(capture.status().probes.is_none());
}

#[test]
fn nvfbc_failure_never_returns_the_previous_frame() {
    let (mut setup, log) = setup(good, good);
    setup.nvfbc = Some(screen::open(Method::NvFbc, |at| Moment { fails: at > 0, ..good(at) }, &log));
    setup.config.choice = MethodChoice::Fixed(Method::NvFbc);
    let mut capture = Switcher::new(setup);
    assert!(capture.latest(0).unwrap().is_some());
    assert!(capture.latest(SECOND / 60).is_err());
    assert_eq!(capture.status().method, Some(Method::NvFbc));
    assert!(log.lock().unwrap().opened.iter().all(|method| *method == Method::NvFbc));
}

#[test]
fn without_a_hole_the_first_frame_waits_for_nothing() {
    let (setup, log) = setup(good, good);
    let mut run = Run::new(setup);
    run.until(SECOND / 2);

    assert_eq!(run.first_from(Method::Wgc), Some(0));
    assert_eq!(run.shown.len(), 30);
    assert_eq!(log.lock().unwrap().probes, [(Method::Wgc, 0), (Method::Dda, 0)]);
    assert!(run.notices.is_empty());
    let status = run.switcher.status();
    assert_eq!((status.method, status.choice, status.verdict), (Some(Method::Wgc), MethodChoice::Auto, Verdict::Same));
    assert!(status.probes.is_some());
}

#[test]
fn a_hole_in_the_first_method_never_reaches_the_first_frame() {
    // A captura leva até 0,2 s para entregar a primeira imagem.
    for ready in [0, SECOND / 10, SECOND / 5] {
        let late = |at: Tick| Moment { silent: at < SECOND / 5, ..good(at) };
        let (setup, _) = match ready {
            0 => setup(|_| Moment { hole: true, ..Default::default() }, good),
            _ => setup(|at| Moment { hole: true, silent: at < SECOND / 5, ..Default::default() }, late),
        };
        let mut run = Run::new(setup);
        run.until(2 * SECOND);

        assert_eq!(run.first_from(Method::Wgc), None);
        let started = run.first_from(Method::Dda).unwrap();
        assert!(started <= SECOND / 2, "começou com {} ms de atraso", started / 10_000);
        assert_eq!(run.switches(), [(started, Method::Dda)]);
        // A comparação do começo não prende a escolha: o método bom fica.
        assert_eq!(run.switcher.status().verdict, Verdict::Same);
    }
}

#[test]
fn a_method_without_a_picture_delays_the_start_by_half_a_second_at_most() {
    let (setup, _) = setup(good, |_| Moment { silent: true, ..Default::default() });
    let mut run = Run::new(setup);
    run.until(SECOND);
    assert_eq!(run.first_from(Method::Wgc), Some(SECOND / 2));
    assert_eq!(run.switcher.status().verdict, Verdict::NotChecked);

    // Se quem não tem imagem é o método de partida, começa pelo outro.
    let (setup, _) = screen::setup(|_| Moment { silent: true, ..Default::default() }, good);
    let mut run = Run::new(setup);
    run.until(SECOND);
    assert_eq!(run.first_from(Method::Dda), Some(SECOND / 2));
}

#[test]
fn a_method_this_windows_does_not_have_is_left_out_at_once() {
    for missing in [Method::Wgc, Method::Dda] {
        let (mut setup, _) = setup(good, good);
        let slot = if missing == Method::Wgc { &mut setup.wgc } else { &mut setup.dda };
        *slot = Box::new(|| Err(Error::Capture("não existe neste Windows".into())));
        let mut run = Run::new(setup);
        run.until(5 * SECOND);

        let works = if missing == Method::Wgc { Method::Dda } else { Method::Wgc };
        assert_eq!(run.first_from(works), Some(0));
        assert_eq!(run.shown.len(), 300);
        assert!(run.errors.is_empty());
    }
}

#[test]
fn the_last_good_method_is_the_first_one_used() {
    let (mut setup, _) = setup(good, good);
    setup.config.last_good.insert("DISPLAY1".into(), Method::Dda);
    setup.config.last_good.insert("DISPLAY2".into(), Method::Wgc);
    let mut run = Run::new(setup);
    run.until(SECOND);

    assert_eq!((run.first_from(Method::Dda), run.first_from(Method::Wgc)), (Some(0), None));
    assert!(run.notices.is_empty());
}

/// Critério 15f, com o buraco aparecendo em cada um dos 60 instantes entre duas sondas.
#[test]
fn a_hole_in_the_middle_is_gone_in_two_seconds() {
    for offset in 0..60 {
        // O roteiro é função pura do tempo: quem anda é o começo da gravação.
        let (setup, log) = setup(|at| Moment { hole: at >= 3 * SECOND, ..Default::default() }, good);
        let mut run = Run::new(setup);
        run.index = offset;
        run.until(6 * SECOND);

        let appeared = 3 * SECOND;
        let suspected = log.lock().unwrap().probes.iter().map(|(_, at)| *at).find(|at| *at >= appeared).unwrap();
        let fixed = run.first_from(Method::Dda).unwrap();
        assert!(fixed - suspected <= SECOND, "{} ms depois da suspeita", (fixed - suspected) / 10_000);
        assert!(fixed - appeared <= 2 * SECOND, "{} ms com o buraco", (fixed - appeared) / 10_000);
        assert!(run.shown.iter().filter(|shown| shown.at >= fixed).all(|shown| shown.method == Method::Dda));
        assert_eq!(run.switches(), [(fixed, Method::Dda)]);
        // Nenhum quadro faltou na troca.
        assert_eq!(run.shown.len() as u64, run.index - offset);
    }
}

#[test]
fn a_switch_on_a_still_screen_brings_the_other_picture_right_away() {
    let (setup, _) =
        setup(|at| Moment { hole: at >= 3 * SECOND, still: true, ..Default::default() }, |_| Moment { still: true, ..Default::default() });
    let mut run = Run::new(setup);
    run.until(10 * SECOND);
    let fixed = run.first_from(Method::Dda).unwrap();
    assert!(fixed <= 5 * SECOND);
    assert_eq!(run.switches(), [(fixed, Method::Dda)]);
}

#[test]
fn black_in_both_and_a_flash_in_one_do_not_switch() {
    let black = |at: Tick| Moment { black: (3 * SECOND..9 * SECOND).contains(&at), ..Default::default() };
    let (both, _) = setup(black, black);
    let flash = |at: Tick| Moment { hole: (3 * SECOND..3 * SECOND + SECOND / 5).contains(&at), ..Default::default() };
    let (one, _) = setup(flash, good);
    for setup in [both, one] {
        let mut run = Run::new(setup);
        run.until(12 * SECOND);
        assert_eq!(run.first_from(Method::Dda), None);
        assert!(run.notices.is_empty());
    }
}

#[test]
fn holes_that_come_and_go_switch_once_every_thirty_seconds() {
    let (setup, _) = setup(
        |at| Moment { hole: (3 * SECOND..6 * SECOND).contains(&at), ..Default::default() },
        |at| Moment { hole: at >= 6 * SECOND, ..Default::default() },
    );
    let mut run = Run::new(setup);
    run.until(50 * SECOND);
    let [(first, Method::Dda), (second, Method::Wgc)] = run.switches()[..] else { panic!("{:?}", run.switches()) };
    assert!((30 * SECOND..32 * SECOND).contains(&(second - first)));
}

/// Critério 43: a imagem congelava, e a gravação terminava como certa.
#[test]
fn a_capture_that_goes_quiet_while_the_screen_changes_is_replaced() {
    for offset in [0, 7, 31, 59] {
        let (setup, _) = setup(|at| Moment { silent: at >= 3 * SECOND, ..Default::default() }, good);
        let mut run = Run::new(setup);
        run.index = offset;
        run.until(6 * SECOND);
        let fixed = run.first_from(Method::Dda).unwrap();
        assert!(fixed - 3 * SECOND <= 2 * SECOND, "{} ms parado", (fixed - 3 * SECOND) / 10_000);
        assert_eq!(run.switches(), [(fixed, Method::Dda)]);
    }
}

#[test]
fn a_still_screen_is_not_a_quiet_capture() {
    let still = |at: Tick| Moment { still: at >= 3 * SECOND, ..Default::default() };
    // O outro método enxerga a última mudança um pouco depois.
    let slower = |at: Tick| Moment { still: at >= 3 * SECOND + SECOND / 10, ..Default::default() };
    for other in [still, slower] {
        let (setup, log) = setup(still, other);
        let mut run = Run::new(setup);
        run.until(20 * SECOND);
        assert!(run.notices.is_empty());
        assert!(run.errors.is_empty());
        assert!(log.lock().unwrap().probes.len() <= 2 * 24, "{} sondas", log.lock().unwrap().probes.len());
    }
}

#[test]
fn a_quiet_capture_is_reopened_when_the_person_fixed_the_method() {
    let (mut setup, log) = setup(|at| Moment { silent: (3 * SECOND..8 * SECOND).contains(&at), ..Default::default() }, good);
    setup.config.choice = MethodChoice::Fixed(Method::Wgc);
    let mut run = Run::new(setup);
    run.until(10 * SECOND);

    assert_eq!(run.first_from(Method::Dda), None);
    assert!(run.switches().is_empty());
    assert!(log.lock().unwrap().opened.iter().filter(|method| **method == Method::Wgc).count() > 1);
    // A falha fica à vista do começo ao fim, sem piscar entre "falhou" e "voltou".
    let (first, last) = (run.errors[0], run.errors[run.errors.len() - 1]);
    assert!(first <= 5 * SECOND && last >= 8 * SECOND - SECOND / 10);
    assert_eq!(run.errors.len() as u64, pacing::index_at(last - first, FPS) + 1);
    assert!(run.shown.last().unwrap().at > 9 * SECOND);
}

#[test]
fn a_new_resolution_opens_the_capture_again_and_nobody_notices() {
    let wide = |at: Tick| Moment { size: (at >= 3 * SECOND).then_some((128, 64)), ..Default::default() };
    let (setup, log) = setup(wide, wide);
    let mut run = Run::new(setup);
    run.until(3 * SECOND);
    let opened = log.lock().unwrap().opened.len();
    run.until(6 * SECOND);

    assert!(log.lock().unwrap().opened.len() > opened);
    // O número desenhado não sobrevive à mudança de escala: aqui quem diz o método é o estado.
    assert_eq!(run.switcher.status().method, Some(Method::Wgc));
    assert!(run.notices.is_empty());
    assert!(run.errors.is_empty());
    assert_eq!(run.shown.len(), 360);
}

#[test]
fn three_failures_in_a_row_switch_even_right_after_another_switch() {
    let (setup, _) = setup(
        |at| Moment { hole: (3 * SECOND..5 * SECOND).contains(&at), ..Default::default() },
        |at| Moment { fails: at >= 6 * SECOND, ..Default::default() },
    );
    let mut run = Run::new(setup);
    run.until(9 * SECOND);
    let [(_, Method::Dda), (second, Method::Wgc)] = run.switches()[..] else { panic!("{:?}", run.switches()) };
    assert!(second - 6 * SECOND <= SECOND / 2, "{} ms sem imagem", (second - 6 * SECOND) / 10_000);
    assert!(run.shown.last().unwrap().at > 8 * SECOND);
}

#[test]
fn a_method_that_receives_but_cannot_deliver_is_replaced() {
    let (setup, _) = setup(|at| Moment { broken: at >= 3 * SECOND, ..Default::default() }, good);
    let mut run = Run::new(setup);
    run.until(6 * SECOND);
    let fixed = run.first_from(Method::Dda).unwrap();
    assert!(fixed - 3 * SECOND <= SECOND, "{} ms sem imagem", (fixed - 3 * SECOND) / 10_000);
    assert_eq!(run.switches(), [(fixed, Method::Dda)]);
}

#[test]
fn a_quiet_capture_right_after_a_switch_does_not_wait_thirty_seconds() {
    let (setup, _) = setup(
        |at| Moment { hole: (3 * SECOND..5 * SECOND).contains(&at), ..Default::default() },
        |at| Moment { silent: at >= 6 * SECOND, ..Default::default() },
    );
    let mut run = Run::new(setup);
    run.until(12 * SECOND);
    let [(_, Method::Dda), (second, Method::Wgc)] = run.switches()[..] else { panic!("{:?}", run.switches()) };
    assert!(second - 6 * SECOND <= 3 * SECOND, "{} ms parado", (second - 6 * SECOND) / 10_000);
    assert!(run.shown.last().unwrap().at > 11 * SECOND);
}

#[test]
fn with_both_methods_failing_it_keeps_trying_without_opening_at_every_frame() {
    let locked = |at: Tick| Moment { fails: (3 * SECOND..13 * SECOND).contains(&at), ..Default::default() };
    let (setup, log) = setup(locked, locked);
    let mut run = Run::new(setup);
    run.until(15 * SECOND);

    assert_eq!(run.errors.first(), Some(&(3 * SECOND)));
    assert!(run.shown.iter().any(|shown| shown.at > 13 * SECOND));
    assert!(run.shown.iter().find(|shown| shown.at > 3 * SECOND).unwrap().at <= 13 * SECOND + SECOND / 2);
    let opened = log.lock().unwrap().opened.len();
    assert!(opened <= 2 * 45, "{opened} aberturas em 10 s");
}

#[test]
fn another_resolution_fits_in_the_size_of_the_video() {
    // A tela passa de 4:3 para 2:1: sobra uma faixa em cima e outra embaixo.
    let (setup, _) = setup(
        |at| Moment { size: (at >= 3 * SECOND).then_some((128, 64)), ..Default::default() },
        |at| Moment { size: (at >= 3 * SECOND).then_some((128, 64)), ..Default::default() },
    );
    let mut run = Run::new(setup);
    run.until(3 * SECOND);
    let frame = run.switcher.latest(3 * SECOND).unwrap().unwrap();
    let Frame { width, height, image: Image::Nv12(bytes), .. } = frame else { panic!("a imagem encaixada vem em NV12") };
    assert_eq!((width, height, bytes.len()), (64, 48, 64 * 48 * 3 / 2));
    let line = |row: usize| &bytes[row * 64..][..64];
    assert!([0, 7, 40, 47].iter().all(|&row| line(row).iter().all(|&luma| luma == 16)));
    // No tom de fundo do quadro numerado não há preto.
    assert!([30, 39].iter().all(|&row| line(row).iter().all(|&luma| luma > 16)));
    assert_eq!(run.switcher.size(), SIZE);
}

#[test]
fn the_person_can_fix_a_method_and_go_back() {
    let (setup, _) =
        setup(|_| Moment { still: true, ..Default::default() }, |at| Moment { still: true, hole: at >= 2 * SECOND, ..Default::default() });
    let mut run = Run::new(setup);
    run.until(SECOND);
    run.switcher.select(MethodChoice::Fixed(Method::Dda));
    run.until(8 * SECOND);

    // Tela parada: a imagem do método pedido aparece assim mesmo.
    assert!(run.first_from(Method::Dda).unwrap() <= SECOND + SECOND / 10);
    assert_eq!(run.switches().len(), 1);
    let status = run.switcher.status();
    assert_eq!((status.method, status.choice), (Some(Method::Dda), MethodChoice::Fixed(Method::Dda)));
    // O buraco é mostrado, e a escolha da pessoa vale mais.
    assert_eq!(status.verdict, Verdict::Hole);

    run.switcher.select(MethodChoice::Auto);
    run.until(10 * SECOND);
    assert_eq!(run.switches().last().unwrap().1, Method::Wgc);
    assert_eq!(run.switcher.status().method, Some(Method::Wgc));
}

#[test]
fn protected_content_is_told_once_and_does_not_switch() {
    let (mut setup, _) = setup(
        |at| Moment { hole: at >= 3 * SECOND, ..Default::default() },
        |at| Moment { protected: at >= 3 * SECOND, ..Default::default() },
    );
    let mut calls = 0;
    setup.protected_windows = Box::new(move || {
        calls += 1;
        if calls > 7 { vec!["Cofre".into()] } else { Vec::new() }
    });
    let mut run = Run::new(setup);
    run.until(12 * SECOND);

    assert_eq!(run.first_from(Method::Dda), None);
    let notices: Vec<_> = run.notices.iter().map(|(_, notice)| notice.clone()).collect();
    assert_eq!(notices, [Notice::ProtectedContent { window: "Cofre".into() }]);
    assert_eq!(run.switcher.status().verdict, Verdict::Protected);
}

/// Entre uma gravação e outra ninguém pede quadro, e o que ficou na fila é imagem velha.
#[test]
fn a_new_recording_opens_and_compares_again() {
    let (setup, log) = setup(|at| Moment { hole: at >= 100 * SECOND, ..Default::default() }, good);
    let mut run = Run::new(setup);
    run.until(3 * SECOND);
    let opened = log.lock().unwrap().opened.len();
    run.shown.clear();
    run.index = 200 * u64::from(FPS);
    run.until(202 * SECOND);

    assert_eq!(log.lock().unwrap().opened.len(), opened + 2);
    assert_eq!(run.first_from(Method::Wgc), None);
    assert!(run.first_from(Method::Dda).unwrap() - 200 * SECOND <= SECOND / 2);
}

#[test]
fn without_probes_only_the_chosen_method_is_opened() {
    let (mut setup, log) = setup(|at| Moment { hole: true, ..good(at) }, good);
    setup.limits.probe_every = 0;
    let mut run = Run::new(setup);
    run.until(5 * SECOND);
    assert_eq!(run.shown.len(), 300);
    assert_eq!(log.lock().unwrap().opened, [Method::Wgc]);
    assert!(log.lock().unwrap().probes.is_empty());
}
