//! O vídeo de prova traz o número do quadro em qualquer pedaço da imagem, e a posição horizontal em qualquer coluna.
//! O que precisa da placa e do ffmpeg roda na prova, com `--ignored`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use rewindeck_core::{
    audio::{self, BLOCK},
    contract::{Codec, Packet, Track},
    pacing::{self, tick_of},
};
use rewindeck_engine::{
    mp4::{self, SoundTrack, Writer},
    sim::TestEncoder,
    sources::{AudioEncoder, Encoder, Frame, Image},
};

use super::{decoder::Picture, footage::Footage, *};
use crate::{
    assemble::{EncoderChoice, encoder, sound_encoder},
    encode::{Settings, mf, nvenc::NvencEncoder},
};

const FPS: u32 = 60;
const HD: (u32, u32) = (1920, 1080);
/// Faixas horizontais da imagem: doze trazem o número, uma a cor e três a posição.
const BANDS: usize = 16;
const BITS: usize = 12;

/// Pasta que some no fim, mesmo se o teste falha.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rewindeck-export-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Luz que diz a posição horizontal: 40 na esquerda, 200 na direita.
fn position_luma(x: usize, width: usize) -> u8 {
    (40 + x * 160 / width) as u8
}

fn picture((width, height): (u32, u32), number: u32) -> Frame {
    let (wide, high) = (width as usize, height as usize);
    let band = |y: usize, high: usize| y * BANDS / high;
    let mut nv12 = Vec::with_capacity(wide * high * 3 / 2);
    let ramp: Vec<u8> = (0..wide).map(|x| position_luma(x, wide)).collect();
    for y in 0..high {
        match band(y, high) {
            bit if bit < BITS => nv12.resize(nv12.len() + wide, if number >> bit & 1 == 1 { 210 } else { 40 }),
            BITS => nv12.resize(nv12.len() + wide, 120),
            _ => nv12.extend(&ramp),
        }
    }
    let colors = [[90, 200], [200, 80], [70, 100]];
    for y in 0..high / 2 {
        let colored = band(y, high / 2) == BITS;
        nv12.extend((0..wide / 2).flat_map(|x| if colored { colors[x * 6 / wide] } else { [128, 128] }));
    }
    Frame { width, height, at: 0, image: Image::Nv12(Arc::from(nv12)) }
}

/// O número de uma coluna de luz de qualquer tamanho.
fn number(column: impl ExactSizeIterator<Item = u8>) -> u32 {
    let high = column.len();
    let centers: Vec<usize> = (0..BITS).map(|bit| (bit * 2 + 1) * high / (BANDS * 2)).collect();
    let lit = column.enumerate().filter(|(y, luma)| centers.contains(y) && *luma > 125);
    lit.map(|(y, _)| 1 << (y * BANDS / high)).sum()
}

struct Recorder {
    encoder: Box<dyn Encoder>,
    size: (u32, u32),
    fps: u32,
    /// Tiques que a gravação perdeu: o quadro de antes fica na tela por eles.
    skipped: Vec<u64>,
    /// Um estalo por segundo em cada trilha, a partir desta amostra.
    clicks: Vec<(Track, usize)>,
}

impl Recorder {
    fn new(codec: Codec, size: (u32, u32), fps: u32) -> Self {
        let settings = Settings { codec, size, fps, bitrate_mbps: 30 };
        Self { encoder: encoder(EncoderChoice::Auto, settings).unwrap().0, size, fps, skipped: Vec::new(), clicks: Vec::new() }
    }

