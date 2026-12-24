//! Fase 0: o monitor principal por Windows Graphics Capture e por Desktop Duplication, um quadro por segundo.
//!
//! prova-captura wgc|dda|ambos <segundos> <pasta fora do repositório>
//! prova-captura janela livre|protegida <segundos>
//! prova-captura tamanho

mod capture;
mod window;

use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    time::{Duration, Instant},
};

use capture::{Dda, Image, Source, Wgc};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const COLUMNS: usize = 32;
const ROWS: usize = 18;
/// Bloco preto: nenhum pixel passa disto (0 a 255).
const BLACK_MAX: u8 = 8;
/// Bloco com imagem no outro método: a média passa disto.
const LIT_MEAN: u8 = 32;

#[derive(Clone, Copy)]
struct Cell {
    max: u8,
    mean: u8,
}

struct Sample {
    second: u64,
    grid: Option<Vec<Cell>>,
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["janela", kind @ ("livre" | "protegida"), seconds] => window::show(kind == "protegida", seconds.parse()?),
        ["tamanho"] => {
            // SAFETY: sem ponteiros; primeira chamada desta thread.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
            window::resize()
        }
        [mode @ ("wgc" | "dda" | "ambos"), seconds, folder] => compare(mode, seconds.parse()?, Path::new(folder)),
        _ => Err("uso: wgc|dda|ambos <segundos> <pasta>, janela livre|protegida <segundos>, ou tamanho".into()),
    }
}

fn compare(mode: &str, seconds: u64, folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let start = Instant::now();
    let (wgc, dda) = std::thread::scope(|scope| {
        let wgc = (mode != "dda").then(|| scope.spawn(|| run::<Wgc>("wgc", start, seconds, folder)));
        let dda = (mode != "wgc").then(|| scope.spawn(|| run::<Dda>("dda", start, seconds, folder)));
        let join = |handle: Option<std::thread::ScopedJoinHandle<Result<Vec<Sample>>>>| {
            handle.map(|handle| handle.join().unwrap_or_else(|_| Err("a thread caiu".into())))
        };
        (join(wgc), join(dda))
    });
    for (name, result) in [("wgc", &wgc), ("dda", &dda)] {
        match result {
            Some(Err(error)) => println!("{name}: não rodou: {error}"),
            Some(Ok(samples)) => {
                println!("{name}: {} de {seconds} segundos com imagem", samples.iter().filter(|s| s.grid.is_some()).count())
            }
            None => {}
        }
    }
    let (Some(Ok(wgc)), Some(Ok(dda))) = (wgc, dda) else { return Ok(()) };
    for (wgc, dda) in wgc.iter().zip(&dda) {
        let (Some(a), Some(b)) = (&wgc.grid, &dda.grid) else { continue };
        let (only_wgc, only_dda) = (holes(a, b), holes(b, a));
        if only_wgc + only_dda > 0 {
            println!("segundo {}: preto só no wgc em {only_wgc} blocos, só no dda em {only_dda}, de {}", wgc.second, COLUMNS * ROWS);
        }
    }
    println!("comparação terminada; nenhuma linha acima quer dizer nenhuma diferença");
    Ok(())
}

/// Blocos pretos em `a` que têm imagem em `b`.
fn holes(a: &[Cell], b: &[Cell]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.max <= BLACK_MAX && b.mean >= LIT_MEAN).count()
}

/// Abre a fonte e segue até o fim do tempo. Falha no meio vira linha no relatório e nova tentativa.
fn run<S: Source>(name: &str, start: Instant, seconds: u64, folder: &Path) -> Result<Vec<Sample>> {
    // SAFETY: sem ponteiros; primeira chamada desta thread.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let mut report = BufWriter::new(File::create(folder.join(format!("{name}.csv")))?);
    writeln!(report, "segundo;quadros;idade_ms;largura;altura;blocos_pretos;luz_media;protegido;eventos")?;
    let mut source: Option<S> = None;
    let mut events: Vec<String> = Vec::new();
    let mut failing = false;
    let mut samples = Vec::new();
    for second in 1..=seconds {
        let due = start + Duration::from_secs(second);
        let mut frames = 0;
        while Instant::now() < due {
            let result = match &mut source {
                None => S::open().map(|opened| {
                    events.push(format!("abriu em {} ms", start.elapsed().as_millis()));
                    source = Some(opened);
                    failing = false;
                }),
                Some(source) => source.poll(&mut events).map(|count| frames += count),
            };
            if let Err(error) = result {
                // Uma linha por falha, não uma por tentativa.
                if !failing {
                    events.push(format!("falhou em {} ms: {error}", start.elapsed().as_millis()));
                }
                failing = true;
                source = None;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let image = match &mut source {
            Some(source) => source.image().unwrap_or_else(|error| {
                events.push(format!("leitura: {error}"));
                None
            }),
            None => None,
        };
        let events = std::mem::take(&mut events).join(" | ").replace(['\r', '\n', ';'], " ");
        let grid = image.as_ref().map(grid);
        match (&image, &grid) {
            (Some(image), Some(grid)) => {
                save(image, &folder.join(format!("{name}-{second:04}.png")))?;
                let black = grid.iter().filter(|cell| cell.max <= BLACK_MAX).count();
                let light = grid.iter().map(|cell| usize::from(cell.mean)).sum::<usize>() / grid.len();
                let (age, width, height) = (image.age.as_millis(), image.width, image.height);
                writeln!(report, "{second};{frames};{age};{width};{height};{black};{light};{};{events}", image.protected)?;
            }
            _ => writeln!(report, "{second};{frames};;;;;;;{events}")?,
        }
        report.flush()?;
        samples.push(Sample { second, grid });
    }
    Ok(samples)
}

fn grid(image: &Image) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(COLUMNS * ROWS);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let (mut max, mut sum, mut count) = (0, 0, 0);
            for y in row * image.height / ROWS..(row + 1) * image.height / ROWS {
                for x in column * image.width / COLUMNS..(column + 1) * image.width / COLUMNS {
                    let at = (y * image.width + x) * 4;
                    let [blue, green, red] = [image.bgra[at], image.bgra[at + 1], image.bgra[at + 2]].map(u32::from);
                    let luma = (54 * red + 183 * green + 19 * blue) / 256;
                    max = max.max(luma);
                    sum += luma;
                    count += 1;
                }
            }
            cells.push(Cell { max: max as u8, mean: (sum / count.max(1)) as u8 });
        }
    }
    cells
}

fn save(image: &Image, path: &Path) -> Result<()> {
    let rgb: Vec<u8> = image.bgra.as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect();
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), image.width as u32, image.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
