//! Os vídeos da pasta: lista, miniatura, exclusão e a imagem que vira PNG.

use std::{
    fs::{self, File, TryLockError},
    io::{self, BufReader, BufWriter, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{Color32, ColorImage};
use rewindeck_core::contract::Error;
use rewindeck_engine::{
    capture::inner_area,
    mp4,
    partial::{folders, is_ours},
    recording,
    sources::Frame,
};
use rewindeck_ui::{Video, VideoState};

use crate::places::{Places, is_device};

pub const THUMBNAIL: (u32, u32) = (320, 180);
/// A medida das miniaturas até a versão 0.5. Elas continuam valendo.
const OLD_THUMBNAIL: (u32, u32) = (160, 90);

/// Manda um arquivo para a lixeira.
pub type Trash = fn(&Path) -> Result<(), String>;

/// Os vídeos da pasta e das pastas dos jogos, do mais novo para o mais velho.
pub fn list(folder: &Path, places: &Places) -> io::Result<Vec<Video>> {
    scan(folder, "mp4", |path, bytes| {
        let (state, length) = examine(&path);
        let game = path.parent().filter(|parent| *parent != folder).and_then(Path::file_name);
        let game = game.map(|game| game.to_string_lossy().into_owned());
        let place = places.thumbnail(&path);
        if game.is_none() && !place.exists() {
            adopt(&places.old_thumbnail(&path), &place);
        }
        let thumbnail = load_thumbnail(&place).ok().map(Arc::new);
        Video { path, game, length, bytes, state, thumbnail }
    })
}

/// Leva uma miniatura da versão 0.8 para o lugar de agora. Sem ela, a galeria mostra um ícone.
fn adopt(old: &Path, place: &Path) {
    if old.exists() {
        let _ = place.parent().map(fs::create_dir_all);
        let _ = fs::rename(old, place);
    }
}

fn scan(folder: &Path, wanted: &str, read: impl Fn(PathBuf, u64) -> Video) -> io::Result<Vec<Video>> {
    let entries = match fs::read_dir(folder) {
        // A pasta nasce com a primeira gravação.
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let entries = entries.collect::<io::Result<Vec<_>>>()?;
    // Uma pasta de jogo que não abre não esconde os vídeos das outras.
    let games = folders(folder).into_iter().skip(1).filter_map(|game| fs::read_dir(game).ok()).flatten().flatten();
    let mut videos = Vec::new();
    for entry in entries.into_iter().chain(games) {
        let path = entry.path();
        let is_wanted = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(wanted));
        // Quem apagou o arquivo no meio da leitura não estraga a lista dos outros.
        let Some(metadata) = entry.metadata().ok().filter(|metadata| is_wanted && metadata.is_file()) else { continue };
        videos.push((metadata.modified()?, read(path, metadata.len())));
    }
    videos.sort_by(|(one, first), (other, second)| other.cmp(one).then_with(|| second.path.cmp(&first.path)));
    Ok(videos.into_iter().map(|(_, video)| video).collect())
}

/// Quem grava tem a trava. Ela é pedida antes de qualquer leitura, e solta no fim.
fn examine(path: &Path) -> (VideoState, Option<i64>) {
    let read = || -> Result<Option<i64>, Error> {
        let file = File::open(path)?;
        file.try_lock_shared().map_err(|error| match error {
            TryLockError::WouldBlock => Error::InUse,
            TryLockError::Error(error) => error.into(),
        })?;
        Ok(mp4::inspect(path)?.length())
    };
    match read() {
        Ok(Some(length)) => (VideoState::Ready, Some(length)),
        Err(Error::InUse) => (VideoState::Recording, None),
        Ok(None) | Err(_) => (VideoState::Broken, None),
    }
}

/// Termina o que um processo morto deixou pela metade. Só os nossos nomes, e só com a trava: gravação de outro processo não é tocada.
pub fn repair(folder: &Path) {
    let files = folders(folder).into_iter().filter_map(|folder| fs::read_dir(folder).ok()).flatten().flatten();
    for path in files.map(|entry| entry.path()).filter(|path| is_ours(path, ".mp4")) {
        match recording::repair(&path) {
            Ok(true) => tracing::info!("gravação interrompida consertada"),
            Ok(false) | Err(Error::InUse) => {}
            Err(error) => tracing::warn!("consertar uma gravação interrompida: {error}"),
        }
    }
}

/// Só um vídeo ou uma captura da pasta de vídeos ou da pasta de um jogo, um nível dentro dela. O caminho vem da tela, mas é aqui que se mexe nele.
fn ours(file: &Path, folder: &Path) -> Result<(), String> {
    let known = file.extension().is_some_and(|extension| ["mp4", "png"].iter().any(|known| extension.eq_ignore_ascii_case(known)));
    // Sem nome é `..`, que levaria para fora. Atalho para outra pasta também não é uma das nossas.
    let is_game = |parent: &Path| {
        parent.parent() == Some(folder)
            && parent.file_name().is_some()
            && fs::symlink_metadata(parent).is_ok_and(|metadata| metadata.is_dir())
    };
    let placed = file.parent().is_some_and(|parent| parent == folder || is_game(parent));
    let inside = placed && fs::symlink_metadata(file).is_ok_and(|metadata| metadata.is_file());
    if known && inside { Ok(()) } else { Err("Este arquivo não está na pasta de vídeos.".into()) }
}

/// Troca o nome e leva a miniatura junto. Nunca põe um arquivo por cima de outro.
pub fn rename(file: &Path, name: &str, folder: &Path, places: &Places) -> Result<PathBuf, String> {
    ours(file, folder)?;
    let name = name.trim();
    if name.is_empty() || name.ends_with('.') {
        return Err("Escreva um nome que não termine em ponto.".into());
    }
    if name.contains(|letter: char| letter.is_control() || "<>:\"/\\|?*".contains(letter)) {
        return Err("O Windows não aceita estes sinais num nome: < > : \" / \\ | ? *".into());
    }
    if is_device(name) {
        return Err("O Windows guarda este nome para ele. Escolha outro.".into());
    }
    let mut full = std::ffi::OsString::from(name);
    if let Some(extension) = file.extension() {
        full.push(".");
        full.push(extension);
    }
    let renamed = file.with_file_name(full);
    // Só trocar maiúsculas dá no mesmo arquivo, e pode.
    let same = renamed.to_string_lossy().to_lowercase() == file.to_string_lossy().to_lowercase();
    if !same && fs::symlink_metadata(&renamed).is_ok() {
        return Err("Já existe um arquivo com este nome.".into());
    }
    fs::rename(file, &renamed).map_err(|error| format!("O Windows não trocou o nome: {error}"))?;
    // Sem a miniatura, a galeria mostra um ícone.
    let _ = fs::rename(places.thumbnail(file), places.thumbnail(&renamed));
    Ok(renamed)
}

pub fn delete(video: &Path, folder: &Path, places: &Places, trash: Trash) -> Result<(), String> {
    ours(video, folder)?;
    trash(video)?;
    // Sem o vídeo, a miniatura não serve para nada. Se ela ficar, ninguém a vê.
    let _ = fs::remove_file(places.thumbnail(video));
    Ok(())
}

/// A imagem inteira dentro de `size`, sem esticar. O que sobra é preto.
pub fn picture(frame: &Frame, size: (u32, u32)) -> Result<ColorImage, Error> {
    let nv12 = frame.nv12()?;
    let (width, height) = (frame.width as usize, frame.height as usize);
    let (luma, chroma) = nv12.split_at(width * height);
    let [left, top, inner_width, inner_height] = inner_area((frame.width, frame.height), size).map(|side| side as usize);
    let mut pixels = vec![Color32::BLACK; (size.0 * size.1) as usize];
    for y in 0..inner_height {
        for x in 0..inner_width {
            // Média de quatro pontos do pedaço que este pixel cobre.
            let mut sum = [0.0; 3];
            for quarter in 0..4 {
                let column = (4 * x + 1 + quarter % 2 * 2) * width / (4 * inner_width);
                let line = (4 * y + 1 + quarter / 2 * 2) * height / (4 * inner_height);
                let color = line / 2 * width + column / 2 * 2;
                for (sum, value) in sum.iter_mut().zip([luma[line * width + column], chroma[color], chroma[color + 1]]) {
                    *sum += f32::from(value) / 4.0;
                }
            }
            pixels[(top + y) * size.0 as usize + left + x] = color(sum);
        }
    }
    Ok(ColorImage::new([size.0 as usize, size.1 as usize], pixels))
}

/// BT.709 em faixa limitada, a volta da conversão do motor.
fn color([luma, blue, red]: [f32; 3]) -> Color32 {
    let (luma, blue, red) = (1.1644 * (luma - 16.0), blue - 128.0, red - 128.0);
    let [red, green, blue] = [luma + 1.7927 * red, luma - 0.2132 * blue - 0.5329 * red, luma + 2.1124 * blue];
    let byte = |value: f32| value.round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(byte(red), byte(green), byte(blue))
}

/// Nunca escreve por cima de um arquivo que já existe.
pub fn save_png(path: &Path, image: &ColorImage) -> Result<(), Error> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b()]).collect();
    let mut encoder = png::Encoder::new(BufWriter::new(File::create_new(path)?), image.width() as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let written = encoder.write_header().and_then(|mut writer| {
        writer.write_image_data(&bytes)?;
        writer.finish()
    });
    written.map_err(|error| Error::Io(error.into()))
}

