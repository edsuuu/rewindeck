use std::path::PathBuf;

use clap::Args;
use rewindeck_core::contract::Error;

use crate::capture::CaptureOptions;

#[derive(Args)]
pub struct Options {
    /// Pasta das imagens e do relatório. O que já estiver nela não é trocado
    #[arg(long)]
    #[cfg_attr(not(windows), expect(dead_code, reason = "só há o que gravar no Windows"))]
    out: PathBuf,
    #[command(flatten)]
    capture: CaptureOptions,
}

#[cfg(not(windows))]
pub fn run(options: Options) -> Result<(), Error> {
    options.capture.limits(0)?;
    Err(Error::Capture("o diagnóstico só existe no Windows".into()))
}

#[cfg(windows)]
pub fn run(options: Options) -> Result<(), Error> {
    use std::{
        env,
        fs::{self, File},
        io::Write,
        sync::Arc,
    };

    use rewindeck_engine::sources::Image;
    use rewindeck_win::{
        capture::{self, affinity::protected_windows},
        clock::SystemClock,
        device,
    };
    use serde_json::json;

    use crate::report;

    let limits = options.capture.limits(0)?;
    let (_, monitor) = device::find(options.capture.monitor.as_deref())?;
    fs::create_dir_all(&options.out)?;
    // Se a pasta já tem um relatório, para aqui, antes de capturar.
    let mut text_file = File::create_new(options.out.join("diagnose.txt"))?;

    let clock = Arc::new(SystemClock::start());
    let captures = report::METHODS.map(|method| capture::open(method, &monitor.name, None, clock.clone()));
    let views = report::look(captures, clock.as_ref());
    for (view, name) in views.iter().zip(["wgc.png", "dda.png"]) {
        if let Ok((frame, _)) = view
            && let Image::Bgra(bytes) = &frame.image
        {
            capture::save_png(File::create_new(options.out.join(name))?, bytes, (frame.width, frame.height))?;
        }
    }

    let monitors = |adapter: &device::Adapter| -> Vec<_> {
        let describe = |monitor: &device::Monitor| json!({ "name": monitor.name, "width": monitor.size.0, "height": monitor.size.1, "primary": monitor.primary });
        adapter.monitors.iter().map(describe).collect()
    };
    let adapters = device::adapters()?;
    let adapters = adapters.iter().map(|adapter| json!({ "name": adapter.name, "nvenc": adapter.nvenc, "monitors": monitors(adapter) }));
    let windows = protected_windows();
    let windows = windows.iter().map(|window| json!({ "title": window.title, "invisible": window.invisible }));
    let mut report = json!({
        "windows_build": device::windows_build(),
        "adapters": adapters.collect::<Vec<_>>(),
        "monitor": monitor.name,
        "black_max": limits.black_max,
        "lit_min": limits.lit_min,
        "protected_windows": windows.collect::<Vec<_>>(),
        "methods": report::methods(&views, &limits),
    });
    let secret = |name: &str| env::var(name).unwrap_or_default();
    let secrets = [(secret("USERPROFILE"), "~"), (secret("USERNAME"), "(usuário)"), (secret("COMPUTERNAME"), "(computador)")];
    report::redact(&mut report, &secrets);

    let text = report::text(&report);
    print!("{text}");
    text_file.write_all(text.as_bytes())?;
    writeln!(File::create_new(options.out.join("diagnose.json"))?, "{report:#}")?;
    if views.iter().all(Result::is_err) {
        return Err(Error::Capture("nenhum dos dois métodos entregou imagem".into()));
    }
    Ok(())
}
