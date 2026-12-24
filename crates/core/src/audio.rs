//! Do som de cada dispositivo para blocos exatos, no relógio da sessão.

use std::collections::VecDeque;

use crate::contract::{AudioConfig, SECOND, Tick, Track};

/// Amostras por segundo, em cada canal.
pub const RATE: u32 = 48_000;
/// Amostras por bloco, em cada canal. É o quadro do AAC.
pub const BLOCK: usize = 1_024;
/// Erro de relógio que ainda é desvio do dispositivo. Acima disso é lacuna. 20 ms.
const LARGEST_DRIFT: f64 = 960.0;
/// Quanto um bloco pode ser esticado ou encolhido.
const LARGEST_STRETCH: f64 = 0.005;

/// Som em 48 kHz, estéreo intercalado, com a hora do relógio da sessão.
#[derive(Debug, Clone, PartialEq)]
pub struct PcmBlock {
    pub at: Tick,
    pub samples: Vec<f32>,
    pub discontinuity: bool,
}

/// Hora da amostra `position`.
pub fn tick_of(position: u64) -> Tick {
    (u128::from(position) * SECOND as u128 / u128::from(RATE)) as Tick
}

fn position_of(tick: Tick) -> f64 {
    tick as f64 * f64::from(RATE) / SECOND as f64
}

/// Um dispositivo posto no relógio: a amostra `n` é sempre o som de `origin + n ÷ 48000`.
struct Timeline {
    origin: Tick,
    ready: VecDeque<[f32; 2]>,
    /// Amostras já postas no tempo, inclusive as que saíram de `ready`.
    written: u64,
    /// Última amostra recebida. A interpolação do bloco seguinte começa nela.
    last: [f32; 2],
    /// Onde cai a próxima amostra de saída: 0 é `last`, 1 é a primeira do bloco seguinte.
    phase: f64,
    /// Falso enquanto só há silêncio. O próximo bloco é encaixado na hora exata, sem correção aos poucos.
    playing: bool,
}

impl Timeline {
    fn new(origin: Tick) -> Self {
        Self { origin, ready: VecDeque::new(), written: 0, last: [0.0; 2], phase: 1.0, playing: false }
    }

    fn push(&mut self, block: &PcmBlock) {
        let mut frames = block.samples.as_chunks::<2>().0;
        let due = position_of(block.at - self.origin);
        let error = due + self.phase - 1.0 - self.written as f64;
        if block.discontinuity || error.abs() > LARGEST_DRIFT {
            self.stop();
        }
        if self.playing {
            return self.stretch(frames, 1.0 + (error / f64::from(RATE)).clamp(-LARGEST_STRETCH, LARGEST_STRETCH));
        }
        let missing = due.round() as i64 - self.written as i64;
        self.silence(missing.max(0) as u64);
        frames = &frames[frames.len().min(missing.min(0).unsigned_abs() as usize)..];
        self.playing = !frames.is_empty();
        self.stretch(frames, 1.0);
    }

    /// Solta a amostra que esperava a seguinte. Depois disso o próximo bloco começa do zero.
    fn stop(&mut self) {
        if self.playing {
            self.ready.push_back(self.last);
            self.written += 1;
            (self.last, self.phase, self.playing) = ([0.0; 2], 1.0, false);
        }
    }

    /// Interpolação linear: nenhuma amostra é tirada ou repetida de uma vez, então a correção não estala.
    ///
    /// ponytail: atenua de leve os agudos. Se der para ouvir no PC, a subida é interpolação cúbica.
    fn stretch(&mut self, frames: &[[f32; 2]], ratio: f64) {
        let Some(&newest) = frames.last() else { return };
        let end = frames.len() as f64;
        while self.phase < end {
            let before = self.phase as usize;
            let from = if before == 0 { self.last } else { frames[before - 1] };
            let to = frames[before];
            let weight = self.phase.fract() as f32;
            self.ready.push_back([0, 1].map(|side| from[side] + (to[side] - from[side]) * weight));
            self.written += 1;
            self.phase += 1.0 / ratio;
        }
        self.phase -= end;
        self.last = newest;
    }