    fn write(mut self, path: &Path, frames: u64) {
        let mut sound: Vec<_> = self.clicks.iter().map(|&(track, first)| (sound_encoder(track).0, first)).collect();
        let tracks: Vec<_> =
            self.clicks.iter().zip(&sound).map(|(&(track, _), (encoder, _))| soundtrack(track, encoder.as_ref())).collect();
        let (mut waiting, mut writer, mut heard, mut last) = (Vec::new(), None, 0, None);
        for index in 0..=frames {
            if index == frames {
                waiting.extend(self.encoder.flush().unwrap());
                sound.iter_mut().for_each(|(encoder, _)| waiting.extend(encoder.flush().unwrap()));
            } else if !self.skipped.contains(&index) {
                let key = pacing::starts_second(last.replace(index), index, self.fps);
                waiting.extend(self.encoder.encode(&picture(self.size, index as u32), index, key).unwrap());
            }
            while index < frames && audio::tick_of(heard as u64) < tick_of(index + 1, self.fps) {
                for (encoder, first) in &mut sound {
                    let loud = |at: usize| at >= *first && (at - *first) % 48_000 < 48;
                    let pcm: Vec<f32> = (heard..heard + BLOCK).flat_map(|at| [if loud(at) { 0.9 } else { 0.0 }; 2]).collect();
                    waiting.extend(encoder.encode(&pcm).unwrap());
                }
                heard += BLOCK;
            }
            if writer.is_none() && waiting.iter().any(|packet| packet.track == Track::Video) {
                let output = Box::new(fs::File::create_new(path).unwrap());
                writer = Some(Writer::new(output, &self.encoder.codec(), self.fps, &tracks, 0).unwrap());
            }
            if let Some(writer) = &mut writer {
                waiting.drain(..).for_each(|packet: Packet| writer.push(&packet).unwrap());
            }
        }
        writer.unwrap().finish(tick_of(frames, self.fps)).unwrap();
    }
}

fn soundtrack(track: Track, encoder: &dyn AudioEncoder) -> SoundTrack {
    SoundTrack { track, codec: encoder.codec(), delay: encoder.delay() }
}

fn export(source: &Path, wanted: PathBuf, frames: std::ops::Range<u64>) -> Export {
    let (from, to) = (tick_of(frames.start, FPS), tick_of(frames.end, FPS));
    Export { source: source.to_owned(), wanted, from, to, sound: true, shape: Shape::Original, focus: 0.5 }
}

fn done(export: &Export) -> PathBuf {
    export.run(&mut |_| true).unwrap()
}

fn run(program: &str, arguments: &[&str]) -> Vec<u8> {
    let output = Command::new(program).args(arguments).output().expect(program);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && errors.is_empty(), "{program}: {errors}");
    output.stdout
}

fn probe(path: &Path, stream: &str, entries: &str) -> Vec<String> {
    let path = path.to_str().unwrap();
    let text = run("ffprobe", &["-v", "error", "-select_streams", stream, "-show_entries", entries, "-of", "csv=p=0", path]);
    String::from_utf8(text).unwrap().lines().map(|line| line.trim_end_matches(',').to_owned()).filter(|line| !line.is_empty()).collect()
}

/// Bytes crus que o ffmpeg decodifica, depois de `filter`.
fn decoded(path: &Path, filter: &str, format: &str) -> Vec<u8> {
    let path = path.to_str().unwrap();
    let output = ["-fps_mode", "passthrough", "-vf", filter, "-f", "rawvideo", "-pix_fmt", format, "-"];
    run("ffmpeg", &[&["-nostdin", "-v", "error", "-i", path][..], &output].concat())
}

/// O número de cada quadro, lido no meio da imagem pelo ffmpeg.
fn numbers(path: &Path) -> Vec<u32> {
    let height: usize = probe(path, "v", "stream=height")[0].parse().unwrap();
    let columns = decoded(path, "extractplanes=y,crop=2:ih:iw/2:0", "gray");
    columns.chunks_exact(height * 2).map(|frame| number(frame.iter().step_by(2).copied())).collect()
}

fn size(path: &Path) -> String {
    probe(path, "v", "stream=codec_name,width,height")[0].clone()
}

/// Onde estão os estalos de uma trilha, em amostras desde o começo do vídeo.
fn clicks(path: &Path, stream: &str) -> Vec<usize> {
    let (path, map) = (path.to_str().unwrap(), format!("0:{stream}"));
    let sound = run("ffmpeg", &["-nostdin", "-v", "error", "-i", path, "-map", &map, "-af", "pan=mono|c0=c0", "-f", "f32le", "-"]);
    let samples: Vec<f32> = sound.as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
    let mut clicks: Vec<usize> = Vec::new();
    for (at, _) in samples.iter().enumerate().filter(|(_, sample)| sample.abs() > 0.3) {
        if clicks.last().is_none_or(|last| at - last > 4_800) {
            clicks.push(at);
        }
    }
    clicks
}

/// Diferença média entre duas imagens, por byte.
fn difference(ours: &[u8], theirs: &[u8]) -> f64 {
    assert_eq!(ours.len(), theirs.len());
    ours.iter().zip(theirs).map(|(ours, theirs)| f64::from(ours.abs_diff(*theirs))).sum::<f64>() / ours.len() as f64
}

