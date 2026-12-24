use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};

use tempfile::TempDir;

use super::*;
use crate::{
    fake::{self, FakeWorld, Serve},
    state::Installed,
};

const LONG: Duration = Duration::from_secs(3600);

/// Um programa aberto numa pasta que continua existindo depois de fechá-lo.
struct Bench {
    fake: FakeWorld,
    folder: TempDir,
    wakes: Arc<AtomicUsize>,
    center: DriverCenter,
}

impl Bench {
    fn new(driver: &str) -> Self {
        Self::with(driver, fake::pace())
    }

    fn with(driver: &str, pace: Pace) -> Self {
        let (fake, folder, wakes) = (FakeWorld::new(driver), tempfile::tempdir().unwrap(), Arc::default());
        let center = Self::open(&fake, folder.path(), &wakes, pace);
        Self { fake, folder, wakes, center }
    }

    fn open(fake: &FakeWorld, folder: &Path, wakes: &Arc<AtomicUsize>, pace: Pace) -> DriverCenter {
        let wakes = wakes.clone();
        let wake = Box::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        });
        DriverCenter::with(fake.world(pace), folder.join("driver"), wake)
    }

    fn reopen(&mut self) {
        self.center = Self::open(&self.fake, self.folder.path(), &self.wakes, fake::pace());
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join("driver").join(name)
    }

    fn installer(&self) -> PathBuf {
        self.file("nvidia-621.47.exe")
    }

    fn partial(&self) -> PathBuf {
        self.file("nvidia-621.47.exe.partial")
    }

    fn wait(&self, what: &str, is_done: impl Fn(&State) -> bool) -> State {
        until(what, || is_done(&self.center.state()));
        self.center.state()
    }

    /// Procura e espera a resposta.
    fn check(&self) -> State {
        self.center.check();
        self.wait("a busca", |state| *state != State::Checking)
    }

    /// Procura, baixa e espera o fim.
    fn download(&self) -> State {
        assert!(matches!(self.check(), State::Available { .. }));
        self.center.download();
        self.wait("o download", |state| !matches!(state, State::Downloading { .. } | State::Verifying { .. }))
    }

    /// Espera mais tantas buscas automáticas inteiras.
    fn searches(&self, more: usize) {
        // Uma a mais: a anterior a ela já terminou.
        let wanted = self.fake.net.searches() + more + 1;
        until("a busca automática", || self.fake.net.searches() >= wanted);
    }
}

fn until(what: &str, is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what} não aconteceu");
        thread::sleep(Duration::from_millis(1));
    }
}

fn reason(state: State) -> String {
    let State::Failed { reason, page } = state else { panic!("{state:?}") };
    assert!(page.starts_with("https://www.nvidia.com/pt-br/drivers/"));
    reason
}

#[test]
fn the_newest_driver_has_nothing_to_download() {
    for driver in ["621.47", "622.00"] {
        let bench = Bench::new(driver);
        assert_eq!(bench.center.state(), State::Idle);
        let State::UpToDate { installed, release } = bench.check() else { panic!() };
        assert_eq!(installed, Installed { card: "GeForce RTX 5070 Ti".into(), version: driver.into() });
        assert_eq!(release.version, "621.47");
        // Fora de hora.
        bench.center.download();
        bench.center.install();
        bench.center.cancel();
        assert!(matches!(bench.center.state(), State::UpToDate { .. }));
    }
}

#[test]
fn a_new_driver_is_downloaded_verified_and_opened() {
    let bench = Bench::new("620.99");
    fs::create_dir_all(bench.file("")).unwrap();
    fs::write(bench.file("nvidia-620.99.exe"), b"o anterior").unwrap();
    assert!(matches!(bench.download(), State::Ready { .. }));
    assert_eq!(fs::read(bench.installer()).unwrap(), bench.fake.net.file);
    assert!(!bench.partial().exists() && !bench.file("nvidia-620.99.exe").exists());
    assert!(bench.fake.launcher.launched.lock().unwrap().is_empty());

    bench.center.install();
    bench.wait("o instalador", |state| matches!(state, State::Installing { .. }));
    until("a abertura", || *bench.fake.launcher.launched.lock().unwrap() == [bench.installer()]);
    bench.center.cancel();
    assert!(matches!(bench.center.state(), State::Installing { .. }));

    bench.fake.machine.install("621.47");
    assert!(matches!(bench.check(), State::UpToDate { .. }));
    assert!(bench.wakes.load(Ordering::SeqCst) > 5);
}

