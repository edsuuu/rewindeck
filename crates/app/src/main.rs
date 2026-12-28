//! O aplicativo da sobreposição.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod change;
mod clips;
mod demo;
mod desk;
#[cfg(windows)]
mod driver;
mod film;
#[cfg(windows)]
mod filmstrip;
mod hotkeys;
mod icon;
mod journal;
mod library;
mod log;
mod notice_demo;
mod overlay;
mod places;
mod rescue;
mod settings;
mod shell;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod system;
mod tray;
mod update;

use std::{
    env, fs,
    fs::File,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

use clap::{Parser, ValueEnum};
use eframe::{
    NativeOptions,
    egui::{Context, ViewportBuilder, ViewportId, vec2},
};
use rewindeck_core::{
    contract::{self, Backdrop, Config, Corner, Notice, Request, Tick},
    text::Language,
};
use rewindeck_ui::{
    Driver, DriverState, Player, Startup,
    demo::{self as mock, DemoDriver, DemoPlayer, DemoStartup},
    theme,
};
#[cfg(windows)]
use rewindeck_update::Curl;
use rewindeck_update::Updater;

use crate::{
    bridge::{Bridge, Command, Game, Monitor, NewEngine, Setup},
    clips::{ClipMaker, Cut},
    desk::DeskWindow,
    film::Film,
    journal::LogJournal,
    library::Trash,
    overlay::{App, Counter, News, Parts, SMOKE_FRAMES, TITLE, Wish},
    places::Places,
    rescue::Rescue,
    settings::Settings,
    shell::{AppShell, TurnOnNvFbc},
    update::{Back, Updates},
};

const NAME: &str = "Rewindeck";
/// Quanto o substituto espera o processo que quebrou terminar.
const REPLACING: Duration = Duration::from_secs(30);
/// Quanto o Windows leva para arrumar as janelas depois de uma troca de monitor.
#[cfg(windows)]
const SETTLING: Duration = Duration::from_millis(500);

#[derive(Parser)]
#[command(name = "rewindeck", version, about = "Grava a tela e salva o que já aconteceu")]
struct Options {
    /// Usa uma cena desenhada no lugar da tela, do som e da placa. Fora do Windows é sempre assim
    #[arg(long)]
    demo: bool,
    /// Demonstra em ciclo o flip 3D e os três tamanhos de aviso, sem captura real
    #[arg(long, conflicts_with_all = ["film", "smoke"])]
    notice_demo: bool,
    /// Pasta de ajustes, vídeos e temporários da demonstração. Sem a opção, uma pasta temporária
    #[arg(long, value_name = "PASTA")]
    data: Option<PathBuf>,
    /// Roda a sessão roteirizada da demonstração e guarda os quadros da janela nesta pasta
    #[arg(long, value_name = "PASTA")]
    film: Option<PathBuf>,
    /// Abre as janelas com a demonstração, desenha 60 quadros e sai
    #[arg(long)]
    smoke: bool,
    /// Quem abriu foi a tarefa do Windows, que já cuidou de ser administrador
    #[arg(long, hide = true)]
    from_task: bool,
    /// Entra no lugar de um processo que perdeu a placa de vídeo, quando ele soltar a trava
    #[arg(long, hide = true)]
    again: bool,
    #[cfg(windows)]
    #[command(subcommand)]
    errand: Option<startup::Errand>,
    /// Quem desenha a interface, no lugar do que está nos ajustes
    #[arg(long, value_enum)]
    renderer: Option<Renderer>,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Renderer {
    Glow,
    Wgpu,
}

impl Options {
    fn is_demo(&self) -> bool {
        self.demo || self.notice_demo || self.smoke || self.film.is_some() || !cfg!(windows)
    }

    /// A demonstração cabe numa janela comum. O `--smoke` abre as janelas de verdade.
    fn is_staged(&self) -> bool {
        self.notice_demo || self.film.is_some() || (!cfg!(windows) && !self.smoke)
    }
}

fn main() -> ExitCode {
    let options = Options::parse();
    #[cfg(windows)]
    if let Some(errand) = options.errand {
        return match errand.run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("{reason}");
                if !errand.is_silent() {
                    complain(reason);
                }
                ExitCode::FAILURE
            }
        };
    }
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            tracing::error!("{reason}");
            eprintln!("{reason}");
            if !options.is_demo() {
                complain(reason);
            }
            ExitCode::FAILURE
        }
    }
}

