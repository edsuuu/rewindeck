use rewindeck_core::contract::Error;

#[cfg(not(windows))]
pub fn run() -> Result<(), Error> {
    Err(Error::Capture("o probe só existe no Windows".into()))
}

/// Cada item é independente: um que falha vira uma linha com o motivo, e os outros continuam.
/// Não escreve caminho de usuário, nome da máquina nem nome de dispositivo de som.
#[cfg(windows)]
pub fn run() -> Result<(), Error> {
    use rewindeck_core::contract::{Codec, Track};
    use rewindeck_engine::sources::AudioEncoder;
    use rewindeck_win::{
        audio,
        capture::wgc,
        device,
        encode::{aac::AacEncoder, codec_name, mf, nvenc},
    };

    println!("Windows: build {}", device::windows_build());
    println!("Windows Graphics Capture: {}", if wgc::supported() { "sim" } else { "não" });
    let adapters = device::adapters().unwrap_or_else(|error| {
        println!("Placas: {error}");
        Vec::new()
    });
    for adapter in &adapters {
        println!("Placa: {}{}", adapter.name, if adapter.software { " (pelo processador)" } else { "" });
        if adapter.nvenc {
            let codecs = nvenc::codecs(adapter).map(|codecs| codecs.into_iter().map(codec_name).collect::<Vec<_>>().join(", "));
            println!("  NVENC: {}", codecs.unwrap_or_else(|error| error.to_string()));
        } else {
            println!("  NVENC: não");
        }
        for monitor in &adapter.monitors {
            let (width, height) = monitor.size;
            println!("  Monitor {}: {width} × {height}{}", monitor.name, if monitor.primary { ", principal" } else { "" });
            println!(
                "  Desktop Duplication: {}",
                adapter.try_duplication(monitor).map_or_else(|error| error.to_string(), |()| "sim".into())
            );
        }
    }
    match mf::available() {
        Err(error) => println!("Media Foundation: {error}"),
        Ok(()) => {
            println!("Media Foundation: sim");
            for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
                let name = codec_name(codec);
                match mf::encoders(codec) {
                    Ok(encoders) if encoders.is_empty() => println!("  Codificador {name}: nenhum"),
                    Ok(encoders) => encoders.iter().for_each(|encoder| println!("  Codificador {name}: {encoder}")),
                    Err(error) => println!("  Codificador {name}: {error}"),
                }
            }
            match AacEncoder::new(Track::System) {
                Ok(encoder) => println!("  Codificador AAC: sim, com {} amostras de atraso", encoder.delay()),
                Err(error) => println!("  Codificador AAC: {error}"),
            }
        }
    }
    for (name, devices) in [("Saída de som", audio::outputs()), ("Entrada de som", audio::inputs())] {
        match devices {
            Err(error) => println!("{name}: {error}"),
            Ok(devices) => {
                let format = devices.default_format.map(|(rate, channels)| format!(", padrão em {rate} Hz com {channels} canais"));
                println!("{name}: {} dispositivos{}", devices.count, format.unwrap_or_default());
            }
        }
    }
    Ok(())
}
