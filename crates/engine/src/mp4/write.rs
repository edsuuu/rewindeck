use std::{
    fs::File,
    io::{Seek, SeekFrom},
};

use mp4_atom::{
    Co64, Dinf, Dref, DrefEntry, Edts, Elst, ElstEntry, Encode, Ftyp, Hdlr, Mdhd, Mdia, Mfhd, Minf, Moof, Moov, Mvex, Mvhd, Smhd, Stbl,
    Stsc, StscEntry, Stsd, Stss, Stsz, StszSamples, Stts, SttsEntry, Tfdt, Tfhd, Tkhd, Traf, Trak, Trex, Trun, TrunEntry, TrunSamples, Url,
    Vmhd,
};
use rewindeck_core::{
    audio,
    contract::{Codec, Error, Packet, SECOND, Tick, Track},
};

use super::{Sample, TrackIndex, codec, invalid, read, track_id};
use crate::sources::{AudioCodec, CodecConfig, Output};

/// Guarda o lugar do cabeçalho de 64 bits do `mdat`, que só entra na finalização.
const FREE: [u8; 16] = [0, 0, 0, 16, b'f', b'r', b'e', b'e', 0, 0, 0, 0, 0, 0, 0, 0];
const KEY_FLAGS: u32 = 0x0200_0000;
const DEPENDENT_FLAGS: u32 = 0x0101_0000;

/// Uma trilha de som da gravação.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundTrack {
    pub track: Track,
    pub codec: AudioCodec,
    /// Amostras que o codificador põe antes da primeira de verdade.
    pub delay: u32,
}

struct OpenTrack {
    index: TrackIndex,
    /// Bytes das amostras que ainda não foram para o disco.
    open: Vec<u8>,
    open_samples: usize,
}

/// Um fragmento por quadro-chave, com o vídeo e o som do mesmo intervalo.
/// Largar sem `finish` deixa um arquivo fragmentado válido.
pub struct Writer {
    output: Box<dyn Output>,
    codec: Codec,
    start: Tick,
    /// Tamanho do `ftyp`, onde fica a reserva para o cabeçalho do `mdat`.
    reserve_at: u64,
    length: u64,
    fragments: u32,
    /// O vídeo é sempre a primeira.
    tracks: Vec<OpenTrack>,
}

impl Writer {
    /// `output` precisa estar vazio. `start` é o instante zero do arquivo.
    pub fn new(output: Box<dyn Output>, video: &CodecConfig, fps: u32, sound: &[SoundTrack], start: Tick) -> Result<Self, Error> {
        Self::open(output, video.codec, tracks(video, fps, sound)?, start)
    }

    /// Como `new`, com trilhas de som que vêm de outro arquivo, ainda sem amostras. O arquivo começa no instante zero.
    pub(crate) fn with_sound(output: Box<dyn Output>, video: &CodecConfig, fps: u32, sound: Vec<TrackIndex>) -> Result<Self, Error> {
        Self::open(output, video.codec, [tracks(video, fps, &[])?, sound].concat(), 0)
    }

    fn open(output: Box<dyn Output>, codec: Codec, tracks: Vec<TrackIndex>, start: Tick) -> Result<Self, Error> {
        let tracks = tracks.into_iter().map(OpenTrack::from).collect();
        let mut header = file_type()?;
        let reserve_at = header.len() as u64;
        let mut writer = Self { output, codec, start, reserve_at, length: 0, fragments: 0, tracks };
        header.extend(FREE);
        header.extend(writer.movie(true)?);
        writer.append(&header)?;
        Ok(writer)
    }