fn complain(reason: String) {
    rfd::MessageDialog::new().set_title(NAME).set_description(reason).set_level(rfd::MessageLevel::Warning).show();
}

fn run(options: &Options) -> Result<(), String> {
    #[cfg(windows)]
    {
        use rewindeck_win::device::{OLDEST_BUILD, windows_build};
        let build = windows_build();
        if build < OLDEST_BUILD {
            return Err(contract::Error::OldWindows(build).to_string());
        }
    }
    let places = match &options.data {
        Some(folder) => Places::inside(folder),
        None if options.is_demo() => Places::inside(&env::temp_dir().join("rewindeck-demo")),
        None => Places::system().ok_or("O Windows não disse onde fica a pasta desta pessoa.")?,
    };
    if let Err(error) = log::start(&places.logs) {
        eprintln!("sem registro em arquivo: {error}");
    }
    // Presa até o fim. Se o processo morre, o sistema solta.
    #[allow(unused_mut)]
    let mut only = only_instance(&places.local)?;
    let since = Instant::now();
    while options.again && only.is_none() && since.elapsed() < REPLACING {
        thread::sleep(Duration::from_millis(100));
        only = only_instance(&places.local)?;
    }
    #[cfg(windows)]
    if only.is_some() && !options.from_task && !options.again && !options.is_demo() && options.data.is_none() {
        // Quem abre de verdade é a tarefa, e ela precisa da trava.
        drop(only.take());
        match startup::AdminStartup::new() {
            Ok(startup) if startup.hand_over() => return Ok(()),
            Ok(_) => {}
            Err(error) => tracing::warn!("{error}"),
        }
        only = only_instance(&places.local)?;
    }
    let Some(_only) = only else {
        // Quem abre pelo ícone com o programa já na bandeja quer ver a janela.
        #[cfg(windows)]
        if !options.is_demo() && rewindeck_win::instance::Doorbell::new(DOORBELL).ring() {
            return Ok(());
        }
        return Err("O Rewindeck já está aberto. Use o atalho da sobreposição ou o ícone perto do relógio.".into());
    };
    if let Some(folder) = &options.film {
        film::prepare(folder)?;
    }

    let rescue = Rescue::default();
    if !options.is_demo() {
        rescue.arm();
    }

    let (mut config, notice) = Settings::new(&places.settings).load();
    if options.is_demo() {
        config.fps = config.fps.min(30);
        config.replay_on = false;
    }
    let wanted = match options.renderer {
        Some(Renderer::Glow) => contract::Renderer::Glow,
        Some(Renderer::Wgpu) => contract::Renderer::Wgpu,
        None => config.look.renderer,
    };
    let other = if wanted == contract::Renderer::Glow { contract::Renderer::Wgpu } else { contract::Renderer::Glow };
    let failure = Arc::new(Mutex::new(None));
    let open = |renderer| open_window(options, renderer, &places, &config, notice.clone(), &failure, &rescue);
    let opened = open(wanted).or_else(|error| {
        if options.renderer.is_some() {
            return Err(error);
        }
        // Um desenho que não abre neste computador não pode deixar a pessoa sem o programa.
        tracing::error!("a janela não abriu com {wanted:?}: {error}");
        open(other)
    });
    opened.map_err(|error| format!("A janela não abriu: {error}"))?;
    let failure = failure.lock().unwrap_or_else(PoisonError::into_inner).take();
    failure.map_or(Ok(()), Err)
}

