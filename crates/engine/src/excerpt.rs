//! Um trecho de um vídeo terminado, que vira arquivo novo de dois jeitos: copiado como está, ou com a imagem refeita por quem chama
//! e o som copiado.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    mem,
    ops::Range,
    path::{Path, PathBuf},
    vec,
};

use rewindeck_core::contract::{Error, Packet, SECOND, Tick, Track};

use crate::{
    disk::OpenFile,
    mp4::{self, Pieces, Sample, TrackIndex, Writer},
    partial::Partial,
    recording,
    sources::CodecConfig,
};

pub struct Excerpt {
    source: PathBuf,
    /// O vídeo inteiro.
    video: TrackIndex,
    /// O som inteiro, uma trilha para cada uma do original.
    sound: Vec<TrackIndex>,
    /// Posições dos quadros do trecho.
    frames: Range<usize>,
    /// Onde o trecho acaba, na escala do vídeo.
    end: u64,
}

impl Excerpt {
    /// Do quadro que está na tela em `from` até o que está na tela logo antes de `to`. Sem `sound`, o som fica de fora.
    pub fn open(source: &Path, from: Tick, to: Tick, sound: bool) -> Result<Self, Error> {
        let refused = |why: &str| Err(Error::InvalidFile(why.into()));
        if to <= from {
            return refused("o corte precisa acabar depois de começar");
        }
        let summary = mp4::inspect(source)?;
        if summary.fragmented {
            return refused("a gravação deste vídeo não terminou");
        }
        let mut tracks = summary.tracks;
        if tracks.iter().any(|track| track.reordered()) {
            return refused("só dá para cortar vídeos gravados pelo Rewindeck");
        }
        tracks.sort_by_key(|track| track.id != mp4::track_id(Track::Video));
        let video = tracks.remove(0);
        let (from, end) = (mp4::scaled(from, video.timescale), mp4::scaled(to, video.timescale).min(video.end()));
        if from >= video.end() {
            return refused("o corte começa depois do fim do vídeo");
        }
        if end <= from {
            return refused("o corte precisa acabar depois de começar");
        }
        let first = video.samples.partition_point(|sample| sample.start <= from).saturating_sub(1);
        let frames = first..video.samples.partition_point(|sample| sample.start < end);
        if !sound {
            tracks.clear();
        }
        Ok(Self { source: source.to_owned(), video, sound: tracks, frames, end })
    }