    /// Retoma um arquivo nosso que ficou pela metade, só para terminar. `None` quando ele já está terminado.
    ///
    /// Nada é cortado: o que não deu para ler no fim fica no arquivo, fora do índice.
    pub(crate) fn resume(mut file: File) -> Result<Option<Self>, Error> {
        let summary = read::scan(&mut file)?;
        if !summary.fragmented {
            return Ok(None);
        }
        let [(_, reserve_at), (reserve, size), ..] = &summary.boxes[..] else { return Ok(None) };
        if (reserve.as_str(), *size) != ("free", FREE.len() as u64) {
            return Err(Error::InvalidFile("não é uma gravação interrompida do Rewindeck".into()));
        }
        if summary.frames == 0 {
            return Err(Error::InvalidFile("a gravação parou antes do primeiro segundo e não tem nenhum quadro".into()));
        }
        let length = file.seek(SeekFrom::End(0))?;
        let mut tracks: Vec<_> = summary.tracks.into_iter().map(OpenTrack::from).collect();
        tracks.sort_by_key(|track| track.index.id);
        Ok(Some(Self { output: Box::new(file), codec: Codec::default(), start: 0, reserve_at: *reserve_at, length, fragments: 0, tracks }))
    }

    /// Bytes que já estão no disco, inteiros.
    pub(crate) fn length(&self) -> u64 {
        self.length
    }

    /// Som de antes do começo fica de fora. O resto entra na ordem em que chega.
    pub fn push(&mut self, packet: &Packet) -> Result<(), Error> {
        let id = track_id(packet.track);
        let Some(position) = self.tracks.iter().position(|track| track.index.id == id) else {
            return Err(Error::Encoder(format!("pacote de uma trilha que a gravação não tem: {:?}", packet.track)));
        };
        if packet.track == Track::Video {
            return self.push_picture(packet);
        }
        if packet.pts < self.start {
            return Ok(());
        }
        self.tracks[position].add(packet, self.start, &packet.data);
        Ok(())
    }

    /// Um pacote de som de outro arquivo, com o tempo que ele já tem na escala da trilha.
    pub(crate) fn push_copied(&mut self, id: u32, sample: Sample, data: &[u8]) -> Result<(), Error> {
        let track = self.tracks.iter_mut().find(|track| track.index.id == id);
        let track = track.ok_or_else(|| Error::Encoder(format!("a trilha {id} não existe no arquivo novo")))?;
        track.index.samples.push(sample);
        track.hold(data);
        Ok(())
    }

    fn push_picture(&mut self, packet: &Packet) -> Result<(), Error> {
        let video = &mut self.tracks[0];
        if video.index.samples.is_empty() && !packet.key {
            return Err(Error::Encoder("a gravação precisa começar em quadro-chave".into()));
        }
        // O fragmento leva a duração do último quadro, que só este sabe.
        video.index.close(packet.pts - self.start);
        if packet.key {
            self.write_fragment()?;
        }
        let data = codec::sample(self.codec, &packet.data)?;
        self.tracks[0].add(packet, self.start, &data);
        Ok(())
    }

    /// Fecha em `end`, que é quando o último quadro sai da tela, e transforma o arquivo em MP4 comum.
    pub fn finish(&mut self, end: Tick) -> Result<(), Error> {
        self.tracks[0].index.close(end - self.start);
        self.write_fragment()?;
        self.seal()
    }

    /// Escreve o índice e troca o cabeçalho. Até a troca o arquivo é um fragmentado válido; depois dela, um MP4 comum.
    /// Nada é copiado.
    pub(crate) fn seal(&mut self) -> Result<(), Error> {
        let media_length = self.length - self.reserve_at;
        let movie = self.movie(false)?;
        self.append(&movie)?;
        self.output.seek(SeekFrom::Start(self.reserve_at))?;
        self.output.write_all(&media_header(media_length))?;
        self.output.sync()?;
        Ok(())
    }