/// Por onde a segunda abertura chama a primeira.
#[cfg(windows)]
const DOORBELL: &str = "Rewindeck.Abrir";

fn only_instance(folder: &Path) -> Result<Option<File>, String> {
    let lock = || {
        fs::create_dir_all(folder)?;
        File::options().write(true).create(true).truncate(false).open(folder.join("rewindeck.lock"))
    };
    let file = lock().map_err(|error| format!("A pasta de dados do Rewindeck não abriu: {error}"))?;
    Ok(file.try_lock().is_ok().then_some(file))
}

fn open_window(
    options: &Options,
    renderer: contract::Renderer,
    places: &Places,
    config: &Config,
    notice: Option<Notice>,
    failure: &Arc<Mutex<Option<String>>>,
    rescue: &Rescue,
) -> eframe::Result {
    let window = ViewportBuilder::default().with_title(TITLE).with_icon(desk::icon()).with_active(false);
    let viewport = if options.is_staged() {
        // Num monitor de alta densidade são 1920 × 1080 pixels.
        let window = window
            .with_inner_size(vec2(960.0, 540.0))
            .with_resizable(options.film.is_none())
            .with_maximized(options.notice_demo)
            .with_active(options.notice_demo);
        // Coberta por outra janela, ela para de desenhar, e o macOS ainda tira o processador do programa.
        if options.film.is_some() { window.with_always_on_top() } else { window }
    } else {
        window
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_transparent(config.look.backdrop == Backdrop::Transparent)
    };
    let renderer = match renderer {
        contract::Renderer::Glow => eframe::Renderer::Glow,
        contract::Renderer::Wgpu => eframe::Renderer::Wgpu,
    };
    let native = NativeOptions { viewport, renderer, ..Default::default() };
    let (places, config, failure, rescue) = (places.clone(), config.clone(), failure.clone(), rescue.clone());
    let (demo, staged, smoke, film) = (options.is_demo(), options.is_staged(), options.smoke, options.film.clone());
    let notice_demo = options.notice_demo;
    eframe::run_native(
        NAME,
        native,
        Box::new(move |creation| {
            theme::install(&creation.egui_ctx);
            rescue.watch(creation);
            #[cfg(windows)]
            if let Some(window) = creation.winit_window() {
                use winit::platform::windows::WindowExtWindows;
                // É o que deixa a linha fina no topo e a sombra em volta da janela.
                window.set_undecorated_shadow(false);
            }
            #[cfg(windows)]
            {
                // Parada e escondida, a janela não desenharia nada, e ficaria no monitor antigo.
                let context = creation.egui_ctx.clone();
                rewindeck_win::window::when_monitors_change(move || context.request_repaint_after_for(SETTLING, ViewportId::ROOT));
            }
            let hole = Arc::new(AtomicBool::new(false));
            let Pieces { new_engine, game, monitor, player, trash, counter, cut, driver, news, startup, updater } =
                Pieces::new(demo, hole.clone(), &places, &creation.egui_ctx);
            let wake = creation.egui_ctx.clone();
            let bridge = Bridge::start(Setup {
                places: places.clone(),
                settings: (config.clone(), notice),
                new_engine,
                game,
                monitor,
                wake: Box::new(move || wake.request_repaint()),
            });
            if smoke {
                let mut config = config.clone();
                config.indicators.fps = Some(Corner::TopRight);
                bridge.send(Command::Request(Request::Apply(Box::new(config))));
                bridge.send(Command::Request(Request::ReplayOn));
            }
            let (sender, wishes) = mpsc::channel();
            let context = creation.egui_ctx.clone();
            let wish = move |wish: Wish| {
                // A janela que escuta vive até o fim do programa.
                let _ = sender.send(wish);
                context.request_repaint();
            };
            // Atalho global e ícone mexem no computador inteiro, e a demonstração não tem esse direito.
            let press = wish.clone();
            let registry = (!demo).then(|| hotkeys::Registry::new(move |action| press(Wish::Act(action))));
            #[cfg(windows)]
            if !demo {
                let open = wish.clone();
                let bell = rewindeck_win::instance::Doorbell::new(DOORBELL).listen(move || open(Wish::Open));
                bell.unwrap_or_else(|error| tracing::error!("abrir pelo ícone: {error}"));
            }
            let quit = wish.clone();
            let goodbye = wish.clone();
            let leave = move || goodbye(Wish::Quit);
            let nvfbc: TurnOnNvFbc = Arc::new(move || {
                #[cfg(windows)]
                if !demo {
                    startup::ask_for_nvfbc()?;
                    quit(Wish::Quit);
                    return Ok(());
                }
                let _ = &quit;
                Err("A demonstração não mexe no driver.".into())
            });
            // Só depois da trava: antes dela, o programa que fecha ainda está aqui.
            let (back, updated) = (!demo).then(|| Back::take(&places.local)).flatten().unzip();
            let updates = Updates::new(updater, open_update, Box::new(leave), places.local.clone(), updated == Some(false));
            let tray = (!demo).then(|| tray(config.look.language, wish));
            let shell = |viewport| AppShell::new(creation, viewport, places.clone(), config.clone(), player(), trash, nvfbc.clone());
            let context = creation.egui_ctx.clone();
            let wake = Arc::new(move || context.request_repaint_of(desk::viewport()));
            let desk = DeskWindow::new(desk::Parts {
                shell: shell(desk::viewport()),
                maker: ClipMaker::new(cut, places.clone(), wake),
                driver,
                journal: LogJournal::new(places.logs.clone()),
                startup,
                updates,
                back,
                commands: bridge.sender(),
            });
            Ok(Box::new(App::new(Parts {
                bridge,
                shell: shell(ViewportId::ROOT),
                desk,
                news,
                registry: registry.and_then(|registry| registry.inspect_err(|error| tracing::error!("atalhos: {error}")).ok()),
                _tray: tray.and_then(|tray| tray.inspect_err(|error| tracing::error!("ícone da bandeja: {error}")).ok()),
                wishes,
                rescue,
                counter,
                staged,
                demo,
                notice_demo,
                nvidia: !demo && on_nvidia(&config),
                film: film.map(|folder| Film::new(folder, hole)),
                frames_left: smoke.then_some(SMOKE_FRAMES),
                failure,
            })))
        }),
    )
}