/// Só miniatura nossa: um arquivo trocado por outro não entra na galeria.
pub fn load_thumbnail(path: &Path) -> Result<ColorImage, png::DecodingError> {
    load_png(path, |size| [THUMBNAIL, OLD_THUMBNAIL].contains(&size))
}

fn load_png(path: &Path, accepts: impl Fn((u32, u32)) -> bool) -> Result<ColorImage, png::DecodingError> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path)?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = (reader.info().width, reader.info().height);
    let refused = || io::Error::from(ErrorKind::InvalidData);
    if !accepts((width, height)) {
        return Err(refused().into());
    }
    let (color, _) = reader.output_color_type();
    let mut bytes = vec![0; reader.output_buffer_size().ok_or_else(refused)?];
    let read = reader.next_frame(&mut bytes)?;
    let size = [width as usize, height as usize];
    let bytes = &bytes[..read.buffer_size()];
    match color {
        png::ColorType::Rgb => Ok(ColorImage::from_rgb(size, bytes)),
        png::ColorType::Rgba => Ok(ColorImage::from_rgba_unmultiplied(size, bytes)),
        png::ColorType::Grayscale => Ok(ColorImage::from_gray(size, bytes)),
        _ => Err(refused().into()),
    }
}

/// A imagem inteira dentro de `size`, sem esticar, pela média do que cada ponto cobre. O que sobra é preto.
pub fn shrink(image: &ColorImage, size: (u32, u32)) -> ColorImage {
    let [width, height] = image.resolution();
    let [left, top, inner_width, inner_height] = inner_area((width as u32, height as u32), size).map(|side| side as usize);
    let mut pixels = vec![Color32::BLACK; (size.0 * size.1) as usize];
    let span = |at: usize, inner: usize, whole: usize| {
        let start = at * whole / inner;
        start..((at + 1) * whole / inner).clamp(start + 1, whole)
    };
    for y in 0..inner_height {
        let lines = span(y, inner_height, height);
        for x in 0..inner_width {
            let columns = span(x, inner_width, width);
            let mut sum = [0_u32; 3];
            for line in lines.clone() {
                for pixel in &image.pixels()[line * width + columns.start..line * width + columns.end] {
                    sum = [sum[0] + u32::from(pixel.r()), sum[1] + u32::from(pixel.g()), sum[2] + u32::from(pixel.b())];
                }
            }
            let count = (lines.len() * columns.len()) as u32;
            let [red, green, blue] = sum.map(|sum| (sum / count) as u8);
            pixels[(top + y) * size.0 as usize + left + x] = Color32::from_rgb(red, green, blue);
        }
    }
    ColorImage::new([size.0 as usize, size.1 as usize], pixels)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use rewindeck_engine::sources::Image;
    use rewindeck_ui::scene;

    use super::*;

    fn scene_frame(width: u32, height: u32) -> (ColorImage, Frame) {
        let scene = scene::draw([width as usize, height as usize], 4.0);
        let image = Image::Bgra(scene::bgra(&scene).into());
        (scene, Frame { width, height, at: 0, image })
    }

    #[test]
    fn a_picture_keeps_the_colors_and_the_shape() {
        let (scene, frame) = scene_frame(320, 180);
        let whole = picture(&frame, (320, 180)).unwrap();
        let worst = |channel: usize| {
            let pairs = whole.pixels().iter().zip(scene.pixels());
            pairs.map(|(got, wanted)| u32::from(got.to_array()[channel].abs_diff(wanted.to_array()[channel]))).sum::<u32>()
                / scene.pixels().len() as u32
        };
        assert!((0..3).all(|channel| worst(channel) <= 2), "erro médio por canal: {:?}", [worst(0), worst(1), worst(2)]);

        let (_, tall) = scene_frame(90, 180);
        let small = picture(&tall, OLD_THUMBNAIL).unwrap();
        let line: Vec<bool> = small.pixels()[45 * 160..46 * 160].iter().map(|pixel| *pixel == Color32::BLACK).collect();
        assert!(line[..50].iter().all(|black| *black) && line[110..].iter().all(|black| *black) && !line[80]);
    }

    #[test]
    fn a_picture_comes_back_from_the_disk_and_never_replaces_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("nova/miniatura.png");
        let image = picture(&scene_frame(320, 180).1, THUMBNAIL).unwrap();
        save_png(&path, &image).unwrap();
        assert_eq!(load_thumbnail(&path).unwrap(), image);
        assert!(matches!(save_png(&path, &image), Err(Error::Io(error)) if error.kind() == ErrorKind::AlreadyExists));
        save_png(&folder.path().join("outra.png"), &scene_frame(64, 48).0).unwrap();
        assert!(load_thumbnail(&folder.path().join("outra.png")).is_err(), "só miniatura nossa entra na galeria");
        // As de antes da 0.6 têm metade do tamanho.
        save_png(&folder.path().join("antiga.png"), &ColorImage::filled([160, 90], Color32::RED)).unwrap();
        assert!(load_thumbnail(&folder.path().join("antiga.png")).is_ok());
    }

    #[test]
    fn renaming_keeps_the_folder_the_extension_and_every_other_file() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let videos = folder.path().join("videos");
        fs::create_dir_all(&videos).unwrap();
        let (first, other) = (videos.join("um.mp4"), videos.join("outro.mp4"));
        fs::write(&first, "um").unwrap();
        fs::write(&other, "outro").unwrap();
        save_png(&places.thumbnail(&first), &ColorImage::filled([320, 180], Color32::RED)).unwrap();
        for name in ["", "  ", "..", "a/b", "..\\fora", "C:mal", "pergunta?", "NUL", "com1.antigo", "outro", "OUTRO"] {
            assert!(rename(&first, name, &videos, &places).is_err(), "{name:?}");
        }
        assert!(rename(&folder.path().join("fora.mp4"), "dentro", &videos, &places).is_err());
        let renamed = rename(&first, " Melhor jogada, 1.º dia ", &videos, &places).unwrap();
        assert_eq!(renamed, videos.join("Melhor jogada, 1.º dia.mp4"));
        assert_eq!((fs::read_to_string(&renamed).unwrap(), fs::read_to_string(&other).unwrap()), ("um".into(), "outro".into()));
        assert!(!first.exists() && places.thumbnail(&renamed).exists());
        assert!(rename(&renamed, "melhor jogada, 1.º dia", &videos, &places).is_ok(), "só maiúsculas");
    }

    #[test]
    fn the_list_knows_the_game_of_each_video_and_keeps_the_old_thumbnails() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let videos = folder.path().join("videos");
        let (loose, game) = (videos.join("clipe.mp4"), videos.join("Jogo/clipe.mp4"));
        fs::create_dir_all(videos.join("Jogo/fundo")).unwrap();
        for path in [&loose, &game, &videos.join("Jogo/fundo/c.mp4")] {
            fs::write(path, "vídeo").unwrap();
        }
        save_png(&places.old_thumbnail(&loose), &ColorImage::filled([320, 180], Color32::RED)).unwrap();
        for _ in 0..2 {
            let listed = list(&videos, &places).unwrap();
            assert_eq!(listed.len(), 2);
            let find = |path: &Path| listed.iter().find(|video| video.path == path).unwrap();
            assert!(find(&loose).game.is_none() && find(&loose).thumbnail.is_some());
            assert!(find(&game).game.as_deref() == Some("Jogo") && find(&game).thumbnail.is_none(), "a miniatura é do outro");
        }
        let renamed = rename(&game, "jogada", &videos, &places).unwrap();
        assert_eq!(renamed, videos.join("Jogo/jogada.mp4"), "não sai da pasta do jogo");
    }

    #[test]
    fn only_a_video_of_the_folder_can_be_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places::inside(folder.path());
        let videos = folder.path().join("videos");
        let deeper = videos.join("sub/mais");
        fs::create_dir_all(&deeper).unwrap();
        fs::create_dir(videos.join("pasta.mp4")).unwrap();
        let outside = folder.path().join("fora.mp4");
        for path in [&outside, &videos.join("texto.txt"), &videos.join("a.mp4"), &deeper.join("b.mp4")] {
            fs::write(path, "conteúdo").unwrap();
        }
        let trash: Trash = |path| fs::remove_file(path).map_err(|error| error.to_string());
        let refused = [
            outside.clone(),
            videos.join("../fora.mp4"),
            videos.join("texto.txt"),
            videos.join("pasta.mp4"),
            videos.join("sub/mais/b.mp4"),
            videos.join("sub/../../fora.mp4"),
            videos.join("não existe.mp4"),
            videos.clone(),
        ];
        for path in refused {
            assert!(delete(&path, &videos, &places, trash).is_err(), "{}", path.display());
        }
        assert!(outside.exists() && videos.join("texto.txt").exists() && deeper.join("b.mp4").exists());

        save_png(&places.thumbnail(&videos.join("a.mp4")), &ColorImage::filled([160, 90], Color32::RED)).unwrap();
        delete(&videos.join("a.mp4"), &videos, &places, trash).unwrap();
        assert!(!videos.join("a.mp4").exists() && !places.thumbnail(&videos.join("a.mp4")).exists());
        let game = videos.join("sub/jogo.mp4");
        fs::write(&game, "conteúdo").unwrap();
        delete(&game, &videos, &places, trash).unwrap();
        assert!(!game.exists());

        fs::write(videos.join("c.mp4"), "conteúdo").unwrap();
        assert_eq!(delete(&videos.join("c.mp4"), &videos, &places, |_| Err("sem lixeira".into())), Err("sem lixeira".into()));
        assert!(videos.join("c.mp4").exists());
    }
}