#[test]
fn a_downloaded_driver_is_ready_after_reopening() {
    let mut bench = Bench::new("620.99");
    bench.download();
    bench.reopen();
    assert!(matches!(bench.check(), State::Ready { .. }));
}

#[test]
fn no_card_an_unknown_card_and_a_strange_answer() {
    let bench = Bench::new("620.99");
    *bench.fake.machine.0.lock().unwrap() = None;
    assert_eq!(bench.check(), State::Unsupported);
    assert_eq!(bench.fake.net.searches(), 0);

    let mut computer = fake::computer("620.99");
    computer.card = "GeForce RTX 9999".into();
    *bench.fake.machine.0.lock().unwrap() = Some(computer);
    assert!(reason(bench.check()).contains("GeForce RTX 9999"));

    bench.fake.machine.install("620.99");
    *bench.fake.net.answer.lock().unwrap() = Some("<html>manutenção</html>".into());
    assert!(reason(bench.check()).contains("inesperado"));
    bench.fake.net.unplug();
    assert!(reason(bench.check()).contains("internet"));
    bench.fake.net.publish("621.47");
    assert!(matches!(bench.check(), State::Available { .. }));
}

#[test]
fn a_dropped_download_goes_on_by_itself() {
    let bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::DropAfter(300), Serve::Down, Serve::Down, Serve::DropAfter(200), Serve::Down, Serve::All]);
    assert!(matches!(bench.download(), State::Ready { .. }));
    assert_eq!(*bench.fake.net.opened.lock().unwrap(), [0, 299, 299, 299, 498, 498]);
}

#[test]
fn a_download_that_gave_up_resumes_after_reopening() {
    let mut bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::DropAfter(400), Serve::Down, Serve::Down, Serve::Down]);
    assert!(reason(bench.download()).contains("internet"));
    assert_eq!(fs::read(bench.partial()).unwrap(), bench.fake.net.file[..400]);

    bench.reopen();
    bench.fake.net.opened.lock().unwrap().clear();
    assert!(matches!(bench.download(), State::Ready { .. }));
    assert_eq!(*bench.fake.net.opened.lock().unwrap(), [399]);
}

#[test]
fn a_whole_file_waiting_for_the_check_is_not_downloaded_again() {
    let bench = Bench::new("620.99");
    fs::create_dir_all(bench.file("")).unwrap();
    fs::write(bench.partial(), &bench.fake.net.file).unwrap();
    assert!(matches!(bench.download(), State::Ready { .. }));
    assert_eq!(*bench.fake.net.opened.lock().unwrap(), [999]);
}

#[test]
fn a_server_that_ignores_the_piece_starts_over() {
    let bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::DropAfter(400), Serve::FromZero]);
    assert!(matches!(bench.download(), State::Ready { .. }));
    assert_eq!(fs::read(bench.installer()).unwrap(), bench.fake.net.file);
}

#[test]
fn a_file_of_the_wrong_size_is_deleted() {
    // Mandou mais do que disse, e mudou de tamanho entre um pedaço e outro.
    for serves in [vec![Serve::Claim(999)], vec![Serve::DropAfter(400), Serve::Claim(2000)]] {
        let bench = Bench::new("620.99");
        bench.fake.net.serve(serves);
        assert!(reason(bench.download()).contains("tamanho errado"));
        assert!(!bench.partial().exists() && !bench.installer().exists());
    }
}

#[test]
fn a_file_without_the_signature_is_deleted() {
    let bench = Bench::new("620.99");
    *bench.fake.seal.accepts.lock().unwrap() = false;
    assert!(reason(bench.download()).contains("assinatura"));
    assert!(!bench.partial().exists() && !bench.installer().exists());
}