/// Se o monitor gravado está numa placa NVIDIA, onde o automático começa pelo NvFBC.
#[cfg_attr(not(windows), allow(unused_variables))]
fn on_nvidia(config: &Config) -> bool {
    #[cfg(windows)]
    {
        let name = system::chosen_monitor(config.monitor.as_ref()).map(|display| display.name);
        rewindeck_win::device::find(name.as_deref()).is_ok_and(|(adapter, _)| adapter.nvidia)
    }
    #[cfg(not(windows))]
    false
}

fn tray(language: Language, wish: impl Fn(Wish) + Send + Sync + Clone + 'static) -> Result<tray_icon::TrayIcon, String> {
    let click = move |click| wish(if click == tray::Click::Open { Wish::Open } else { Wish::Quit });
    tray::new(language, click).map_err(|error| error.to_string())
}

/// Onde baixar as versões novas: junto do programa, em Arquivos de Programas, onde só um administrador escreve. `None`: esta cópia
/// não veio do instalador, ou não tem como trocar a si mesma.
#[cfg(windows)]
fn update_folder(places: &Places, startup: &dyn Startup) -> Option<PathBuf> {
    let usual = Places::system().is_some_and(|system| system.local == places.local);
    let able = usual && startup.is_on().is_some() && rewindeck_win::elevation::is_elevated();
    able.then(|| env::current_exe().ok().map(|program| program.with_file_name("update"))).flatten()
}