    /// Escreve de uma vez e manda para o disco: processo morto perde só o fragmento aberto.
    fn write_fragment(&mut self) -> Result<(), Error> {
        let data: usize = self.tracks.iter().map(|track| track.open.len()).sum();
        let too_big = |_| Error::Encoder("mais de 4 GB sem quadro-chave".into());
        let size = u32::try_from(data + 8).map_err(too_big)?;
        if data == 0 {
            return Ok(());
        }
        let mfhd = Mfhd { sequence_number: self.fragments + 1 };
        let mut moof = Moof { mfhd, traf: self.tracks.iter().filter_map(OpenTrack::fragment).collect() };
        // A primeira passada só mede a caixa, para saber onde os dados vão começar.
        let mut fragment = Vec::new();
        moof.encode(&mut fragment).map_err(invalid)?;
        let header = fragment.len() + 8;
        let mut at = header;
        for (traf, track) in moof.traf.iter_mut().zip(self.tracks.iter().filter(|track| track.open_samples > 0)) {
            traf.trun[0].data_offset = Some(i32::try_from(at).map_err(too_big)?);
            at += track.open.len();
        }
        fragment.clear();
        fragment.reserve(header + data);
        moof.encode(&mut fragment).map_err(invalid)?;
        fragment.extend(size.to_be_bytes());
        fragment.extend(b"mdat");
        self.tracks.iter().for_each(|track| fragment.extend(&track.open));

        let mut offset = self.length + header as u64;
        self.append(&fragment)?;
        self.fragments += 1;
        for track in &mut self.tracks {
            let first = track.index.samples.len() - track.open_samples;
            for sample in &mut track.index.samples[first..] {
                sample.offset = offset;
                offset += u64::from(sample.size);
            }
            track.open.clear();
            track.open_samples = 0;
        }
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.output.write_all(bytes)?;
        self.output.sync()?;
        self.length += bytes.len() as u64;
        Ok(())
    }

    fn movie(&self, fragmented: bool) -> Result<Vec<u8>, Error> {
        movie(self.tracks.iter().map(|track| &track.index), fragmented)
    }
}

/// As trilhas de um arquivo novo, sem amostras. O vídeo é sempre a primeira.
pub(crate) fn tracks(video: &CodecConfig, fps: u32, sound: &[SoundTrack]) -> Result<Vec<TrackIndex>, Error> {
    let track = |id, timescale, entry, size, delay| TrackIndex { id, timescale, samples: Vec::new(), entry, size, delay, reordered: false };
    let size = Some((video.width as u16, video.height as u16));
    let mut tracks = vec![track(track_id(Track::Video), fps * 1000, codec::video_entry(video)?, size, 0)];
    let sound = sound.iter().map(|sound| track(track_id(sound.track), audio::RATE, codec::sound_entry(&sound.codec), None, sound.delay));
    tracks.extend(sound);
    Ok(tracks)
}

pub(super) fn file_type() -> Result<Vec<u8>, Error> {
    let brands = [b"isom", b"iso6", b"mp41"].map(Into::into).to_vec();
    let mut bytes = Vec::new();
    Ftyp { major_brand: b"isom".into(), minor_version: 512, compatible_brands: brands }.encode(&mut bytes).map_err(invalid)?;
    Ok(bytes)
}

/// Cabeçalho de `mdat` com o tamanho em 64 bits. `length` conta com ele.
pub(super) fn media_header(length: u64) -> [u8; 16] {
    let mut header = *b"\0\0\0\x01mdat\0\0\0\0\0\0\0\0";
    header[8..].copy_from_slice(&length.to_be_bytes());
    header
}

/// O `moov` do começo não tem amostras e anuncia fragmentos; o do fim tem o índice inteiro.
pub(super) fn movie<'a>(tracks: impl Iterator<Item = &'a TrackIndex> + Clone, fragmented: bool) -> Result<Vec<u8>, Error> {
    let (end, timescale) = tracks.clone().next().map_or((0, 1), |video| (video.end(), video.timescale));
    let trex = |track: &TrackIndex| Trex { track_id: track.id, default_sample_description_index: 1, ..Default::default() };
    let movie = Moov {
        mvhd: Mvhd {
            timescale,
            duration: Some(end),
            next_track_id: tracks.clone().map(|track| track.id).max().unwrap_or(0) + 1,
            ..Default::default()
        },
        mvex: fragmented.then(|| Mvex { mehd: None, trex: tracks.clone().map(trex).collect() }),
        trak: tracks.map(|track| track.describe(end, timescale)).collect(),
        ..Default::default()
    };
    let mut bytes = Vec::new();
    movie.encode(&mut bytes).map_err(invalid)?;
    Ok(bytes)
}

/// Fechar o arquivo também solta a trava, mas o Windows faz isso quando tem tempo, e quem abre logo depois acharia o arquivo em uso.
impl Drop for Writer {
    fn drop(&mut self) {
        self.output.unlock();
    }
}