#[test]
fn the_signature_is_checked_again_before_opening() {
    let bench = Bench::new("620.99");
    bench.download();
    fs::write(bench.installer(), b"trocado").unwrap();
    bench.center.install();
    assert!(reason(bench.wait("a recusa", |state| matches!(state, State::Failed { .. }))).contains("assinatura"));
    assert!(!bench.installer().exists() && bench.fake.launcher.launched.lock().unwrap().is_empty());

    // Sumiu da pasta.
    assert!(matches!(bench.download(), State::Ready { .. }));
    fs::remove_file(bench.installer()).unwrap();
    bench.center.install();
    assert!(reason(bench.wait("a recusa", |state| matches!(state, State::Failed { .. }))).contains("não está mais"));
}

#[test]
fn saying_no_to_windows_goes_back_to_ready() {
    let bench = Bench::new("620.99");
    bench.download();
    *bench.fake.launcher.refuses.lock().unwrap() = true;
    for times in 1..=2 {
        bench.center.install();
        until("o pedido", || bench.fake.launcher.launched.lock().unwrap().len() == times);
        bench.wait("a volta", |state| matches!(state, State::Ready { .. }));
    }
    assert!(bench.installer().exists());
}

#[test]
fn canceling_goes_back_at_once_and_keeps_the_piece() {
    let bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::Endless]);
    let available = bench.check();
    bench.center.download();
    bench.center.download();
    bench.center.check();
    bench.wait("o começo", |state| matches!(state, State::Downloading { received: 100.., .. }));
    bench.center.cancel();
    assert_eq!(bench.center.state(), available);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(bench.center.state(), available);
    assert!(fs::metadata(bench.partial()).unwrap().len() >= 100);
    assert_eq!(bench.fake.net.opened.lock().unwrap().len(), 1);
}

#[test]
fn the_screen_is_not_called_at_every_block() {
    let bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::Endless]);
    bench.check();
    bench.center.download();
    bench.wait("o começo", |state| matches!(state, State::Downloading { received: 1.., .. }));
    let (before, start) = (bench.wakes.load(Ordering::SeqCst), Instant::now());
    thread::sleep(Duration::from_millis(500));
    let wakes = bench.wakes.load(Ordering::SeqCst) - before;
    let most = start.elapsed().as_millis() / 100 + 1;
    assert!(wakes >= 1 && wakes as u128 <= most, "{wakes} de {most}");
}

#[test]
fn the_automatic_search_tells_each_version_once() {
    let mut bench = Bench::new("620.99");
    assert_eq!(bench.center.take_news(), None);
    bench.center.watch();
    bench.center.watch();
    bench.searches(2);
    assert!(matches!(bench.center.state(), State::Available { .. }));
    assert_eq!(bench.center.take_news().unwrap().version, "621.47");
    bench.searches(2);
    assert_eq!(bench.center.take_news(), None);

    bench.reopen();
    bench.center.watch();
    bench.searches(2);
    assert_eq!(bench.center.take_news(), None);
    bench.fake.net.publish("621.60");
    bench.searches(2);
    assert_eq!(bench.center.take_news().unwrap().version, "621.60");
    // Só consultou.
    assert!(bench.fake.net.opened.lock().unwrap().is_empty() && bench.fake.launcher.launched.lock().unwrap().is_empty());
}

#[test]
fn news_nobody_took_come_back_and_a_broken_file_counts_as_never() {
    let mut bench = Bench::new("620.99");
    for _ in 0..2 {
        bench.center.watch();
        bench.searches(1);
        bench.reopen();
    }
    fs::create_dir_all(bench.file("")).unwrap();
    fs::write(bench.file("avisado.txt"), [0xFF, 0, 0x33]).unwrap();
    bench.reopen();
    bench.center.watch();
    bench.searches(1);
    assert_eq!(bench.center.take_news().unwrap().version, "621.47");
    assert_eq!(fs::read(bench.file("avisado.txt")).unwrap(), b"621.47");
}

#[test]
fn news_wake_the_screen_only_once() {
    let bench = Bench::new("620.99");
    bench.center.watch();
    bench.searches(1);
    let wakes = bench.wakes.load(Ordering::SeqCst);
    // O estado mudou e chegou a novidade.
    assert!((1..=2).contains(&wakes), "{wakes}");
    bench.searches(3);
    assert_eq!(bench.wakes.load(Ordering::SeqCst), wakes);
}

