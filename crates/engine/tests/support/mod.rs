//! Conferência com ferramentas que não são nossas: ffprobe e ffmpeg.
#![allow(dead_code)]

pub mod aac;
pub mod witness;

use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
};

use rewindeck_core::contract::{Codec, SECOND, Tick};
use rewindeck_engine::{disk::Storage, sources::Output};

/// Um arquivo que não espera o disco: 30 minutos simulados são 1.800 idas ao disco, e aqui ninguém puxa a tomada.
struct Unsynced(File);

impl Write for Unsynced {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Seek for Unsynced {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl Output for Unsynced {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn unsynced() -> Storage {
    Storage { open: Box::new(|path| Ok(Box::new(Unsynced(File::create_new(path)?)))), ..Default::default() }
}

/// A máquina do CI não tem ffmpeg. No Mac, a falta dele é falha, e não teste pulado.
pub fn without_ffprobe() -> bool {
    let skip = std::env::var_os("REWINDECK_NO_FFPROBE").is_some_and(|value| value == "1");
    if skip {
        eprintln!("pulado: REWINDECK_NO_FFPROBE=1");
    }
    skip
}

pub fn run(program: &str, arguments: &[&str]) -> Vec<u8> {
    let output = Command::new(program).args(arguments).output().expect(program);
    assert!(output.status.success(), "{program}: {}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{program}: {}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

/// Um valor da trilha de vídeo, como o ffprobe escreve.
pub fn probe(path: &Path, entry: &str) -> String {
    let entries = format!("stream={entry}");
    let path = path.to_str().unwrap();
    let arguments = ["-v", "error", "-count_packets", "-select_streams", "v", "-show_entries", &entries, "-of", "csv=p=0", path];
    String::from_utf8(run("ffprobe", &arguments)).unwrap().trim().trim_end_matches(',').to_owned()
}

/// Instante de cada pacote de uma trilha, em segundos. `stream` é como o ffprobe escolhe: `v`, `a:0`, `a:1`.
pub fn times(path: &Path, stream: &str) -> Vec<f64> {
    let path = path.to_str().unwrap();
    let arguments = ["-v", "error", "-select_streams", stream, "-show_entries", "packet=pts_time", "-of", "csv=p=0", path];
    let times = String::from_utf8(run("ffprobe", &arguments)).unwrap();
    times.lines().map(|time| time.trim_end_matches(',').parse().unwrap()).collect()
}

/// Há um estalo em cada segundo cheio do relógio, na amostra certa. `start` é a hora do primeiro quadro.
pub fn assert_a_click_every_second(path: &Path, start: Tick) {
    let sound = sound(path, "a:0");
    let first = ((SECOND - start % SECOND) % SECOND * 48_000 / SECOND) as usize;
    let loud: Vec<_> = sound.iter().enumerate().filter(|(_, sample)| sample.abs() > 0.5).map(|(at, _)| at).collect();
    let expected: Vec<_> = (first..sound.len()).step_by(48_000).flat_map(|at| at..(at + 48).min(sound.len())).collect();
    assert!(!expected.is_empty());
    assert!(
        loud == expected,
        "{}: {} amostras altas, {} esperadas, primeira em {:?}",
        path.display(),
        loud.len(),
        expected.len(),
        loud.first()
    );
}

/// Decodifica uma trilha de som inteira, só o canal esquerdo, a partir da primeira amostra que toca.
pub fn sound(path: &Path, stream: &str) -> Vec<f32> {
    let map = format!("0:{stream}");
    let arguments = ["-nostdin", "-v", "error", "-i", path.to_str().unwrap(), "-map", &map, "-af", "pan=mono|c0=c0", "-f", "f32le", "-"];
    run("ffmpeg", &arguments).as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
}

/// Posições dos quadros-chave, contadas em pacotes.
pub fn key_frames(path: &Path) -> Vec<usize> {
    let path = path.to_str().unwrap();
    let arguments = ["-v", "error", "-select_streams", "v", "-show_entries", "packet=flags", "-of", "csv=p=0", path];
    let flags = String::from_utf8(run("ffprobe", &arguments)).unwrap();
    flags.lines().enumerate().filter(|(_, line)| line.starts_with('K')).map(|(index, _)| index).collect()
}

/// Decodifica com o ffmpeg e lê o número desenhado em cada quadro.
/// Sem `passthrough` o ffmpeg repete e descarta quadros para forçar taxa constante, e a conferência mente.
pub fn decoded_numbers(path: &Path) -> Vec<u32> {
    let path = path.to_str().unwrap();
    let arguments = [
        "-nostdin",
        "-v",
        "error",
        "-i",
        path,
        "-fps_mode",
        "passthrough",
        "-vf",
        "crop=32:16:0:0",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "-",
    ];
    run("ffmpeg", &arguments).chunks_exact(32 * 16).map(number).collect()
}

pub fn number(luma: &[u8]) -> u32 {
    (0..32).fold(0, |number, bit| {
        let (block, cell) = (bit / 16, bit % 16);
        let (x, y) = (block * 16 + cell % 4 * 4 + 2, cell / 4 * 4 + 2);
        number << 1 | u32::from(luma[y * 32 + x] > 128)
    })
}

/// Um vídeo de verdade, codificado pelo ffmpeg: quadros P que dependem do anterior, sem B, uma chave por segundo
/// e um delimitador no começo de cada quadro.
pub fn encoded_stream(codec: Codec, (width, height): (u32, u32), fps: u32, seconds: u32) -> Vec<u8> {
    let source = format!("testsrc2=size={width}x{height}:rate={fps}:duration={seconds},format=yuv420p");
    let gop = fps.to_string();
    let x265 = format!("aud=1:repeat-headers=1:bframes=0:keyint={fps}:min-keyint={fps}:scenecut=0:log-level=none");
    let options: &[&str] = match codec {
        Codec::H264 => &["libx264", "-preset", "ultrafast", "-bf", "0", "-sc_threshold", "0", "-x264-params", "aud=1", "-f", "h264"],
        Codec::Hevc => &["libx265", "-preset", "ultrafast", "-x265-params", &x265, "-f", "hevc"],
        Codec::Av1 => &["libaom-av1", "-cpu-used", "8", "-usage", "realtime", "-lag-in-frames", "0", "-b:v", "1M", "-f", "obu"],
    };
    let input = ["-nostdin", "-v", "error", "-f", "lavfi", "-i", &source, "-g", &gop, "-c:v"];
    run("ffmpeg", &[&input[..], options, &["-"]].concat())
}

/// Resumo de cada quadro decodificado, na ordem. `path` pode ser um MP4 ou um fluxo elementar.
pub fn frame_hashes(path: &Path) -> Vec<String> {
    let path = path.to_str().unwrap();
    let arguments = ["-nostdin", "-v", "error", "-i", path, "-map", "0:v", "-fps_mode", "passthrough", "-f", "framemd5", "-"];
    let listed = String::from_utf8(run("ffmpeg", &arguments)).unwrap();
    let hashes = listed.lines().filter(|line| !line.starts_with('#'));
    hashes.map(|line| line.rsplit(',').next().unwrap().trim().to_owned()).collect()
}

/// O `AudioSpecificConfig` e os quadros de um fluxo AAC-LC em 48 kHz, estéreo, tirados do ADTS. `silence` amostras vêm antes do som.
pub fn aac_stream(source: &str, seconds: u32, silence: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
    let source = format!("{source}:sample_rate=48000:duration={seconds}");
    let delay = format!("adelay={silence}S:all=1");
    let input = ["-nostdin", "-v", "error", "-f", "lavfi", "-i", &source, "-af", &delay];
    let arguments = [&input[..], &["-ac", "2", "-c:a", "aac", "-b:a", "160k", "-f", "adts", "-"]].concat();
    let stream = run("ffmpeg", &arguments);
    let mut rest = &stream[..];
    let mut frames = Vec::new();
    while let [0xFF, 0xF1, _, high, middle, low, _, ..] = *rest {
        let length = usize::from(high & 0b11) << 11 | usize::from(middle) << 3 | usize::from(low) >> 5;
        frames.push(rest[7..length].to_vec());
        rest = &rest[length..];
    }
    assert!(rest.is_empty());
    (vec![0x11, 0x90], frames)
}
