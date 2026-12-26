//! O que as telas pedem e o motor não faz: a lista de vídeos, o tocador e as janelas do sistema.

use std::{
    io,
    path::{Path, PathBuf},
    process,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    thread,
};

use eframe::{
    CreationContext,
    egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions, Vec2, ViewportId, vec2},
};
use rewindeck_core::contract::Config;
use rewindeck_ui::{Folder, Fps, Library, Outcome, Player, Shell, Video};
use winit::window::Window;

use crate::{
    library::{self, Trash},
    places::Places,
};

enum Listing {
    Loading,
    Failed(String),
    Ready(Vec<Video>),
}

/// Liga o NvFBC no driver e fecha o programa.
pub type TurnOnNvFbc = Arc<dyn Fn() -> Outcome>;

pub struct AppShell {
    places: Places,
    /// A janela que desenha o que chega daqui.
    viewport: ViewportId,
    /// Os ajustes do último retrato: dizem quais pastas valem.
    pub config: Config,
    pub fps: Option<Fps>,
    listing: Listing,
    /// Largar o receptor descarta a leitura que ficou velha.
    loading: Option<Receiver<io::Result<Vec<Video>>>>,
    player: Box<dyn Player>,
    trash: Trash,
    nvfbc: TurnOnNvFbc,
    context: Context,
    /// Dona das janelas do sistema. Sem ela, elas abririam atrás da sobreposição, que fica sempre por cima.
    window: Option<Arc<Window>>,
    backdrop: Option<(Arc<ColorImage>, TextureHandle)>,
}

impl AppShell {
    pub fn new(
        creation: &CreationContext,
        viewport: ViewportId,
        places: Places,
        config: Config,
        player: Box<dyn Player>,
        trash: Trash,
        nvfbc: TurnOnNvFbc,
    ) -> Self {
        Self {
            places,
            viewport,
            config,
            fps: None,
            listing: Listing::Loading,
            loading: None,
            player,
            trash,
            nvfbc,
            context: creation.egui_ctx.clone(),
            window: creation.winit_window().cloned(),
            backdrop: None,
        }
    }

    /// Em pixels, do monitor principal, que é o gravado.
    pub fn monitor_size(&self) -> Option<Vec2> {
        let size = self.window.as_ref()?.primary_monitor()?.size();
        Some(vec2(size.width as f32, size.height as f32))
    }

    pub fn show_backdrop(&mut self, image: Option<Arc<ColorImage>>) {
        let Some(image) = image else { return };
        match &mut self.backdrop {
            Some((shown, _)) if Arc::ptr_eq(shown, &image) => {}
            Some((shown, texture)) => {
                texture.set(image.clone(), TextureOptions::LINEAR);
                *shown = image;
            }
            None => {
                let texture = self.context.load_texture("backdrop", image.clone(), TextureOptions::LINEAR);
                self.backdrop = Some((image, texture));
            }
        }
    }

    /// Recebe a leitura da pasta, se ela acabou.
    pub fn refresh(&mut self) {
        let Some(result) = self.loading.as_ref().and_then(|loading| loading.try_recv().ok()) else { return };
        self.loading = None;
        self.listing = match result {
            Ok(videos) => Listing::Ready(videos),
            Err(error) => Listing::Failed(error.to_string()),
        };
    }

    pub fn rename(&mut self, file: &Path, name: &str) -> Result<PathBuf, String> {
        let renamed = library::rename(file, name, &self.places.videos(&self.config), &self.places)?;
        if let Listing::Ready(videos) = &mut self.listing {
            videos.iter_mut().filter(|listed| listed.path == file).for_each(|listed| listed.path.clone_from(&renamed));
        }
        Ok(renamed)
    }
}

/// Mostra a pasta no Explorador.
pub fn open_folder(folder: &Path) -> Outcome {
    let program = if cfg!(windows) { "explorer" } else { "open" };
    process::Command::new(program).arg(folder).spawn().map(drop).map_err(|error| format!("A pasta não abriu: {error}"))
}

impl Shell for AppShell {
    fn library(&self) -> Library<'_> {
        match &self.listing {
            Listing::Loading => Library::Loading,
            Listing::Failed(reason) => Library::Failed(reason),
            Listing::Ready(videos) => Library::Ready(videos),
        }
    }

    /// A lista de antes fica na tela até a nova chegar.
    fn reload(&mut self) {
        if matches!(self.listing, Listing::Failed(_)) {
            self.listing = Listing::Loading;
        }
        let (sender, receiver) = mpsc::channel();
        self.loading = Some(receiver);
        let (places, folder, context) = (self.places.clone(), self.places.videos(&self.config), self.context.clone());
        let viewport = self.viewport;
        thread::spawn(move || {
            // Quem pediu pode ter pedido outra vez, e aí esta resposta não interessa.
            let _ = sender.send(library::list(&folder, &places));
            context.request_repaint_of(viewport);
        });
    }

    fn open_videos_folder(&mut self) -> Outcome {
        let folder = self.places.videos(&self.config);
        crate::places::writable(&folder).map_err(|error| format!("A pasta não abriu: {error}"))?;
        open_folder(&folder)
    }

    fn delete(&mut self, video: &Path) -> Outcome {
        library::delete(video, &self.places.videos(&self.config), &self.places, self.trash)?;
        if let Listing::Ready(videos) = &mut self.listing {
            videos.retain(|listed| listed.path != video);
        }
        Ok(())
    }

    fn folder(&self, folder: Folder) -> PathBuf {
        match folder {
            Folder::Temporary => self.places.temporary(&self.config),
            Folder::Videos => self.places.videos(&self.config),
        }
    }

    fn choose_folder(&mut self, folder: Folder) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_directory(self.folder(folder));
        if let Some(window) = &self.window {
            dialog = dialog.set_parent(window);
        }
        dialog.pick_folder()
    }

    fn player(&mut self) -> &mut dyn Player {
        self.player.as_mut()
    }

    fn fps(&self) -> Option<Fps> {
        self.fps
    }

    fn turn_on_nvfbc(&mut self) -> Outcome {
        (self.nvfbc)()
    }

    fn backdrop(&self) -> Option<TextureId> {
        self.backdrop.as_ref().map(|(_, texture)| texture.id())
    }
}