fn open_update(installer: &Path) -> Result<(), String> {
    #[cfg(windows)]
    return startup::ask_for_update(installer);
    #[cfg(not(windows))]
    Err(format!("{} não se instala sozinho neste sistema.", installer.display()))
}

/// O que muda entre o computador de verdade e a demonstração.
struct Pieces {
    new_engine: NewEngine,
    game: Game,
    monitor: Monitor,
    /// A sobreposição e a janela têm um tocador cada uma.
    player: Box<dyn Fn() -> Box<dyn Player>>,
    trash: Trash,
    counter: Option<Counter>,
    cut: Cut,
    driver: Box<dyn Driver>,
    news: News,
    startup: Box<dyn Startup>,
    updater: Option<Updater>,
}

impl Pieces {
    #[cfg_attr(not(windows), allow(unused_variables))]
    fn new(demo: bool, hole: Arc<AtomicBool>, places: &Places, context: &Context) -> Self {
        #[cfg(windows)]
        if !demo {
            return Self::real(places, context);
        }
        debug_assert!(demo, "só o Windows tem captura de verdade");
        let mut news = Some(mock::release().version);
        let available = DriverState::Available { installed: mock::installed(), release: mock::release() };
        Self {
            new_engine: demo::new_engine(demo::SIZE, hole),
            game: Arc::new(|| Some("Estrada Infinita".into())),
            monitor: Box::new(|_| None),
            player: Box::new(|| {
                let mut player = DemoPlayer::default();
                player.measure = Some(|video: &Path| -> Option<Tick> { rewindeck_engine::mp4::inspect(video).ok()?.length() });
                Box::new(player)
            }),
            // A lixeira da pessoa não é lugar para vídeo de demonstração.
            trash: |path| fs::remove_file(path).map_err(|error| error.to_string()),
            counter: None,
            cut: |clip, wanted, _| rewindeck_engine::trim::trim(&clip.source, wanted, clip.from, clip.to, &mut || {}),
            driver: Box::new(DemoDriver { state: available, ..Default::default() }),
            news: Box::new(move || news.take()),
            startup: Box::new(DemoStartup(Some(true))),
            updater: None,
        }
    }

    #[cfg(windows)]
    fn real(places: &Places, context: &Context) -> Self {
        let context = context.clone();
        let wake: clips::Wake = Arc::new(move || {
            context.request_repaint_of(ViewportId::ROOT);
            context.request_repaint_of(desk::viewport());
        });
        let watch = rewindeck_win::game::GameWatch::start();
        let changed = wake.clone();
        let center = Arc::new(rewindeck_driver::DriverCenter::new(places.local.join("driver"), move || changed()));
        center.watch();
        let watched = center.clone();
        let startup: Box<dyn Startup> = match startup::AdminStartup::new() {
            Ok(startup) => Box::new(startup),
            Err(error) => {
                tracing::error!("{error}");
                Box::new(startup::NoStartup)
            }
        };
        let curl = Curl::windows(&rewindeck_win::device::system_folder());
        let changed = wake.clone();
        let updater = Some(Updater::new(update_folder(places, startup.as_ref()), curl, move || changed()));
        Self {
            new_engine: Box::new(system::new_engine),
            game: Arc::new(move || watch.name()),
            monitor: Box::new(system::filmed_monitor),
            player: Box::new(move || Box::new(system::GalleryPlayer::new(wake.clone()))),
            trash: |path| ::trash::delete(path).map_err(|error| format!("O Windows não mandou o arquivo para a lixeira: {error}")),
            counter: system::counter(),
            cut: system::cut,
            driver: Box::new(driver::Nvidia(center)),
            news: Box::new(move || watched.take_news().map(|release| release.version)),
            startup,
            updater,
        }
    }
}