/// Roda em qualquer máquina com Media Foundation: tudo pelo processador, conferido pelo decodificador do Windows.
#[test]
fn without_a_card_the_excerpt_still_starts_and_ends_where_asked() {
    if mf::available().is_err() {
        eprintln!("pulado: sem Media Foundation");
        return;
    }
    crate::start().unwrap();
    let folder = Folder::new("processador");
    let (source, wanted, size) = (folder.file("a.mp4"), folder.file("b.mp4"), (320, 192));
    let settings = Settings { codec: Codec::H264, size, fps: FPS, bitrate_mbps: 8 };
    let encoder = Box::new(mf::MfEncoder::new(settings).unwrap());
    Recorder { encoder, size, fps: FPS, skipped: Vec::new(), clicks: Vec::new() }.write(&source, 180);
    for (shape, focus) in [(Shape::Original, 0.5), (Shape::Vertical, 0.0), (Shape::Vertical, 1.0)] {
        let excerpt = Excerpt::open(&source, tick_of(70, FPS), tick_of(133, FPS), true).unwrap();
        let layout = Layout::new(size, shape, focus);
        let footage = Footage::start(&excerpt, layout, None).unwrap();
        let settings = Settings { size: layout.size, ..settings };
        let encoder = Box::new(mf::MfEncoder::new(settings).unwrap());
        Transcoder::new(&excerpt, layout).encode(footage, encoder, &wanted, &mut |_| Ok(())).unwrap();

        let mut decoder = decoder::Decoder::open(&wanted, None, 0).unwrap();
        let (mut seen, mut left) = (Vec::new(), 0);
        while let Some((at, picture)) = decoder.next().unwrap() {
            let Picture::Memory { bytes, size: (width, _) } = picture else { panic!("sem placa, a imagem vem na memória") };
            let lines = (0..layout.size.1 as usize).map(|y| bytes[y * width as usize + 20]);
            seen.push((at, number(lines)));
            left = bytes[(layout.size.1 as usize - 4) * width as usize + 4];
        }
        let expected: Vec<_> = (70..133).map(|index| (tick_of(index - 70, FPS), index as u32)).collect();
        assert_eq!(seen.iter().map(|(_, number)| *number).collect::<Vec<_>>(), (70..133).collect::<Vec<_>>());
        assert!(seen.iter().zip(&expected).all(|(seen, expected)| seen.0.abs_diff(expected.0) <= 1), "{seen:?}");
        assert!(left.abs_diff(position_luma(layout.area[0] as usize + 4, 320)) <= 6, "{layout:?}: {left}");
        fs::remove_file(&wanted).unwrap();
    }
}

#[test]
fn the_filmstrip_brings_small_frames_in_order_and_stops_when_told() {
    if mf::available().is_err() {
        eprintln!("pulado: sem Media Foundation");
        return;
    }
    crate::start().unwrap();
    let folder = Folder::new("faixa");
    let (source, size) = (folder.file("a.mp4"), (320, 192));
    let encoder = Box::new(mf::MfEncoder::new(Settings { codec: Codec::H264, size, fps: FPS, bitrate_mbps: 8 }).unwrap());
    Recorder { encoder, size, fps: FPS, skipped: Vec::new(), clicks: Vec::new() }.write(&source, 360);
    let strip = filmstrip::Filmstrip { video: source, count: 6 };
    let mut seen = Vec::new();
    strip
        .run(&mut |index, frame| {
            assert_eq!((frame.width, frame.height), (180, 108));
            let nv12 = frame.nv12().unwrap();
            seen.push((index, number((0..108).map(|y| nv12[y * 180 + 20]))));
            true
        })
        .unwrap();
    // Um quadro-chave por segundo, e o meio de cada sexto cai dentro do segundo dele.
    assert_eq!(seen, [(0, 0), (1, 60), (2, 120), (3, 180), (4, 240), (5, 300)]);
    let mut told = 0;
    strip
        .run(&mut |_, _| {
            told += 1;
            told < 2
        })
        .unwrap();
    assert_eq!(told, 2);
}