#[test]
fn an_updated_computer_gets_no_news() {
    let bench = Bench::new("621.47");
    bench.center.watch();
    bench.searches(2);
    assert_eq!(bench.center.take_news(), None);
    assert!(matches!(bench.center.state(), State::UpToDate { .. }));

    // Novidade que ninguém viu antes de o driver ser instalado por fora.
    bench.fake.net.publish("621.60");
    bench.searches(2);
    bench.fake.machine.install("621.60");
    bench.searches(2);
    assert_eq!(bench.center.take_news(), None);
}

#[test]
fn without_internet_the_automatic_search_fails_in_silence() {
    let bench = Bench::new("620.99");
    bench.fake.net.unplug();
    bench.center.watch();
    bench.searches(2);
    assert_eq!((bench.center.state(), bench.wakes.load(Ordering::SeqCst)), (State::Idle, 0));
    bench.fake.net.publish("621.47");
    bench.searches(2);
    assert!(matches!(bench.center.state(), State::Available { .. }));

    // Só a pessoa vê a falha.
    bench.fake.net.unplug();
    bench.searches(2);
    assert!(matches!(bench.center.state(), State::Available { .. }));
    assert!(reason(bench.check()).contains("internet"));
}

#[test]
fn a_failure_comes_back_sooner_and_a_success_waits_the_long_time() {
    let bench = Bench::with("620.99", Pace { every: LONG, ..fake::pace() });
    bench.fake.net.unplug();
    bench.center.watch();
    bench.searches(2);
    bench.fake.net.publish("621.47");
    bench.wait("a busca", |state| matches!(state, State::Available { .. }));
    let searches = bench.fake.net.searches();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(bench.fake.net.searches(), searches);
}

#[test]
fn the_automatic_search_stays_out_of_the_way() {
    let bench = Bench::new("620.99");
    bench.fake.net.serve([Serve::Endless]);
    bench.check();
    bench.center.download();
    bench.wait("o começo", |state| matches!(state, State::Downloading { received: 1.., .. }));
    let searches = bench.fake.net.searches();
    bench.center.watch();
    thread::sleep(Duration::from_millis(100));
    assert!(matches!(bench.center.state(), State::Downloading { .. }));
    assert_eq!(bench.fake.net.searches(), searches);

    // O pedaço de mentira não é o começo do arquivo de verdade.
    bench.center.cancel();
    fs::remove_file(bench.partial()).unwrap();

    // Com o instalador aberto, só interessa saber que ele terminou.
    assert!(matches!(bench.download(), State::Ready { .. }));
    bench.center.install();
    bench.wait("o instalador", |state| matches!(state, State::Installing { .. }));
    bench.searches(2);
    assert!(matches!(bench.center.state(), State::Installing { .. }));
    bench.fake.machine.install("621.47");
    bench.wait("o fim", |state| matches!(state, State::UpToDate { .. }));
}

#[test]
fn dropping_ends_every_thread_at_once() {
    // Uma espera de uma hora e um download em curso.
    let bench = Bench::with("620.99", Pace { first: LONG, ..fake::pace() });
    bench.fake.net.serve([Serve::Endless]);
    bench.center.watch();
    bench.check();
    bench.center.download();
    bench.wait("o começo", |state| matches!(state, State::Downloading { received: 1.., .. }));

    let Bench { fake, wakes, center, folder } = bench;
    let start = Instant::now();
    drop(center);
    let calls = wakes.load(Ordering::SeqCst);
    // Sobra só o cabo deste teste.
    until("o fim das threads", || fake.net.users() == 0);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    // Uma chamada pode ter começado antes de largar.
    assert!(wakes.load(Ordering::SeqCst) <= calls + 1);
    drop(folder);
}

#[test]
#[ignore = "usa a internet e precisa de placa NVIDIA; só consulta"]
fn the_real_world_answers() {
    let folder = tempfile::tempdir().unwrap();
    let center = DriverCenter::new(folder.path().join("driver"), || {});
    center.check();
    until("a busca", || center.state() != State::Checking);
    println!("{:?}", center.state());
    assert!(matches!(center.state(), State::UpToDate { .. } | State::Available { .. }));
    assert!(!folder.path().join("driver").exists());
}
