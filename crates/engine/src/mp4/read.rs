use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    iter,
    path::Path,
};

use mp4_atom::{Atom, DecodeAtom, FourCC, Header, Mdat, Moof, Moov, ReadFrom, Stbl, StszSamples, Traf, Trak};
use rewindeck_core::contract::{Error, SECOND, Tick, Track};

use super::{Sample, TrackIndex, invalid, track_id};

/// Teto de um índice lido para a memória. Trinta minutos a 120 quadros ocupam menos de 5 MB.
const LARGEST_INDEX: u64 = 64 << 20;
/// Teto de amostras por trilha: 38 horas a 120 quadros. Um arquivo hostil pode declarar bilhões em 8 bytes.
const MOST_SAMPLES: usize = 1 << 24;
/// Bit de "não é ponto de partida" nas marcas de uma amostra.
const DEPENDENT: u32 = 0x0001_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Caixas de topo, na ordem, com o tamanho em bytes.
    pub boxes: Vec<(String, u64)>,
    pub frames: u64,
    pub tracks: Vec<TrackIndex>,
    /// Ainda na forma de gravação: ou alguém grava agora, ou o processo morreu no meio.
    pub fragmented: bool,
}

struct TopBox {
    kind: FourCC,
    start: u64,
    body: u64,
    end: u64,
}

impl Summary {
    /// Duração do vídeo. `None`: não há nenhum.
    pub fn length(&self) -> Option<Tick> {
        let video = self.tracks.iter().find(|track| track.size.is_some())?;
        Some((u128::from(video.end()) * SECOND as u128 / u128::from(video.timescale.max(1))) as Tick)
    }
}

/// Lê as caixas de topo e onde está cada amostra, no arquivo terminado ou no interrompido.
pub fn inspect(path: &Path) -> Result<Summary, Error> {
    scan(&mut File::open(path)?)
}

pub(super) fn scan(file: &mut File) -> Result<Summary, Error> {
    let length = file.metadata()?.len();
    let mut summary = Summary { boxes: Vec::new(), frames: 0, tracks: Vec::new(), fragmented: false };
    let mut fragment = None;
    let mut start = 0;
    loop {
        let found = match next_box(file, start, length) {
            Ok(Some(found)) => found,
            Ok(None) => break,
            // O fim de um arquivo interrompido pode ser lixo. O que veio antes vale.
            Err(Error::InvalidFile(_)) if summary.fragmented => break,
            Err(error) => return Err(error),
        };
        summary.boxes.push((found.kind.to_string(), found.end - found.start));
        if found.end > length {
            break;
        }
        // Um `moov` depois dos trechos é a finalização que não chegou a valer.
        if found.kind == Moov::KIND && summary.tracks.is_empty() {
            let moov: Moov = decode(file, &found)?;
            summary.fragmented = moov.mvex.is_some();
            summary.tracks = moov.trak.iter().map(|trak| track(trak, moov.mvhd.timescale)).collect::<Result<_, _>>()?;
        }
        if summary.fragmented && found.kind == Moof::KIND {
            fragment = decode::<Moof>(file, &found).ok().map(|moof| (moof, found.start));
        } else if found.kind == Mdat::KIND
            && let Some((moof, moof_start)) = fragment.take()
            && !append(&mut summary.tracks, &moof.traf, moof_start, found.end)
        {
            break;
        }
        start = found.end;
    }
    let video = track_id(Track::Video);
    let frames =
        summary.tracks.iter().find(|track| track.id == video).ok_or_else(|| Error::InvalidFile("não é um MP4 com vídeo".into()))?;
    summary.frames = frames.samples.len() as u64;
    Ok(summary)
}

/// Menos de 8 bytes no fim é o cabeçalho que o processo morto não terminou de escrever.
fn next_box(file: &mut File, start: u64, length: u64) -> Result<Option<TopBox>, Error> {
    if length - start < 8 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(start))?;
    let header = match Header::read_from(file) {
        Err(mp4_atom::Error::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(Error::InvalidFile("cabeçalho cortado".into()));
        }
        header => header.map_err(invalid)?,
    };
    let body = file.stream_position()?;
    let end = header.size.map_or(Some(length), |size| body.checked_add(size as u64));
    let end = end.ok_or_else(|| Error::InvalidFile("caixa maior que o possível".into()))?;
    Ok(Some(TopBox { kind: header.kind, start, body, end }))
}

fn decode<A: DecodeAtom>(file: &mut File, found: &TopBox) -> Result<A, Error> {
    let size = found.end - found.body;
    if size > LARGEST_INDEX {
        return Err(Error::InvalidFile("índice grande demais".into()));
    }
    let mut body = Vec::new();
    file.seek(SeekFrom::Start(found.body))?;
    file.take(size).read_to_end(&mut body)?;
    A::decode_atom(&Header { kind: found.kind, size: Some(body.len()) }, &mut &body[..]).map_err(invalid)
}

fn track(trak: &Trak, movie_timescale: u32) -> Result<TrackIndex, Error> {
    let missing = |what: &str| Error::InvalidFile(format!("trilha sem {what}"));
    let table = &trak.mdia.minf.stbl;
    let entry = table.stsd.codecs.first().cloned().ok_or_else(|| missing("codec"))?;
    let timescale = trak.mdia.mdhd.timescale;
    if timescale == 0 {
        return Err(missing("escala de tempo"));
    }
    // A espera de antes do som e o que ele pula: o contrário do que `describe` escreve.
    let edits = || trak.edts.iter().flat_map(|edts| &edts.elst).flat_map(|list| &list.entries);
    let delay = edits().find_map(|edit| edit.media_time).unwrap_or(0) as u32;
    let wait = edits().next().filter(|edit| edit.media_time.is_none()).map_or(0, |edit| edit.segment_duration);
    // O teto, de um dia, é para um arquivo hostil não estourar as contas de tempo.
    let wait = (u128::from(wait) * u128::from(timescale) / u128::from(movie_timescale.max(1))).min(u32::MAX.into()) as u64;
    let size = entry.visual().map(|visual| (visual.width, visual.height));
    let reordered = table.ctts.is_some();
    let mut track = TrackIndex { id: trak.tkhd.track_id, timescale, samples: Vec::new(), entry, size, delay, reordered };
    track.samples = samples(table, track.frame_bytes())?;
    track.samples.iter_mut().for_each(|sample| sample.start += wait);
    Ok(track)
}

