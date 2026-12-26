//! Junta as peças do Windows que o motor usa.

use std::sync::Arc;

use rewindeck_core::{
    black::Limits,
    contract::{CaptureConfig, Error, Method, Notice, Track},
    size::Resolution,
};
use rewindeck_engine::{
    capture::{Open, Setup, Switcher},
    sources::{AudioEncoder, Encoder, PcmEncoder, VideoSource},
};

use crate::{
    capture::{self, affinity::protected_windows, nvfbc_driver::NvFbcWatch},
    clock::SystemClock,
    device,
    encode::{Settings, aac::AacEncoder, codec_name, mf::MfEncoder, nvenc::NvencEncoder},
};

/// O monitor com este nome, ou o principal, pelo NvFBC, se a placa é NVIDIA, e pelos dois métodos do Windows, no tamanho pedido para o vídeo. Nada é aberto antes do primeiro quadro pedido.
pub fn screen(
    clock: Arc<SystemClock>,
    monitor: Option<&str>,
    config: CaptureConfig,
    resolution: Resolution,
    limits: Limits,
) -> Result<Box<dyn VideoSource>, Error> {
    let (adapter, monitor) = device::find(monitor)?;
    let size = resolution.fit(monitor.size);
    let open = |method: Method| -> Open {
        let (name, clock) = (monitor.name.clone(), clock.clone());
        Box::new(move || capture::open(method, &name, Some(size), clock.clone()))
    };
    let (wgc, dda, nvfbc) = (open(Method::Wgc), open(Method::Dda), adapter.nvidia.then(|| open(Method::NvFbc)));
    // A que some da imagem não deixa região preta, e o aviso é sobre região preta.
    let black_windows = || protected_windows().into_iter().filter(|window| !window.invisible && !window.title.is_empty());
    let protected_windows = Box::new(move || black_windows().map(|window| window.title).collect());
    let mut watch = NvFbcWatch::default();
    Ok(Box::new(Switcher::new(Setup {
        monitor: monitor.name,
        size,
        config,
        limits,
        wgc,
        dda,
        nvfbc,
        nvfbc_state: Box::new(move || watch.state()),
        protected_windows,
    })))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EncoderChoice {
    /// NVENC. Sem ele, o Media Foundation, com aviso.
    Auto,
    Nvenc,
    /// O codificador da placa. Sem ele, o do processador, com aviso.
    MediaFoundation,
}

/// O aviso vem junto quando o codificador não é o que se queria.
pub fn encoder(choice: EncoderChoice, settings: Settings) -> Result<(Box<dyn Encoder>, Option<Notice>), Error> {
    if choice != EncoderChoice::MediaFoundation {
        match NvencEncoder::new(settings) {
            Ok(encoder) => return Ok((Box::new(encoder), None)),
            Err(error) if choice == EncoderChoice::Nvenc => return Err(error),
            Err(error) => tracing::warn!("sem NVENC: {error}"),
        }
    }
    let encoder = MfEncoder::new(settings)?;
    let wanted = if choice == EncoderChoice::Auto { "NVENC" } else { "Codificador da placa em" };
    let fell = choice == EncoderChoice::Auto || !encoder.hardware;
    let place = if encoder.hardware { "" } else { ", pelo processador" };
    let notice = fell.then(|| Notice::EncoderFallback {
        wanted: format!("{wanted} {}", codec_name(settings.codec)),
        used: format!("{}{place}", encoder.name),
    });
    Ok((Box::new(encoder), notice))
}

/// AAC ou, onde ele não existe, PCM com aviso. O som nunca impede a gravação.
pub fn sound_encoder(track: Track) -> (Box<dyn AudioEncoder>, Option<Notice>) {
    match AacEncoder::new(track) {
        Ok(encoder) => (Box::new(encoder), None),
        Err(error) => {
            tracing::warn!("sem AAC: {error}");
            (Box::new(PcmEncoder::new(track)), Some(Notice::EncoderFallback { wanted: "AAC".into(), used: "PCM".into() }))
        }
    }
}
