//! O aplicativo da sobreposição.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod clips;
mod demo;
mod desk;
#[cfg(windows)]
mod driver;
mod film;
mod hotkeys;
mod icon;
mod journal;
mod library;
mod log;
mod notice_demo;
mod overlay;
mod places;
mod settings;
mod shell;
#[cfg(windows)]
mod system;
mod tray;

use std::{
    env, fs,
    fs::File,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool, mpsc},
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
    Driver, DriverState, Player,
    demo::{self as mock, DemoDriver, DemoPlayer},
    theme,
};

use crate::{
    bridge::{Bridge, Command, NewEngine, Setup},
    clips::{ClipMaker, Cut},
    desk::DeskWindow,
    film::Film,
    journal::LogJournal,
    library::Trash,
    overlay::{App, Counter, News, Parts, SMOKE_FRAMES, TITLE, Wish},
    places::Places,
    settings::Settings,
    shell::AppShell,
};

const NAME: &str = "Rewindeck";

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
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            tracing::error!("{reason}");
            eprintln!("{reason}");
            if !options.is_demo() {
                rfd::MessageDialog::new().set_title(NAME).set_description(reason).set_level(rfd::MessageLevel::Warning).show();
            }
            ExitCode::FAILURE
        }
    }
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
    let Some(_only) = only_instance(&places.local)? else {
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
    let open = |renderer| open_window(options, renderer, &places, &config, notice.clone(), &failure);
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
    let (places, config, failure) = (places.clone(), config.clone(), failure.clone());
    let (demo, staged, smoke, film) = (options.is_demo(), options.is_staged(), options.smoke, options.film.clone());
    let notice_demo = options.notice_demo;
    eframe::run_native(
        NAME,
        native,
        Box::new(move |creation| {
            theme::install(&creation.egui_ctx);
            #[cfg(windows)]
            if let Some(window) = creation.winit_window() {
                use winit::platform::windows::WindowExtWindows;
                // É o que deixa a linha fina no topo e a sombra em volta da janela.
                window.set_undecorated_shadow(false);
            }
            let hole = Arc::new(AtomicBool::new(false));
            let Pieces { new_engine, player, trash, counter, cut, driver, news } =
                Pieces::new(demo, hole.clone(), &places, &creation.egui_ctx);
            let wake = creation.egui_ctx.clone();
            let bridge = Bridge::start(Setup {
                places: places.clone(),
                settings: (config.clone(), notice),
                new_engine,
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
            let tray = (!demo).then(|| tray(config.look.language, wish));
            let shell = |viewport| AppShell::new(creation, viewport, places.clone(), config.clone(), player(), trash);
            let context = creation.egui_ctx.clone();
            let wake = Arc::new(move || context.request_repaint_of(desk::viewport()));
            let desk = DeskWindow::new(desk::Parts {
                shell: shell(desk::viewport()),
                maker: ClipMaker::new(cut, places.clone(), wake),
                driver,
                journal: LogJournal::new(places.logs.clone()),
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
                counter,
                staged,
                demo,
                notice_demo,
                nvidia: !demo && on_nvidia(),
                film: film.map(|folder| Film::new(folder, hole)),
                frames_left: smoke.then_some(SMOKE_FRAMES),
                failure,
            })))
        }),
    )
}

/// Se o monitor principal está numa placa NVIDIA, onde o automático começa pelo NvFBC.
fn on_nvidia() -> bool {
    #[cfg(windows)]
    return rewindeck_win::device::find(None).is_ok_and(|(adapter, _)| adapter.nvidia);
    #[cfg(not(windows))]
    false
}

fn tray(language: Language, wish: impl Fn(Wish) + Send + Sync + Clone + 'static) -> Result<tray_icon::TrayIcon, String> {
    let click = move |click| wish(if click == tray::Click::Open { Wish::Open } else { Wish::Quit });
    tray::new(language, click).map_err(|error| error.to_string())
}

/// O que muda entre o computador de verdade e a demonstração.
struct Pieces {
    new_engine: NewEngine,
    /// A sobreposição e a janela têm um tocador cada uma.
    player: fn() -> Box<dyn Player>,
    trash: Trash,
    counter: Option<Counter>,
    cut: Cut,
    driver: Box<dyn Driver>,
    news: News,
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
            player: || {
                let mut player = DemoPlayer::default();
                player.measure = Some(|video: &Path| -> Option<Tick> { rewindeck_engine::mp4::inspect(video).ok()?.length() });
                Box::new(player)
            },
            // A lixeira da pessoa não é lugar para vídeo de demonstração.
            trash: |path| fs::remove_file(path).map_err(|error| error.to_string()),
            counter: None,
            cut: |clip, wanted, _| rewindeck_engine::trim::trim(&clip.source, wanted, clip.from, clip.to, &mut || {}),
            driver: Box::new(DemoDriver { state: available, ..Default::default() }),
            news: Box::new(move || news.take()),
        }
    }

    #[cfg(windows)]
    fn real(places: &Places, context: &Context) -> Self {
        let context = context.clone();
        let center = Arc::new(rewindeck_driver::DriverCenter::new(places.local.join("driver"), move || {
            context.request_repaint_of(ViewportId::ROOT);
            context.request_repaint_of(desk::viewport());
        }));
        center.watch();
        let watched = center.clone();
        Self {
            new_engine: Box::new(system::new_engine),
            player: || Box::new(system::GalleryPlayer::default()),
            trash: |path| ::trash::delete(path).map_err(|error| format!("O Windows não mandou o arquivo para a lixeira: {error}")),
            counter: system::counter(),
            cut: system::cut,
            driver: Box::new(driver::Nvidia(center)),
            news: Box::new(move || watched.take_news().map(|release| release.version)),
        }
    }
}