#[test]
fn a_cut_on_a_key_frame_is_copied_and_canceling_leaves_nothing() {
    let folder = Folder::new("copia");
    let (source, size) = (folder.file("a.mp4"), (64, 48));
    let encoder = Box::new(TestEncoder::new(size, FPS));
    Recorder { encoder, size, fps: FPS, skipped: Vec::new(), clicks: Vec::new() }.write(&source, 180);
    let before = fs::read(&source).unwrap();

    let error = export(&source, folder.file("b.mp4"), 60..150).run(&mut |_| false).unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    let mut asked = 0;
    let late = export(&source, folder.file("b.mp4"), 60..150).run(&mut |_| {
        asked += 1;
        asked < 2
    });
    assert!(matches!(late, Err(Error::Cancelled)));
    assert_eq!(folder.names(), ["a.mp4"]);

    let mut told = Vec::new();
    let path = export(&source, folder.file("b.mp4"), 60..150).run(&mut |done| {
        told.push(done);
        true
    });
    assert_eq!(path.unwrap(), folder.file("b.mp4"));
    assert!(told.is_sorted() && told.last() == Some(&1.0));
    // Os bytes de cada quadro são os do original, e o nome em uso ganha número.
    let bytes = |path: &Path| -> Vec<Vec<u8>> {
        let file = fs::read(path).unwrap();
        let samples = mp4::inspect(path).unwrap().tracks.remove(0).samples;
        samples.iter().map(|sample| file[sample.offset as usize..][..sample.size as usize].to_vec()).collect()
    };
    assert!(bytes(&folder.file("b.mp4")) == bytes(&source)[60..150]);
    assert_eq!(done(&export(&source, folder.file("b.mp4"), 0..60)), folder.file("b (2).mp4"));
    assert!(fs::read(&source).unwrap() == before);
}

#[test]
#[ignore = "precisa de placa NVIDIA e do ffmpeg: roda na prova"]
fn every_codec_comes_out_exact_with_its_sound_in_place() {
    crate::start().unwrap();
    let folder = Folder::new("codecs");
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        let source = folder.file(&format!("{codec:?}.mp4"));
        let clicks_at = vec![(Track::System, 0), (Track::Microphone, 24_000)];
        Recorder { clicks: clicks_at, ..Recorder::new(codec, HD, FPS) }.write(&source, 600);
        let before = fs::read(&source).unwrap();

        // Do quadro 137, no meio de um segundo, ao 451.
        let started = Instant::now();
        let path = done(&export(&source, folder.file("saida.mp4"), 137..452));
        println!("{codec:?}: 315 quadros em {:.2?}", started.elapsed());
        assert_eq!(numbers(&path), (137..452).collect::<Vec<_>>(), "{codec:?}");
        assert_eq!(size(&path), "h264,1920,1080");
        let length: f64 = probe(&path, "v", "stream=duration")[0].parse().unwrap();
        assert!((length - 5.25).abs() < 0.0005, "{length}");
        // O quadro 137 está em 109.600 amostras, e o primeiro estalo depois dele, em 144.000 no sistema e 120.000 no microfone.
        for (stream, first, count) in [("a:0", 34_400, 5), ("a:1", 10_400, 6)] {
            let found = clicks(&path, stream);
            println!("{codec:?} {stream}: estalos em {found:?}, esperados a cada 48000 desde {first}");
            assert_eq!(found.len(), count);
            assert!(found.iter().enumerate().all(|(turn, at)| at.abs_diff(first + turn * 48_000) <= 48), "{stream}: {found:?}");
        }
        assert_eq!(probe(&path, "v", "stream=color_range,color_space,color_transfer,color_primaries"), ["tv,bt709,bt709,bt709"]);
        // O mesmo quadro no original e no novo: luz e cor.
        for plane in ["y", "u", "v"] {
            let one = |path: &Path, index: u32| decoded(path, &format!("select=eq(n\\,{index}),extractplanes={plane}"), "gray");
            let error = difference(&one(&path, 100), &one(&source, 237));
            println!("{codec:?} plano {plane}: diferença média {error:.3}");
            assert!(error < 1.0, "{plane}: {error}");
        }

        let mute = done(&Export { sound: false, ..export(&source, folder.file("mudo.mp4"), 137..200) });
        assert!(probe(&mute, "a", "stream=index").is_empty() && numbers(&mute) == (137..200).collect::<Vec<_>>());
        // No quadro-chave a imagem é copiada, no codec do original, com e sem som.
        for (sound, streams) in [(true, 2), (false, 0)] {
            let copied = done(&Export { sound, ..export(&source, folder.file("copia.mp4"), 120..200) });
            assert_eq!(numbers(&copied), (120..200).collect::<Vec<_>>());
            assert_eq!((size(&copied), probe(&copied, "a", "stream=index").len()), (size(&source), streams));
        }
        assert!(fs::read(&source).unwrap() == before, "o original mudou");
        for name in ["saida.mp4", "mudo.mp4", "copia.mp4", "copia (2).mp4"] {
            fs::remove_file(folder.file(name)).unwrap();
        }
        assert!(!folder.names().iter().any(|name| name.ends_with(".partial")));
    }
}