    /// O primeiro quadro decodifica sozinho, e `copy` começa nele.
    pub fn starts_on_key(&self) -> bool {
        self.key() == self.frames.start
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    /// Largura e altura do original.
    pub fn size(&self) -> (u32, u32) {
        self.video.size.map_or((0, 0), |(width, height)| (width.into(), height.into()))
    }

    /// Quadros por segundo. Os nossos vídeos o trazem na escala de tempo; nos outros vale a média.
    pub fn fps(&self) -> u32 {
        let (timescale, end) = (self.video.timescale, self.video.end().max(1));
        if timescale.is_multiple_of(1_000) {
            return timescale / 1_000;
        }
        let frames = self.video.samples.len() as u64 * u64::from(timescale);
        u32::try_from((frames + end / 2) / end).unwrap_or(1).max(1)
    }

    /// Bits por segundo da imagem: os do arquivo inteiro, ou os do trecho, se ele tem mais. Num vídeo quase todo parado, a parte
    /// com movimento gasta mais que a média.
    pub fn bitrate(&self) -> u64 {
        let rate = |samples: &[Sample], length: u64| {
            let bits: u128 = samples.iter().map(|sample| u128::from(sample.size) * 8).sum();
            (bits * u128::from(self.video.timescale) / u128::from(length.max(1))) as u64
        };
        let whole = rate(&self.video.samples, self.video.end());
        let length = self.end - self.start();
        // Em menos de um segundo, um quadro-chave sozinho faria a conta subir demais.
        if length < u64::from(self.video.timescale) { whole } else { whole.max(rate(&self.video.samples[self.frames.clone()], length)) }
    }

    /// Hora do quadro-chave de onde a decodificação precisa partir, no relógio do original.
    pub fn key_at(&self) -> Tick {
        self.tick(self.video.samples[self.key()].start)
    }

    /// De quando a quando cada quadro do trecho fica na tela, no relógio do original.
    pub fn pictures(&self) -> Vec<Range<Tick>> {
        let samples = &self.video.samples[self.frames.clone()];
        let ends = samples.iter().skip(1).map(|sample| sample.start).chain([self.end]);
        samples.iter().zip(ends).map(|(sample, end)| self.tick(sample.start)..self.tick(end)).collect()
    }

    /// Copia tudo sem recodificar, a partir do quadro-chave em ou antes do primeiro quadro. `step` recebe quanto já foi, de 0 a 1,
    /// antes de cada bloco, e um erro dela desfaz tudo. O nome ganha número se `wanted` já existe.
    pub fn copy(self, wanted: &Path, step: &mut dyn FnMut(f32) -> Result<(), Error>) -> Result<PathBuf, Error> {
        let start = self.video.samples[self.key()].start;
        let sound = self.sound_from(start);
        let Self { source, mut video, end, .. } = self;
        video.keep(start, end);
        let mut tracks = [vec![video], sound].concat();

        // Na ordem do arquivo de origem, para ler em linha reta e copiar em pedaços grandes.
        let mut samples: Vec<_> = tracks.iter_mut().flat_map(|track| &mut track.samples).collect();
        samples.sort_by_key(|sample| sample.offset);
        let mut pieces = Pieces::default();
        for sample in samples {
            sample.offset = pieces.add(&source, sample.offset, sample.size);
        }
        let mut partial = create(wanted)?;
        mp4::assemble(partial.output.as_mut(), &pieces, &mut tracks, step)?;
        Ok(partial.publish()?)
    }

    /// Começa um arquivo com a imagem que vai chegar por `Rewrite::push`, e o som do original copiado.
    pub fn rewrite(&self, wanted: &Path, video: &CodecConfig) -> Result<Rewrite, Error> {
        let kept = self.sound_from(self.start());
        let mut partial = create(wanted)?;
        // O `Writer` fica com o arquivo, e o `partial`, com o nome dele.
        let output = mem::replace(&mut partial.output, Box::new(io::empty()));
        let writer = Writer::with_sound(output, video, self.fps(), kept.iter().map(TrackIndex::emptied).collect())?;
        let sound = kept.into_iter().map(|track| CopiedSound::open(&self.source, track)).collect::<Result<_, _>>()?;
        Ok(Rewrite { writer, partial, sound, length: self.tick(self.end) - self.tick(self.start()) })
    }

    /// Cada trilha com o que toca de `start` até o fim do trecho.
    fn sound_from(&self, start: u64) -> Vec<TrackIndex> {
        let timescale = u128::from(self.video.timescale);
        let mut tracks = self.sound.clone();
        for track in &mut tracks {
            let scale = |time: u64| ((u128::from(time) * u128::from(track.timescale) + timescale / 2) / timescale) as u64;
            track.keep(scale(start), scale(self.end));
        }
        tracks.retain(|track| !track.samples.is_empty());
        tracks
    }

    fn start(&self) -> u64 {
        self.video.samples[self.frames.start].start
    }

    /// Posição do quadro-chave em ou antes do primeiro quadro.
    fn key(&self) -> usize {
        self.video.samples[..=self.frames.start].iter().rposition(|sample| sample.key).unwrap_or(0)
    }

    /// Arredonda para cima, como `pacing::tick_of`: a hora de um quadro é a mesma que a gravação deu a ele.
    fn tick(&self, time: u64) -> Tick {
        (u128::from(time) * SECOND as u128).div_ceil(self.video.timescale.into()) as Tick
    }
}

fn create(wanted: &Path) -> io::Result<Partial> {
    let mut open: OpenFile = Box::new(recording::create);
    Partial::create(wanted, &mut open)
}

/// O arquivo novo de um trecho com a imagem refeita. Largar sem `finish` não deixa nada para trás.
pub struct Rewrite {
    /// Vem antes de `partial` para o arquivo ser fechado antes de ser apagado.
    writer: Writer,
    partial: Partial,
    sound: Vec<CopiedSound>,
    length: Tick,
}

impl Rewrite {
    /// Um quadro codificado. O `pts` conta do começo do trecho, e o primeiro precisa ser quadro-chave.
    pub fn push(&mut self, packet: &Packet) -> Result<(), Error> {
        // O quadro-chave fecha o intervalo anterior, e o som dele precisa ir junto.
        if packet.key {
            self.copy_sound(packet.pts)?;
        }
        self.writer.push(packet)
    }

    /// Termina e dá o nome final, com número se o pedido já existe.
    pub fn finish(mut self) -> Result<PathBuf, Error> {
        self.copy_sound(Tick::MAX)?;
        self.writer.finish(self.length)?;
        // A trava só sai com o `Writer`, depois da troca de nome: a limpeza de outro Rewindeck não leva o arquivo no meio.
        Ok(self.partial.publish()?)
    }

    fn copy_sound(&mut self, until: Tick) -> Result<(), Error> {
        self.sound.iter_mut().try_for_each(|sound| sound.copy(until, &mut self.writer))
    }
}

/// Uma trilha de som que passa do original para o arquivo novo, pacote por pacote.
struct CopiedSound {
    source: File,
    id: u32,
    timescale: u32,
    samples: vec::IntoIter<Sample>,
}

impl CopiedSound {
    fn open(source: &Path, track: TrackIndex) -> Result<Self, Error> {
        Ok(Self { source: File::open(source)?, id: track.id, timescale: track.timescale, samples: track.samples.into_iter() })
    }

    /// Os pacotes que começam antes de `until`.
    fn copy(&mut self, until: Tick, writer: &mut Writer) -> Result<(), Error> {
        let until = mp4::scaled(until, self.timescale);
        while let Some(sample) = self.samples.as_slice().first().filter(|sample| sample.start < until).cloned() {
            self.samples.next();
            let mut data = vec![0; sample.size as usize];
            self.source.seek(SeekFrom::Start(sample.offset))?;
            self.source.read_exact(&mut data)?;
            writer.push_copied(self.id, sample, &data)?;
        }
        Ok(())
    }
}
