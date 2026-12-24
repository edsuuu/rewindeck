//! Abre a janela de verdade e salva um PNG de cada tela a partir da própria janela.
//!
//! `cargo run -p rewindeck-ui --example showcase -- --output pasta`. Com `--probe`, só prova a janela sem moldura,
//! transparente e sempre no topo, e diz o que o renderizador entregou.

use std::{
    fs::File,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use clap::Parser;
use eframe::{
    Frame, NativeOptions, Renderer,
    egui::{Color32, ColorImage, Context, Event, RawInput, Ui, ViewportBuilder, ViewportCommand, Visuals, pos2, vec2},
};
use rewindeck_ui::{
    demo::stage::{Show, Stand, stages},
    theme,
};

/// Quadros depois da última tecla, para o foco e as imagens assentarem.
const SETTLE: u32 = 6;
const NOTICE_ENTRY: Duration = Duration::from_millis(1300);

#[derive(Parser)]
struct Options {
    /// Pasta dos PNG
    #[arg(long, default_value = "docs/evidencias/design")]
    output: PathBuf,
    /// Largura da imagem em pixels, em 16:9
    #[arg(long, default_value_t = 1920)]
    width: u16,
    /// Só as telas com estes nomes
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    #[arg(long)]
    wgpu: bool,
    /// A janela recebe os cliques. Sem isto eles passam para o que está atrás
    #[arg(long)]
    clickable: bool,
    /// Só mostra um quadrado no meio de uma janela transparente por 2 segundos
    #[arg(long)]
    probe: bool,
}

type Shot = Arc<Mutex<Option<Arc<ColorImage>>>>;

struct Showcase {
    options: Options,
    waiting: Vec<Stand>,
    current: Option<Stand>,
    since: Instant,
    /// Quadros até a janela chegar ao tamanho pedido.
    opening: u32,
    keys_sent: usize,
    frames: u32,
    shot: Shot,
    asked: bool,
    failure: Arc<Mutex<Option<String>>>,
}

impl eframe::App for Showcase {
    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        // O mouse e o teclado do dono não entram na imagem.
        input.events.clear();
        input.focused = true;
        let Some(stand) = &self.current else { return };
        if self.frames < 2 {
            return;
        }
        if let Some(&(modifiers, key)) = stand.stage.keys.get(self.keys_sent) {
            input.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
            input.events.push(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            self.keys_sent += 1;
            // Dois quadros por tecla, como nos testes: o foco pedido por uma tela chega no quadro seguinte.
            self.frames = 0;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint();
        if self.options.probe {
            return self.probe(ui);
        }
        if self.opening > 0 {
            // Em tela comum, o mesmo tamanho em pixels pede o dobro da janela. Só vale antes de a escala mudar.
            let width = f32::from(self.options.width) / ctx.pixels_per_point();
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(width, width * 9.0 / 16.0)));
            self.opening -= 1;
            return;
        }
        theme::fit(&ctx);
        let Some(stand) = &mut self.current else {
            let Some(next) = self.waiting.pop() else { return ctx.send_viewport_cmd(ViewportCommand::Close) };
            self.current = Some(next);
            (self.since, self.keys_sent, self.frames, self.asked) = (Instant::now(), 0, 0, false);
            return;
        };
        stand.draw(ui);
        self.frames += 1;
        let still = matches!(stand.stage.show, Show::Screen(_)) || self.since.elapsed() > NOTICE_ENTRY;
        if !self.asked && still && self.keys_sent == stand.stage.keys.len() && self.frames > SETTLE {
            self.asked = true;
            ask(&ctx, &self.shot);
        }
        let Some(image) = take(&self.shot) else { return };
        let path = self.options.output.join(format!("{}.png", stand.stage.name));
        if let Err(reason) = save(&path, &image) {
            self.fail(format!("{}: {reason}", path.display()));
            return ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        println!("{} {}x{}", path.display(), image.width(), image.height());
        self.current = None;
    }
}

impl Showcase {
    fn fail(&self, reason: String) {
        if let Ok(mut failure) = self.failure.lock() {
            *failure = Some(reason);
        }
    }

    fn probe(&mut self, ui: &mut Ui) {
        let window = ui.ctx().content_rect();
        ui.painter().rect_filled(window.shrink(window.height() / 4.0), 0.0, theme::BAR);
        self.frames += 1;
        if self.frames == 20 {
            ask(ui.ctx(), &self.shot);
        }
        if let Some(image) = take(&self.shot) {
            let pixel = |x: usize, y: usize| image.pixels()[y * image.width() + x];
            let (corner, middle) = (pixel(2, 2), pixel(image.width() / 2, image.height() / 2));
            println!("canto {corner:?}, meio {middle:?}, {}x{}", image.width(), image.height());
            if corner != Color32::TRANSPARENT || middle.a() != theme::BAR.a() {
                self.fail("a janela não saiu transparente".into());
            }
        }
        if self.since.elapsed() > Duration::from_secs(2) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

fn ask(ctx: &Context, shot: &Shot) {
    let (shot, ctx_after) = (shot.clone(), ctx.clone());
    ctx.request_screenshot(move |image| {
        if let Ok(mut shot) = shot.lock() {
            *shot = Some(image);
        }
        ctx_after.request_repaint();
    });
}

fn take(shot: &Shot) -> Option<Arc<ColorImage>> {
    shot.lock().ok()?.take()
}

fn save(path: &Path, image: &ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    if image.pixels().iter().all(|pixel| *pixel == image.pixels()[0]) {
        return Err("a imagem saiu de uma cor só".into());
    }
    let mut encoder = png::Encoder::new(File::create(path)?, image.width() as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b()]).collect();
    encoder.write_header()?.write_image_data(&bytes)?;
    Ok(())
}

fn main() -> ExitCode {
    let options = Options::parse();
    let mut waiting: Vec<Stand> = stages().into_iter().map(Stand::new).collect();
    waiting.retain(|stand| options.only.is_empty() || options.only.iter().any(|name| name == stand.stage.name));
    waiting.reverse();

    let failure = Arc::new(Mutex::new(None));
    let renderer = if options.wgpu { Renderer::Wgpu } else { Renderer::Glow };
    let (pixels, clickable) = (f32::from(options.width), options.clickable);
    let viewport = ViewportBuilder::default()
        .with_title("Rewindeck, demonstração")
        .with_inner_size(vec2(pixels, pixels * 9.0 / 16.0) / 2.0)
        .with_position(pos2(40.0, 60.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_active(false)
        .with_resizable(false)
        .with_mouse_passthrough(!clickable);
    let showcase = Showcase {
        options,
        waiting,
        current: None,
        since: Instant::now(),
        opening: SETTLE,
        keys_sent: 0,
        frames: 0,
        shot: Shot::default(),
        asked: false,
        failure: failure.clone(),
    };
    let start = move |creation: &eframe::CreationContext| -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
        theme::install(&creation.egui_ctx);
        Ok(Box::new(showcase))
    };
    let native = NativeOptions { viewport, renderer, ..Default::default() };
    if let Err(error) = eframe::run_native("rewindeck-showcase", native, Box::new(start)) {
        eprintln!("a janela não abriu: {error}");
        return ExitCode::FAILURE;
    }
    let failure = failure.lock().ok().and_then(|mut failure| failure.take());
    match failure {
        Some(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}