/// De ticks para a escala de uma trilha, com arredondamento.
pub(crate) fn scaled(tick: Tick, timescale: u32) -> u64 {
    ((tick.max(0) as u128 * u128::from(timescale) + SECOND as u128 / 2) / SECOND as u128) as u64
}

impl From<TrackIndex> for OpenTrack {
    fn from(index: TrackIndex) -> Self {
        Self { index, open: Vec::new(), open_samples: 0 }
    }
}

impl OpenTrack {
    /// O lugar no arquivo só é conhecido quando o fragmento é escrito.
    fn add(&mut self, packet: &Packet, start: Tick, data: &[u8]) {
        let sample = Sample { start: 0, duration: 0, size: data.len() as u32, offset: 0, key: packet.key };
        self.index.push(sample, packet.pts - start, packet.duration);
        self.hold(data);
    }

    /// Guarda os bytes da amostra que acabou de entrar no índice.
    fn hold(&mut self, data: &[u8]) {
        self.open.extend(data);
        self.open_samples += 1;
    }

    fn fragment(&self) -> Option<Traf> {
        let samples = &self.index.samples[self.index.samples.len() - self.open_samples..];
        let first = samples.first()?;
        let mut tfhd = Tfhd { track_id: self.index.id, default_base_is_moof: true, ..Default::default() };
        let samples = if let Some(bytes) = self.index.frame_bytes() {
            (tfhd.default_sample_duration, tfhd.default_sample_size) = (Some(1), Some(bytes));
            tfhd.default_sample_flags = Some(KEY_FLAGS);
            TrunSamples::Inherited { count: (self.open.len() / bytes as usize) as u32, first_flags: None }
        } else {
            let entry = |sample: &Sample| TrunEntry {
                duration: Some(sample.duration),
                size: Some(sample.size),
                flags: Some(if sample.key { KEY_FLAGS } else { DEPENDENT_FLAGS }),
                cts: None,
            };
            TrunSamples::Explicit(samples.iter().map(entry).collect())
        };
        Some(Traf {
            tfhd,
            tfdt: Some(Tfdt { base_media_decode_time: first.start }),
            trun: vec![Trun { data_offset: Some(0), samples }],
            ..Default::default()
        })
    }
}

impl TrackIndex {
    /// Põe uma amostra no fim, no tempo certo. `at` conta do começo do arquivo.
    ///
    /// O som é contínuo: só o primeiro pacote olha o relógio, e os outros vêm logo depois do anterior. Se ele começa antes do arquivo,
    /// a sobra é pulada como o atraso do codificador.
    pub(crate) fn push(&mut self, sample: Sample, at: Tick, duration: Tick) {
        let video = self.size.is_some();
        if video {
            self.close(at);
        } else if self.samples.is_empty() {
            self.delay += scaled(-at, self.timescale) as u32;
        }
        let start = if video || self.samples.is_empty() { scaled(at, self.timescale) } else { self.end() };
        self.samples.push(Sample { start, duration: scaled(duration, self.timescale) as u32, ..sample });
    }

    /// Um quadro fica na tela até o seguinte, mesmo que tiques tenham sido pulados entre os dois.
    pub(crate) fn close(&mut self, next: Tick) {
        let next = scaled(next, self.timescale);
        if let Some(last) = self.samples.last_mut() {
            last.duration = next.saturating_sub(last.start) as u32;
        }
    }

    /// A trilha no `moov`. `movie_end` e `movie_scale` são do filme, que segue o vídeo.
    fn describe(&self, movie_end: u64, movie_scale: u32) -> Trak {
        let (width, height) = self.size.unwrap_or_default();
        let sound = self.size.is_none();
        let (handler, name) = match self.id {
            id if id == track_id(Track::Video) => (b"vide", "Video"),
            id if id == track_id(Track::System) => (b"soun", "System"),
            _ => (b"soun", "Microphone"),
        };
        Trak {
            tkhd: Tkhd {
                track_id: self.id,
                duration: Some(movie_end),
                enabled: true,
                in_movie: true,
                volume: u8::from(sound).into(),
                width: width.into(),
                height: height.into(),
                ..Default::default()
            },
            edts: sound.then(|| self.edits(movie_end, movie_scale)).flatten(),
            mdia: Mdia {
                mdhd: Mdhd {
                    timescale: self.timescale,
                    duration: Some(self.samples.iter().map(|sample| u64::from(sample.duration)).sum()),
                    language: "und".into(),
                    ..Default::default()
                },
                hdlr: Hdlr { handler: handler.into(), name: name.into() },
                minf: Minf {
                    vmhd: (!sound).then(Vmhd::default),
                    smhd: sound.then(Smhd::default),
                    dinf: Dinf { dref: Dref { entries: vec![DrefEntry::Url(Url::default())] } },
                    stbl: self.table(),
                    ..Default::default()
                },
                elng: None,
            },
            ..Default::default()
        }
    }