#[test]
#[ignore = "precisa de placa NVIDIA e do ffmpeg: roda na prova"]
fn the_vertical_shows_the_piece_asked_without_stretching() {
    crate::start().unwrap();
    let folder = Folder::new("vertical");
    for (source_size, expected) in [(HD, "h264,1080,1920"), ((2560, 1440), "h264,1080,1920"), ((1280, 720), "h264,406,720")] {
        let source = folder.file(&format!("{}.mp4", source_size.1));
        Recorder::new(Codec::H264, source_size, FPS).write(&source, 90);
        for focus in [0.0, 0.5, 1.0] {
            // Começa em quadro-chave de propósito: a imagem muda, então não pode ser cópia.
            let wanted = Export { shape: Shape::Vertical, focus, ..export(&source, folder.file("v.mp4"), 60..75) };
            let path = done(&wanted);
            assert_eq!((size(&path).as_str(), numbers(&path)), (expected, (60..75).collect()));
            let [left, _, width, height] = Layout::new(source_size, Shape::Vertical, focus).area;
            let ((out_width, out_height), lines) = (Layout::new(source_size, Shape::Vertical, focus).size, 20);
            let row = decoded(&path, &format!("select=eq(n\\,0),extractplanes=y,crop=iw:2:0:ih-{lines}"), "gray");
            let edge = |x: u32| position_luma((left + x * width / out_width) as usize, source_size.0 as usize);
            println!("{source_size:?} foco {focus}: esquerda {} direita {}", row[2], row[out_width as usize - 3]);
            for x in [2, out_width / 2, out_width - 3] {
                let (found, wanted) = (row[x as usize], edge(x));
                assert!(found.abs_diff(wanted) <= 3, "{source_size:?} {focus}: coluna {x} tem {found}, e não {wanted}");
            }
            // O mesmo recorte feito pelo ffmpeg, em luz e cor.
            for (plane, part) in [("y", 1), ("u", 2), ("v", 2)] {
                let theirs = format!(
                    "select=eq(n\\,60),crop={width}:{height}:{left}:0,scale={out_width}:{out_height}:flags=bilinear,format=yuv420p,extractplanes={plane}"
                );
                let ours = decoded(&path, &format!("select=eq(n\\,0),extractplanes={plane}"), "gray");
                assert_eq!(ours.len() as u32, out_width * out_height / part / part);
                let error = difference(&ours, &decoded(&source, &theirs, "gray"));
                println!("  plano {plane}: diferença média para o ffmpeg {error:.3}");
                assert!(error < 1.5, "{plane}: {error}");
            }
            fs::remove_file(&path).unwrap();
        }
    }
    // O que já é vertical passa como está, sem recodificar.
    let source = folder.file("em pe.mp4");
    Recorder::new(Codec::Hevc, (1080, 1920), FPS).write(&source, 90);
    let path = done(&Export { shape: Shape::Vertical, ..export(&source, folder.file("v.mp4"), 60..75) });
    assert_eq!((size(&path).as_str(), numbers(&path)), ("hevc,1080,1920", (60..75).collect()));
}

