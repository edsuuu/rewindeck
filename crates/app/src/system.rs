//! O motor e o tocador do Windows.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
};

use eframe::egui::ColorImage;
use rewindeck_core::{
    black::Limits,
    contract::{Config, Error, MonitorChoice, Notice, Tick, Track},
};
use rewindeck_engine::{
    session::{Engine, Parts, Sound},
    sources::Encoder,
};
use rewindeck_ui::{Clip, Outcome, Playback, Player};
use rewindeck_win::{
    assemble::{self, EncoderChoice},
    audio::DefaultDevice,
    clock::SystemClock,
    device,
    display::{self, Display},
    encode::Settings,
    export::{self, Export},
    fps::PresentCounter,
    player::SystemPlayer,
};

use crate::{
    bridge::{Command, NewPath},
    clips::Wake,
    filmstrip::StripReader,
    overlay::Counter,
};

/// O que a pessoa escolheu, se está ligado. Sem ele, vale o principal.
pub fn chosen_monitor(choice: Option<&MonitorChoice>) -> Option<Display> {
    display::find(&choice?.id)
}

/// O nome e o tamanho do monitor que se grava.
pub fn filmed_monitor(choice: Option<&MonitorChoice>) -> Option<(String, (u32, u32))> {
    chosen_monitor(choice).map(|display| (display.name, display.size)).or_else(device::primary)
}

/// Roda na thread do motor, que não é a da janela.
pub fn new_engine(config: &Config, new_path: NewPath, sender: Sender<Command>) -> Result<Engine, Error> {
    rewindeck_win::start()?;
    let clock = Arc::new(SystemClock::start());
    let monitor = chosen_monitor(config.monitor.as_ref()).map(|display| display.name);
    let source = assemble::screen(clock.clone(), monitor.as_deref(), config.capture.clone(), config.resolution, Limits::default())?;
    let settings = Settings { codec: config.codec, size: source.size(), fps: config.fps, bitrate_mbps: config.bitrate_mbps };
    let tell = move |notice: Option<Notice>| {
        if let Some(notice) = notice {
            // A ponte só sai depois do motor.
            let _ = sender.send(Command::Tell(notice));
        }
    };
    let warn = tell.clone();
    let new_encoder = move || -> Result<Box<dyn Encoder>, Error> {
        let (encoder, fell) = assemble::encoder(EncoderChoice::Auto, settings)?;
        warn(fell);
        Ok(encoder)
    };
    let sound = Sound {
        system: Box::new(DefaultDevice::system(clock.clone())),
        microphone: Some(Box::new(DefaultDevice::microphone(clock.clone()))),
        new_encoder: Box::new(move |track: Track| {
            let (encoder, fell) = assemble::sound_encoder(track);
            tell(fell);
            Ok(encoder)
        }),
    };
    let parts = Parts { source, encoder: new_encoder()?, clock, config: config.clone(), new_path };
    Ok(Engine::new(parts).with_new_encoder(Box::new(new_encoder)).with_sound(sound))
}

/// `None`: o Windows não deixou contar, o que é o comum para quem não é administrador nem do grupo de registro de desempenho.
pub fn counter() -> Option<Counter> {
    match PresentCounter::start() {
        Ok(mut counter) => Some(Box::new(move || counter.read())),
        Err(error) => {
            tracing::info!("o FPS vai sair da captura: {error}");
            None
        }
    }
}

/// O corte exato, em qualquer thread que não a da janela.
pub fn cut(clip: &Clip, wanted: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<PathBuf, Error> {
    let shape = match clip.shape {
        rewindeck_ui::Shape::Original => export::Shape::Original,
        rewindeck_ui::Shape::Vertical => export::Shape::Vertical,
    };
    let export = Export {
        source: clip.source.clone(),
        wanted: wanted.into(),
        from: clip.from,
        to: clip.to,
        sound: clip.sound,
        shape,
        focus: clip.focus,
    };
    export.run(progress)
}

/// O tocador do Windows com a cara do que a galeria espera.
pub struct GalleryPlayer {
    player: Option<SystemPlayer>,
    frame: Option<Arc<ColorImage>>,
    video: PathBuf,
    /// Só nasce se a tela pedir a faixa.
    strip: Option<StripReader>,
    wake: Wake,
}

impl GalleryPlayer {
    pub fn new(wake: Wake) -> Self {
        Self { player: None, frame: None, video: PathBuf::new(), strip: None, wake }
    }
}

impl Player for GalleryPlayer {
    fn open(&mut self, video: &Path) -> Outcome {
        self.close();
        self.player = Some(SystemPlayer::open(video).map_err(|error| error.to_string())?);
        self.video = video.into();
        Ok(())
    }

    fn close(&mut self) {
        (self.player, self.frame, self.strip) = (None, None, None);
    }

    fn play(&mut self, playing: bool) {
        if let Some(player) = &self.player {
            player.play(playing);
        }
    }

    fn seek(&mut self, position: Tick) {
        if let Some(player) = &self.player {
            player.seek(position);
        }
    }

    fn set_volume(&mut self, volume: f32) {
        if let Some(player) = &self.player {
            player.set_volume(volume);
        }
    }

    fn playback(&self) -> Option<Playback> {
        self.player.as_ref().map(|player| Playback {
            position: player.position(),
            length: player.length(),
            playing: player.is_playing(),
            volume: player.volume(),
        })
    }

    fn frame(&mut self) -> Option<Arc<ColorImage>> {
        if let Some((size, rgba)) = self.player.as_mut().and_then(SystemPlayer::new_frame) {
            self.frame = Some(Arc::new(ColorImage::from_rgba_unmultiplied(size, &rgba)));
        }
        self.frame.clone()
    }

    fn strip(&mut self) -> Vec<Option<Arc<ColorImage>>> {
        if self.player.is_none() {
            return Vec::new();
        }
        self.strip.get_or_insert_with(|| StripReader::start(self.video.clone(), self.wake.clone())).frames()
    }
}
