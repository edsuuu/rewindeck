use std::{collections::HashMap, fmt, path::PathBuf, sync::Arc};

use egui::{Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions, Vec2};
use rewindeck_core::{black::PROBE_SIZE, contract::Probe};

use crate::{scene, shell::Video};

/// Imagens já mandadas para a placa, refeitas só quando a origem muda.
#[derive(Default)]
pub(crate) struct Textures {
    thumbnails: HashMap<PathBuf, (Arc<ColorImage>, TextureHandle)>,
    probes: Option<(Arc<[Probe; 2]>, [TextureHandle; 2])>,
    video: Option<(Arc<ColorImage>, TextureHandle)>,
    /// Os quadros da faixa de corte.
    strip: Vec<Option<(Arc<ColorImage>, TextureHandle)>>,
    preview: Option<TextureHandle>,
}

impl fmt::Debug for Textures {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("Textures")
    }
}

impl Textures {
    pub fn thumbnail(&mut self, ctx: &Context, video: &Video) -> Option<TextureId> {
        let image = video.thumbnail.as_ref()?;
        if let Some((known, texture)) = self.thumbnails.get(&video.path)
            && Arc::ptr_eq(known, image)
        {
            return Some(texture.id());
        }
        let texture = ctx.load_texture("thumbnail", image.clone(), TextureOptions::LINEAR);
        let id = texture.id();
        self.thumbnails.insert(video.path.clone(), (image.clone(), texture));
        Some(id)
    }

    /// Solta as miniaturas e o quadro do vídeo.
    pub fn forget_gallery(&mut self) {
        self.thumbnails.clear();
        self.video = None;
        self.strip.clear();
    }

    pub fn strip(&mut self, ctx: &Context, frames: Vec<Option<Arc<ColorImage>>>) -> Vec<Option<(TextureId, Vec2)>> {
        self.strip.resize_with(frames.len(), || None);
        for (known, frame) in self.strip.iter_mut().zip(frames) {
            let same = match (&*known, &frame) {
                (Some((known, _)), Some(frame)) => Arc::ptr_eq(known, frame),
                (None, None) => true,
                _ => false,
            };
            if !same {
                *known = frame.map(|frame| (frame.clone(), ctx.load_texture("strip", frame, TextureOptions::LINEAR)));
            }
        }
        self.strip.iter().map(|known| known.as_ref().map(|(_, texture)| (texture.id(), texture.resolution_vec2()))).collect()
    }

    pub fn video(&mut self, ctx: &Context, frame: Option<Arc<ColorImage>>) -> Option<TextureId> {
        let frame = frame?;
        match &mut self.video {
            Some((known, texture)) => {
                if !Arc::ptr_eq(known, &frame) {
                    texture.set(frame.clone(), TextureOptions::LINEAR);
                    *known = frame;
                }
                Some(texture.id())
            }
            None => {
                let texture = ctx.load_texture("video", frame.clone(), TextureOptions::LINEAR);
                Some(self.video.insert((frame, texture)).1.id())
            }
        }
    }

    pub fn probes(&mut self, ctx: &Context, probes: &Arc<[Probe; 2]>) -> [Option<TextureId>; 2] {
        if self.probes.as_ref().is_none_or(|(known, _)| !Arc::ptr_eq(known, probes)) {
            let images = probes.each_ref().map(|probe| ctx.load_texture("probe", probe_image(probe), TextureOptions::LINEAR));
            self.probes = Some((probes.clone(), images));
        }
        match &self.probes {
            Some((_, textures)) => textures.each_ref().map(|texture| Some(texture.id())),
            None => [None, None],
        }
    }

    /// A cena parada, para a prévia dos indicadores.
    pub fn preview(&mut self, ctx: &Context) -> TextureId {
        self.preview.get_or_insert_with(|| ctx.load_texture("preview", scene::draw([480, 270], 0.0), TextureOptions::LINEAR)).id()
    }
}

/// Imagem com menos bytes que o combinado sai preta no que falta.
fn probe_image(probe: &Probe) -> ColorImage {
    let (width, height) = PROBE_SIZE;
    let mut pixels: Vec<Color32> = probe.bgra.chunks_exact(4).map(|pixel| Color32::from_rgb(pixel[2], pixel[1], pixel[0])).collect();
    pixels.resize(width * height, Color32::BLACK);
    ColorImage::new([width, height], pixels)
}