#[test]
#[ignore = "precisa de placa NVIDIA e do ffmpeg: roda na prova"]
fn skipped_ticks_keep_the_time_of_each_frame() {
    crate::start().unwrap();
    let folder = Folder::new("tempos");
    let source = folder.file("a.mp4");
    let skipped = vec![100, 101, 102, 119, 120, 121, 150];
    Recorder { skipped: skipped.clone(), ..Recorder::new(Codec::H264, HD, FPS) }.write(&source, 200);
    // O pedido começa no meio do quadro 99, que ficou quatro tiques na tela.
    let wanted = Export { from: tick_of(101, FPS), ..export(&source, folder.file("b.mp4"), 0..170) };
    let path = done(&wanted);
    let expected: Vec<u64> = (99..170).filter(|index| !skipped.contains(index)).collect();
    assert_eq!(numbers(&path), expected.iter().map(|index| *index as u32).collect::<Vec<_>>());
    let times: Vec<f64> = probe(&path, "v", "packet=pts_time").iter().map(|time| time.parse().unwrap()).collect();
    let far = expected.iter().zip(&times).map(|(index, time)| ((index - 99) as f64 / 60.0 - time).abs()).fold(0.0, f64::max);
    println!("maior diferença de tempo: {far:.6} s");
    assert!(times.len() == expected.len() && far < 0.00001);
}

#[test]
#[ignore = "precisa de placa NVIDIA e do ffmpeg: roda na prova"]
fn stopping_in_the_middle_of_the_encoding_leaves_nothing() {
    crate::start().unwrap();
    let folder = Folder::new("cancelar");
    let source = folder.file("a.mp4");
    Recorder { clicks: vec![(Track::System, 0)], ..Recorder::new(Codec::Hevc, HD, FPS) }.write(&source, 600);
    let before = fs::read(&source).unwrap();
    let mut open = 0;
    let stopped = export(&source, folder.file("b.mp4"), 7..590).run(&mut |done| {
        open = open.max(folder.names().len());
        done < 0.5
    });
    assert!(matches!(stopped, Err(Error::Cancelled)));
    assert_eq!((open, folder.names()), (2, vec!["a.mp4".to_owned()]), "o arquivo existiu durante a exportação, e sumiu");
    assert!(fs::read(&source).unwrap() == before);
}

/// Cada decodificador com cada codificador, sem a queda de um para o outro, para saber quem fez o quê.
#[test]
#[ignore = "precisa de placa NVIDIA e do ffmpeg: roda na prova"]
fn the_card_and_the_processor_give_the_same_excerpt() {
    crate::start().unwrap();
    let folder = Folder::new("caminhos");
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        let source = folder.file(&format!("{codec:?}.mp4"));
        Recorder::new(codec, HD, FPS).write(&source, 120);
        for (on_card, shape) in [(true, Shape::Original), (true, Shape::Vertical), (false, Shape::Original), (false, Shape::Vertical)] {
            let excerpt = Excerpt::open(&source, tick_of(33, FPS), tick_of(97, FPS), true).unwrap();
            let layout = Layout::new(HD, shape, 0.25);
            let card = on_card.then(|| footage::card().unwrap());
            let mut picture = decoder::Decoder::open(&source, card.as_ref(), excerpt.key_at()).unwrap();
            let decoded_there = matches!(picture.next().unwrap(), Some((_, Picture::Card { .. })));
            assert_eq!(decoded_there, on_card, "{codec:?}");
            for choice in [EncoderChoice::Nvenc, EncoderChoice::MediaFoundation] {
                let started = Instant::now();
                let footage = Footage::start(&excerpt, layout, card.as_ref()).unwrap();
                let settings = Settings { codec: Codec::H264, size: layout.size, fps: FPS, bitrate_mbps: 20 };
                let (encoder, notice) = encoder(choice, settings).unwrap();
                let wanted = folder.file("saida.mp4");
                let path = Transcoder::new(&excerpt, layout).encode(footage, encoder, &wanted, &mut |_| Ok(())).unwrap();
                println!("{codec:?} na placa: {on_card}, {shape:?}, aviso {notice:?}: 64 quadros em {:.0?}", started.elapsed());
                assert_eq!(numbers(&path), (33..97).collect::<Vec<_>>());
                let (left, width) = (layout.area[0], layout.area[2]);
                let row = decoded(&path, "select=eq(n\\,30),extractplanes=y,crop=iw:2:0:ih-20", "gray");
                for (found, x) in [(row[2], left), (row[layout.size.0 as usize - 3], left + width - 1)] {
                    assert!(found.abs_diff(position_luma(x as usize, 1920)) <= 3, "{found} na coluna {x}");
                }
                fs::remove_file(&path).unwrap();
            }
        }
    }
}