    fn silence(&mut self, count: u64) {
        self.ready.extend(std::iter::repeat_n([0.0; 2], count as usize));
        self.written += count;
    }

    /// O dispositivo não entregou nada até `until`: aquele trecho é silêncio.
    fn fill(&mut self, until: Tick) {
        let end = position_of(until - self.origin) as u64;
        if self.written < end {
            self.stop();
            self.silence(end.saturating_sub(self.written));
        }
    }
}

/// Junta o som do sistema e o do microfone, numa trilha só ou em duas.
pub struct Mixer {
    system: Timeline,
    microphone: Option<Timeline>,
    config: AudioConfig,
}

impl Mixer {
    /// `origin` é a hora da primeira amostra. O que vier de antes dela é descartado.
    pub fn new(origin: Tick, config: AudioConfig) -> Self {
        Self { system: Timeline::new(origin), microphone: config.microphone.then(|| Timeline::new(origin)), config }
    }

    /// Trilhas que saem daqui, na ordem de `take`.
    pub fn tracks(config: &AudioConfig) -> &'static [Track] {
        if config.microphone && config.separate_tracks { &[Track::System, Track::Microphone] } else { &[Track::System] }
    }

    /// Volumes e reforço valem do próximo bloco em diante. As trilhas ficam como nasceram.
    pub fn set_levels(&mut self, config: &AudioConfig) {
        let AudioConfig { system_volume, microphone_volume, microphone_boost_db, .. } = *config;
        self.config = AudioConfig { system_volume, microphone_volume, microphone_boost_db, ..self.config };
    }

    pub fn push(&mut self, track: Track, block: &PcmBlock) {
        match (track, &mut self.microphone) {
            (Track::System, _) => self.system.push(block),
            (Track::Microphone, Some(microphone)) => microphone.push(block),
            _ => {}
        }
    }

    /// Põe silêncio no que nenhum dispositivo entregou até `until`.
    pub fn fill(&mut self, until: Tick) {
        self.timelines().for_each(|timeline| timeline.fill(until));
    }

    /// Um bloco de 1024 amostras de cada trilha. `None` enquanto falta som.
    pub fn take(&mut self) -> Option<Vec<Vec<f32>>> {
        let shortest = self.timelines().map(|timeline| timeline.ready.len()).min()?;
        (shortest >= BLOCK).then(|| self.mix(BLOCK))
    }

    /// O que sobrou no fim da gravação, sem passar de `end`. Quem tocava termina onde parou, sem emendar em silêncio.
    pub fn rest(&mut self, end: Tick) -> Vec<Vec<f32>> {
        let end = position_of(end - self.system.origin).round() as u64;
        let mut longest = 0;
        for timeline in self.timelines() {
            if !timeline.playing {
                timeline.silence(end.saturating_sub(timeline.written));
            }
            timeline.stop();
            let extra = timeline.written.saturating_sub(end) as usize;
            timeline.ready.truncate(timeline.ready.len().saturating_sub(extra));
            longest = longest.max(timeline.ready.len());
        }
        self.timelines().for_each(|timeline| timeline.ready.resize(longest, [0.0; 2]));
        self.mix(longest)
    }

    fn timelines(&mut self) -> impl Iterator<Item = &mut Timeline> {
        std::iter::once(&mut self.system).chain(&mut self.microphone)
    }

    fn mix(&mut self, count: usize) -> Vec<Vec<f32>> {
        let AudioConfig { system_volume, microphone_volume, microphone_boost_db, separate_tracks, .. } = self.config;
        let drain = |timeline: &mut Timeline, gain: f32| -> Vec<f32> {
            timeline.ready.drain(..count).flatten().map(|sample| (sample * gain).clamp(-1.0, 1.0)).collect()
        };
        let mut system = drain(&mut self.system, system_volume);
        let Some(microphone) = &mut self.microphone else { return vec![system] };
        let microphone = drain(microphone, microphone_volume * 10_f32.powf(microphone_boost_db / 20.0));
        if separate_tracks {
            return vec![system, microphone];
        }
        // ponytail: soma com teto. Dois sons altos juntos distorcem; a subida é um limitador.
        system.iter_mut().zip(microphone).for_each(|(sample, other)| *sample = (*sample + other).clamp(-1.0, 1.0));
        vec![system]
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const HERTZ: f64 = 440.0;
    const AMPLITUDE: f64 = 0.5;

    fn block(at: Tick, frames: impl IntoIterator<Item = f32>) -> PcmBlock {
        PcmBlock { at, samples: frames.into_iter().flat_map(|sample| [sample; 2]).collect(), discontinuity: false }
    }

    /// Blocos de 10 ms de um dispositivo que anda `speed` vezes o relógio, do instante `start` em diante.
    fn device(start: Tick, speed: f64, seconds: f64, signal: impl Fn(u64) -> f32) -> Vec<PcmBlock> {
        let blocks = (seconds * speed * 100.0) as u64;
        let at = |frame: u64| start + (frame as f64 * SECOND as f64 / (f64::from(RATE) * speed)).round() as Tick;
        (0..blocks).map(|number| block(at(number * 480), (0..480).map(|frame| signal(number * 480 + frame)))).collect()
    }

    fn sine(frame: u64) -> f32 {
        (AMPLITUDE * (TAU * HERTZ * frame as f64 / f64::from(RATE)).sin()) as f32
    }

    fn system_only() -> Mixer {
        Mixer::new(0, AudioConfig::default())
    }

    /// Tudo que sai, só o canal esquerdo.
    fn output(mixer: &mut Mixer, end: Tick) -> Vec<f32> {
        let mut samples = Vec::new();
        while let Some(tracks) = mixer.take() {
            assert_eq!(tracks[0].len(), BLOCK * 2);
            samples.extend(tracks[0].iter().step_by(2));
        }
        samples.extend(mixer.rest(end)[0].iter().step_by(2));
        samples
    }

    fn largest_jump(samples: &[f32]) -> f64 {
        samples.windows(2).map(|pair| f64::from((pair[1] - pair[0]).abs())).fold(0.0, f64::max)
    }

    #[test]
    fn a_perfect_device_passes_untouched() {
        let mut mixer = system_only();
        device(0, 1.0, 1.0, sine).iter().for_each(|block| mixer.push(Track::System, block));
        assert_eq!(output(&mut mixer, SECOND), (0..u64::from(RATE)).map(sine).collect::<Vec<_>>());
    }

    #[test]
    fn a_sine_from_a_drifting_device_never_clicks_and_stays_on_the_clock() {
        let own_jump = AMPLITUDE * TAU * HERTZ / f64::from(RATE);
        for speed in [1.001, 0.999] {
            let seconds = 60.0;
            let mut mixer = system_only();
            for block in device(0, speed, seconds, sine) {
                mixer.push(Track::System, &block);
                let error = position_of(block.at) + 480.0 / speed - mixer.system.written as f64;
                assert!(error.abs() < 96.0, "{speed}: {error} amostras fora do relógio");
            }
            let samples = output(&mut mixer, (seconds * SECOND as f64) as Tick);
            assert!((samples.len() as f64 - seconds * f64::from(RATE)).abs() < 600.0);
            assert!(largest_jump(&samples) <= own_jump * 1.01, "{speed}: salto de {}", largest_jump(&samples));
        }
    }

    #[test]
    fn a_silent_system_becomes_silence_of_the_same_length() {
        let mut mixer = system_only();
        device(0, 1.0, 1.0, |_| 0.5).iter().for_each(|block| mixer.push(Track::System, block));
        // Vinte segundos sem nada: o motor vai pedindo silêncio até perto de agora.
        (10..209).for_each(|tenth| mixer.fill(tenth * SECOND / 10));
        device(21 * SECOND, 1.0, 1.0, |_| 0.25).iter().for_each(|block| mixer.push(Track::System, block));

        let samples = output(&mut mixer, 22 * SECOND);
        let second = RATE as usize;
        assert!(samples[..second].iter().all(|&sample| sample == 0.5));
        assert!(samples[second..21 * second].iter().all(|&sample| sample == 0.0));
        assert!(samples[21 * second..].iter().all(|&sample| sample == 0.25));
    }

    #[test]
    fn a_gap_above_20_ms_becomes_silence_and_a_smaller_one_is_absorbed() {
        for (gap, silence) in [(SECOND / 40, 1_200), (SECOND / 100, 0)] {
            let mut mixer = system_only();
            device(0, 1.0, 1.0, |_| 0.5).iter().for_each(|block| mixer.push(Track::System, block));
            device(SECOND + gap, 1.0, 1.0, |_| 0.5).iter().for_each(|block| mixer.push(Track::System, block));
            let zeros = output(&mut mixer, 2 * SECOND + gap).iter().filter(|&&sample| sample == 0.0).count();
            assert_eq!(zeros, silence, "{gap}");
        }
    }

    #[test]
    fn a_new_device_starts_at_its_own_time_even_when_it_overlaps() {
        let mut mixer = system_only();
        device(0, 1.0, 1.0, |_| 0.5).iter().for_each(|block| mixer.push(Track::System, block));
        let mut other = device(SECOND - SECOND / 200, 1.0, 0.5, |frame| if frame < 240 { 0.9 } else { 0.25 });
        other[0].discontinuity = true;
        other.iter().for_each(|block| mixer.push(Track::System, block));

        // Os 5 ms que o aparelho novo repetiu ficam de fora: o som seguinte continua na hora certa.
        let samples = output(&mut mixer, SECOND * 3 / 2);
        assert!(samples.iter().all(|&sample| sample != 0.9));
        assert_eq!(samples.iter().position(|&sample| sample == 0.25), Some(RATE as usize));
    }

    #[test]
    fn sound_from_before_the_start_is_left_out() {
        let mut mixer = Mixer::new(SECOND, AudioConfig::default());
        device(SECOND / 2 + 30_000, 1.0, 1.0, |frame| frame as f32).iter().for_each(|block| mixer.system.push(block));
        assert_eq!(mixer.system.ready[0][0], f64::from(RATE).mul_add(0.5, -144.0) as f32);
    }

    #[test]
    fn two_sources_become_one_track_that_never_clips_over() {
        let config =
            AudioConfig { microphone: true, system_volume: 0.5, microphone_volume: 0.5, microphone_boost_db: 20.0, ..Default::default() };
        let mixed = |system: f32, microphone: f32| {
            let mut mixer = Mixer::new(0, config.clone());
            mixer.push(Track::System, &block(0, [system; 2_000]));
            assert!(mixer.take().is_none(), "sem o microfone ainda falta som");
            mixer.push(Track::Microphone, &block(0, [microphone; 2_000]));
            let tracks = mixer.take().unwrap();
            assert_eq!(tracks.len(), 1);
            tracks[0][10]
        };
        // Metade do sistema mais o microfone a 0,5 × 10.
        assert!((mixed(0.4, 0.05) - 0.45).abs() < 1e-6);
        assert_eq!(mixed(1.0, 1.0), 1.0);
        assert_eq!(mixed(-1.0, -1.0), -1.0);
    }

    #[test]
    fn two_sources_can_stay_apart() {
        let config = AudioConfig { microphone: true, separate_tracks: true, ..Default::default() };
        assert_eq!(Mixer::tracks(&config), [Track::System, Track::Microphone]);
        let mut mixer = Mixer::new(0, config);
        mixer.push(Track::System, &block(0, [0.25; 2_000]));
        mixer.push(Track::Microphone, &block(0, [0.75; 2_000]));
        let tracks = mixer.take().unwrap();
        assert_eq!((tracks[0][0], tracks[1][0]), (0.25, 0.75));
    }
}