    /// Lista de edição do som: tira o atraso do codificador, espera se o som começa depois do vídeo e acaba junto com ele.
    fn edits(&self, movie_end: u64, movie_scale: u32) -> Option<Edts> {
        let edit = |segment_duration, media_time| ElstEntry { segment_duration, media_time, media_rate: 1.into() };
        let delay = u64::from(self.delay);
        let Some(first) = self.samples.first() else {
            // No começo da gravação só o atraso é conhecido. O resto vai no tempo de cada fragmento.
            return (delay > 0).then(|| Edts { elst: Some(Elst { entries: vec![edit(0, Some(delay))] }) });
        };
        let to_movie = |time: u64| (u128::from(time) * u128::from(movie_scale) / u128::from(self.timescale)) as u64;
        let wait = to_movie(first.start.saturating_sub(delay));
        let skipped = delay.saturating_sub(first.start);
        let playable = to_movie((self.end() - first.start).saturating_sub(skipped));
        let mut entries = vec![edit(playable.min(movie_end.saturating_sub(wait)), Some(skipped))];
        if wait > 0 {
            entries.insert(0, edit(wait, None));
        }
        Some(Edts { elst: Some(Elst { entries }) })
    }

    fn table(&self) -> Stbl {
        // Quantas amostras do MP4 cada linha nossa representa, e a duração de cada uma.
        let frame_bytes = self.frame_bytes();
        let unit = |sample: &Sample| frame_bytes.map_or((1, sample.duration), |bytes| (sample.size / bytes, 1));
        let mut times: Vec<SttsEntry> = Vec::new();
        // Amostras vizinhas no arquivo formam um pedaço: onde ele começa, onde acaba e quantas tem.
        let mut chunks: Vec<(u64, u64, u32)> = Vec::new();
        for sample in &self.samples {
            let (count, delta) = unit(sample);
            match times.last_mut() {
                Some(last) if last.sample_delta == delta => last.sample_count += count,
                _ => times.push(SttsEntry { sample_count: count, sample_delta: delta }),
            }
            let end = sample.offset + u64::from(sample.size);
            match chunks.last_mut() {
                Some((_, last_end, total)) if *last_end == sample.offset => (*last_end, *total) = (end, *total + count),
                _ => chunks.push((sample.offset, end, count)),
            }
        }
        let mut groups: Vec<StscEntry> = Vec::new();
        for (first_chunk, &(_, _, samples_per_chunk)) in (1..).zip(&chunks) {
            if groups.last().is_none_or(|last| last.samples_per_chunk != samples_per_chunk) {
                groups.push(StscEntry { first_chunk, samples_per_chunk, sample_description_index: 1 });
            }
        }
        let sizes = match frame_bytes {
            Some(size) => StszSamples::Identical { count: times.first().map_or(0, |all| all.sample_count), size },
            None => StszSamples::Different { sizes: self.samples.iter().map(|sample| sample.size).collect() },
        };
        let keys = || Stss { entries: (1..).zip(&self.samples).filter(|(_, sample)| sample.key).map(|(number, _)| number).collect() };
        Stbl {
            stsd: Stsd { codecs: vec![self.entry.clone()] },
            stts: Stts { entries: times },
            stss: self.size.is_some().then(keys),
            stsc: Stsc { entries: groups },
            stsz: Stsz { samples: sizes },
            co64: Some(Co64 { entries: chunks.iter().map(|(offset, _, _)| *offset).collect() }),
            ..Default::default()
        }
    }
}