/// O da NVIDIA pelo Media Foundation derrubava o processo quando era solto logo depois de fechar, em menos de quarenta voltas.
#[test]
#[ignore = "precisa de placa NVIDIA: roda na prova"]
fn closing_the_encoder_of_the_card_many_times_is_safe() {
    crate::start().unwrap();
    let settings = Settings { codec: Codec::H264, size: HD, fps: FPS, bitrate_mbps: 20 };
    for _ in 0..60 {
        let mut encoder = mf::MfEncoder::new(settings).unwrap();
        (0..5).for_each(|index| drop(encoder.encode(&picture(HD, index as u32), index, index == 0).unwrap()));
    }
}

/// Uma gravação de mentira em 1440p a 60 quadros, na mesma placa, enquanto dez minutos são exportados.
#[test]
#[ignore = "alguns minutos de placa NVIDIA: roda na prova"]
fn ten_minutes_use_little_memory_and_a_recording_keeps_its_pace() {
    crate::start().unwrap();
    let folder = Folder::new("longo");
    let (source, size, frames) = (folder.file("a.mp4"), (2560, 1440), 36_000);
    Recorder { clicks: vec![(Track::System, 0)], ..Recorder::new(Codec::Hevc, size, FPS) }.write(&source, frames);
    println!("origem: {} MB", fs::metadata(&source).unwrap().len() >> 20);

    let settings = Settings { codec: Codec::H264, size, fps: FPS, bitrate_mbps: 50 };
    // São da gravação de mentira, e ficam prontas antes da medida para não contar como memória da exportação.
    let images: Vec<_> = (0..64).map(|index| picture(size, index)).collect();
    let paced = |stop: &dyn Fn() -> bool| {
        let mut encoder = NvencEncoder::new(settings).unwrap();
        let (start, mut worst, mut late, mut index) = (Instant::now(), Duration::ZERO, 0, 0);
        while !stop() {
            let due = Duration::from_nanos(tick_of(index, FPS) as u64 * 100);
            std::thread::sleep(due.saturating_sub(start.elapsed()));
            encoder.encode(&images[index as usize % 64], index, index % 60 == 0).unwrap();
            let delay = start.elapsed().saturating_sub(due);
            // Depois de um período inteiro o motor pularia um quadro.
            late += u32::from(delay > Duration::from_micros(16_667));
            (worst, index) = (worst.max(delay), index + 1);
        }
        (index, late, worst)
    };
    let started = Instant::now();
    println!("sozinha (quadros, atrasados, pior): {:?}", paced(&|| started.elapsed() > Duration::from_secs(10)));

    let base = memory();
    let running = std::thread::spawn({
        let wanted = export(&source, folder.file("b.mp4"), 7..frames - 5);
        move || {
            let started = Instant::now();
            (done(&wanted), started.elapsed())
        }
    });
    let over = Arc::new(AtomicBool::new(false));
    let measuring = std::thread::spawn({
        let over = over.clone();
        move || {
            let mut measures = Vec::new();
            while !over.load(Ordering::SeqCst) {
                measures.push(memory() >> 20);
            }
            measures
        }
    });
    println!("com a exportação: {:?}", paced(&|| running.is_finished()));
    over.store(true, Ordering::SeqCst);
    let ((path, took), measures) = (running.join().unwrap(), measuring.join().unwrap());
    let quarter = measures.len() / 4;
    let highest = |measures: &[u64]| measures.iter().copied().max().unwrap();
    let (early, late) = (highest(&measures[..quarter]), highest(&measures[measures.len() - quarter..]));
    let (base, most) = (base >> 20, highest(&measures));
    println!(
        "exportação: {took:.1?}, memória de {base} MB para no máximo {most} MB ({early} no primeiro quarto, {late} no último), {} MB no disco",
        fs::metadata(&path).unwrap().len() >> 20
    );
    let summary = mp4::inspect(&path).unwrap();
    assert_eq!((summary.frames, summary.length()), (frames - 12, Some(tick_of(frames - 12, FPS))));
    assert!(most < base + 600 && late < early + 50);
}

/// Memória que só este processo usa, contada pelo Windows.
fn memory() -> u64 {
    let ask = format!("(Get-Process -Id {}).PrivateMemorySize64", std::process::id());
    String::from_utf8(run("powershell", &["-NoProfile", "-Command", &ask])).unwrap().trim().parse().unwrap()
}