/// As tabelas do arquivo terminado, desfeitas em uma linha por amostra. No som sem compressão, uma por trecho.
fn samples(table: &Stbl, frame_bytes: Option<u32>) -> Result<Vec<Sample>, Error> {
    let offsets: Vec<u64> = match (&table.co64, &table.stco) {
        (Some(wide), _) => wide.entries.clone(),
        (None, Some(narrow)) => narrow.entries.iter().map(|&offset| offset.into()).collect(),
        (None, None) => Vec::new(),
    };
    let mut sizes: Box<dyn Iterator<Item = u32>> = match &table.stsz.samples {
        StszSamples::Identical { count, size } => Box::new(iter::repeat_n(*size, *count as usize)),
        StszSamples::Different { sizes } => Box::new(sizes.iter().copied()),
    };
    let mut durations = table.stts.entries.iter().flat_map(|entry| iter::repeat_n(entry.sample_delta, entry.sample_count as usize));
    let mut keys = table.stss.as_ref().map(|keys| keys.entries.iter().copied().peekable());
    let mut groups = table.stsc.entries.iter().peekable();
    let mut per_chunk = 0;
    let mut samples: Vec<Sample> = Vec::new();
    let mut start = 0;
    let broken = || Error::InvalidFile("as tabelas do índice não combinam".into());
    for (number, &chunk) in (1..).zip(&offsets) {
        while let Some(group) = groups.next_if(|group| group.first_chunk <= number) {
            per_chunk = group.samples_per_chunk;
        }
        let mut offset = chunk;
        let mut push = |duration: u32, size: u32, key: bool| {
            samples.push(Sample { start, duration, size, offset, key });
            start += u64::from(duration);
            offset = offset.saturating_add(size.into());
            samples.len()
        };
        if let Some(bytes) = frame_bytes {
            push(per_chunk, per_chunk.checked_mul(bytes).ok_or_else(broken)?, true);
            continue;
        }
        for _ in 0..per_chunk {
            let (Some(size), Some(duration)) = (sizes.next(), durations.next()) else { return Err(broken()) };
            let count = push(duration, size, true);
            if count > MOST_SAMPLES {
                return Err(Error::InvalidFile("amostras demais".into()));
            }
        }
    }
    if let Some(keys) = &mut keys {
        for (number, sample) in (1..).zip(&mut samples) {
            sample.key = keys.next_if_eq(&number).is_some();
        }
    }
    Ok(samples)
}

/// Junta um trecho ao índice, se os dados dele estiverem todos no arquivo.
fn append(tracks: &mut [TrackIndex], runs: &[Traf], moof_start: u64, end: u64) -> bool {
    let mut found = Vec::new();
    for traf in runs {
        let Some(position) = tracks.iter().position(|track| track.id == traf.tfhd.track_id) else { return false };
        let Some(samples) = fragment(&tracks[position], traf, moof_start, end) else { return false };
        found.push((position, samples));
    }
    found.into_iter().for_each(|(position, samples)| tracks[position].samples.extend(samples));
    true
}

fn fragment(track: &TrackIndex, traf: &Traf, moof_start: u64, end: u64) -> Option<Vec<Sample>> {
    let mut start = traf.tfdt.as_ref().map_or(track.end(), |time| time.base_media_decode_time);
    let mut samples = Vec::new();
    for run in &traf.trun {
        let mut offset = moof_start.checked_add_signed(run.data_offset?.into())?;
        let mut push = |duration: u32, size: u32, flags: u32| {
            samples.push(Sample { start, duration, size, offset, key: flags & DEPENDENT == 0 });
            start = start.checked_add(duration.into())?;
            offset = offset.checked_add(size.into())?;
            (offset <= end && track.samples.len() + samples.len() <= MOST_SAMPLES).then_some(())
        };
        if let Some(bytes) = track.frame_bytes() {
            let count = u32::try_from(run.samples.len()).ok()?;
            push(count, count.checked_mul(bytes)?, 0)?;
            continue;
        }
        for sample in &run.samples {
            let flags = sample.flags.or(traf.tfhd.default_sample_flags).unwrap_or(0);
            push(sample.duration.or(traf.tfhd.default_sample_duration)?, sample.size.or(traf.tfhd.default_sample_size)?, flags)?;
        }
    }
    Some(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspected(bytes: &[u8]) -> Result<Summary, Error> {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), bytes).unwrap();
        inspect(file.path())
    }

    #[test]
    fn hostile_files_are_refused_without_panicking() {
        assert!(inspected(b"").is_err());
        assert!(inspected(b"isto nao e um video").is_err());
        assert!(inspected(b"\0\0\0\x07moov").is_err());
        assert!(inspected(b"\0\0\0\x01mdat\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF").is_err());
        assert!(inspected(b"\0\0\0\x01mdat\0\0").is_err());
        assert!(inspected(b"\0\0\0\x10moov\0\0\0\xFFtrak").is_err());
    }
}
