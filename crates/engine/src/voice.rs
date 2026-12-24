//! O filtro do microfone: tira o ruído de fundo da voz antes de ela ir para o vídeo.
//!
//! ```text
//! bloco → um canal, quadros de 10 ms → LowCut → Denoiser → Gate → bloco, na hora em que a voz foi dita
//! ```

use std::{collections::VecDeque, f32::consts::TAU};

use nnnoiseless::DenoiseState;
use rewindeck_core::{
    audio::{self, PcmBlock},
    contract::{Reduction, VoiceFilter},
};

/// 10 ms em 48 kHz, o quadro da rede.
const FRAME: usize = DenoiseState::FRAME_SIZE;
type Samples = [f32; FRAME];

/// Guarda o que ainda não completou um quadro. Sem nada ligado, o som passa intacto, em estéreo.
#[derive(Default)]
pub struct Voice {
    waiting: VecDeque<f32>,
    /// Um salto que ainda não foi contado a quem recebe os blocos.
    jumped: bool,
    low_cut: LowCut,
    denoiser: Option<Denoiser>,
    gate: Gate,
}

impl Voice {
    /// O microfone foi solto, ou houve um salto: o que vem depois não emenda no que veio antes.
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    /// `None` enquanto não há um quadro inteiro.
    ///
    /// ponytail: a voz vira um canal só, a média dos dois. Microfone que grava só de um lado sai 6 dB mais baixo, e o reforço
    /// compensa. A subida é usar o lado mais alto.
    pub fn clean(&mut self, block: PcmBlock, filter: &VoiceFilter) -> Option<PcmBlock> {
        if !filter.is_on() {
            self.restart();
            return Some(block);
        }
        if block.discontinuity {
            self.restart();
            self.jumped = true;
        }
        if (filter.reduction != Reduction::Off) != self.denoiser.is_some() {
            self.denoiser = (filter.reduction != Reduction::Off).then(Denoiser::default);
        }
        // O bloco sai com a hora em que a primeira amostra dele foi dita: o filtro não atrasa a voz.
        let late = self.waiting.len() + if self.denoiser.is_some() { FRAME } else { 0 };
        let mut at = block.at - audio::tick_of(late as u64);
        self.waiting.extend(block.samples.as_chunks::<2>().0.iter().map(|[left, right]| (left + right) / 2.0));
        let mut samples = Vec::with_capacity(self.waiting.len() * 2);
        while self.waiting.len() >= FRAME {
            let mut frame: Samples = [0.0; FRAME];
            frame.iter_mut().zip(self.waiting.drain(..FRAME)).for_each(|(slot, sample)| *slot = sample);
            if filter.low_cut {
                self.low_cut.apply(&mut frame);
            }
            if let Some(denoiser) = &mut self.denoiser
                && !denoiser.apply(&mut frame, filter.reduction)
            {
                // O primeiro quadro só enche a rede.
                at += audio::tick_of(FRAME as u64);
                continue;
            }
            if filter.gate {
                self.gate.apply(&mut frame, filter.gate_db);
            }
            samples.extend(frame.into_iter().flat_map(|sample| [sample; 2]));
        }
        (!samples.is_empty()).then(|| PcmBlock { at, samples, discontinuity: std::mem::take(&mut self.jumped) })
    }
}

/// Passa-altas de Butterworth em 80 Hz, abaixo de qualquer voz.
#[derive(Default)]
struct LowCut {
    before: [f32; 2],
    after: [f32; 2],
}

impl LowCut {
    const HERTZ: f32 = 80.0;

    fn apply(&mut self, frame: &mut Samples) {
        let (sin, cos) = (TAU * Self::HERTZ / audio::RATE as f32).sin_cos();
        let alpha = sin / std::f32::consts::SQRT_2;
        let scale = 1.0 / (1.0 + alpha);
        let (side, middle) = ((1.0 + cos) / 2.0 * scale, -(1.0 + cos) * scale);
        let (first, second) = (-2.0 * cos * scale, (1.0 - alpha) * scale);
        for sample in frame {
            let input = *sample;
            *sample = side * (input + self.before[1]) + middle * self.before[0] - first * self.after[0] - second * self.after[1];
            self.before = [input, self.before[0]];
            self.after = [*sample, self.after[0]];
        }
    }
}

/// RNNoise: uma rede neural pequena, treinada para separar voz de ruído, que roda no processador.
struct Denoiser {
    network: Box<DenoiseState<'static>>,
    /// O quadro anterior sem filtro. A rede devolve a voz um quadro depois.
    raw: Option<Samples>,
}

impl Default for Denoiser {
    fn default() -> Self {
        Self { network: DenoiseState::new(), raw: None }
    }
}

impl Denoiser {
    /// A rede foi treinada com amostras de 16 bits.
    const SCALE: f32 = 32_768.0;

    /// Quanto do som sem filtro fica junto: é o que deixa a voz natural.
    fn kept(reduction: Reduction) -> f32 {
        match reduction {
            Reduction::Off => 1.0,
            // 10 dB a menos de ruído, e 22 dB.
            Reduction::Light => 0.316,
            Reduction::Balanced => 0.08,
            Reduction::Strong => 0.0,
        }
    }

    /// Troca o quadro pelo anterior, já limpo. Falso se ainda não havia anterior.
    fn apply(&mut self, frame: &mut Samples, reduction: Reduction) -> bool {
        let mut clean = [0.0; FRAME];
        self.network.process_frame(&mut clean, &frame.map(|sample| sample * Self::SCALE));
        let Some(raw) = self.raw.replace(*frame) else { return false };
        let kept = Self::kept(reduction);
        for ((sample, clean), raw) in frame.iter_mut().zip(clean).zip(raw) {
            *sample = clean / Self::SCALE * (1.0 - kept) + raw * kept;
        }
        true
    }
}

/// Fecha o microfone quando ninguém fala. Abre num quadro e fecha devagar, para não comer o fim das palavras.
#[derive(Default)]
struct Gate {
    gain: f32,
    /// Quadros que ainda fica aberto depois do último som acima do limite.
    hold: u32,
}

impl Gate {
    const HOLD: u32 = 25;
    /// Quanto do volume sobra a cada quadro fechando: some em cerca de 150 ms.
    const RELEASE: f32 = 0.7;

    fn apply(&mut self, frame: &mut Samples, limit_db: f32) {
        let power = frame.iter().map(|sample| sample * sample).sum::<f32>() / FRAME as f32;
        self.hold = if 10.0 * (power + 1e-12).log10() >= limit_db { Self::HOLD } else { self.hold.saturating_sub(1) };
        let target = match self.gain * Self::RELEASE {
            _ if self.hold > 0 => 1.0,
            closing if closing > 0.001 => closing,
            _ => 0.0,
        };
        // De um volume ao outro aos poucos: um degrau estala.
        let step = (target - self.gain) / FRAME as f32;
        for (index, sample) in frame.iter_mut().enumerate() {
            *sample *= self.gain + step * (index + 1) as f32;
        }
        self.gain = target;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use rewindeck_core::contract::{SECOND, Tick};

    use super::*;

    const RATE: usize = audio::RATE as usize;

    /// Chiado de sempre igual, sem depender de sorteio.
    fn hiss(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 16) as f32 / 32_768.0 - 1.0
    }

    /// Parecido com uma vogal: harmônicos de 140 Hz que sobem e descem quatro vezes por segundo.
    fn vowel(frame: usize) -> f32 {
        let time = frame as f32 / RATE as f32;
        let tone: f32 = (1..=20).map(|harmonic| (TAU * 140.0 * harmonic as f32 * time).sin() / harmonic as f32).sum();
        tone * 0.15 * (0.5 - 0.5 * (TAU * 4.0 * time).cos())
    }

    /// Passa tudo em blocos do tamanho pedido, como o Windows entrega, e devolve o canal esquerdo no lugar de cada amostra.
    fn run(filter: VoiceFilter, block: usize, input: &[f32]) -> Vec<f32> {
        let mut voice = Voice::default();
        let mut output = vec![0.0; input.len()];
        for (index, samples) in input.chunks(block).enumerate() {
            let samples = samples.iter().flat_map(|sample| [*sample; 2]).collect();
            let at = SECOND + audio::tick_of((index * block) as u64);
            let Some(clean) = voice.clean(PcmBlock { at, samples, discontinuity: false }, &filter) else { continue };
            let start = position(clean.at - SECOND);
            clean.samples.iter().step_by(2).enumerate().for_each(|(offset, sample)| output[start + offset] = *sample);
        }
        output
    }

    fn position(tick: Tick) -> usize {
        (tick as f64 * RATE as f64 / SECOND as f64).round() as usize
    }

    fn decibels(samples: &[f32]) -> f32 {
        10.0 * (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32 + 1e-12).log10()
    }

    fn reduce(reduction: Reduction) -> VoiceFilter {
        VoiceFilter { reduction, ..Default::default() }
    }

    #[test]
    fn with_everything_off_the_sound_is_untouched() {
        let block = PcmBlock { at: 5, samples: vec![0.1, -0.2, 0.3, 0.4], discontinuity: true };
        assert_eq!(Voice::default().clean(block.clone(), &VoiceFilter::default()), Some(block));
    }

    #[test]
    fn each_level_takes_away_more_noise() {
        let mut seed = 7;
        let mut wind = 0.0;
        let mut fan = || {
            wind += (hiss(&mut seed) - wind) * 0.02;
            wind
        };
        let noise: Vec<f32> = (0..4 * RATE).map(|_| fan()).collect();
        // O primeiro segundo é a rede aprendendo como é o ruído.
        let quieter = |reduction| decibels(&noise[RATE..3 * RATE]) - decibels(&run(reduce(reduction), 441, &noise)[RATE..3 * RATE]);
        let [light, balanced, strong] = [Reduction::Light, Reduction::Balanced, Reduction::Strong].map(quieter);
        assert!((8.0..12.0).contains(&light), "leve: {light} dB");
        assert!((17.0..25.0).contains(&balanced), "equilibrada: {balanced} dB");
        assert!(strong > balanced + 5.0, "forte: {strong} dB");
    }

    /// A voz continua com a mesma força e, principalmente, na mesma hora: atrasada, ela sai do lugar da imagem.
    #[test]
    fn the_voice_stays_and_stays_on_time() {
        let clear: Vec<f32> = (0..3 * RATE).map(vowel).collect();
        for block in [441, 480, 1_000] {
            let output = run(reduce(Reduction::Strong), block, &clear);
            let part = RATE..2 * RATE;
            assert!((decibels(&output[part.clone()]) - decibels(&clear[part.clone()])).abs() < 3.0, "{block}");
            let likeness =
                |shift: isize| -> f32 { part.clone().map(|index| clear[index] * output[index.checked_add_signed(shift).unwrap()]).sum() };
            let best = (-600..=600).max_by(|a, b| likeness(*a).total_cmp(&likeness(*b))).unwrap();
            assert!(best.abs() <= 24, "{block}: {best} amostras fora do lugar");
        }
    }

    #[test]
    fn the_low_cut_takes_the_hum_and_leaves_the_voice() {
        let filter = VoiceFilter { low_cut: true, ..Default::default() };
        let through = |hertz: f32| {
            let tone: Vec<f32> = (0..RATE).map(|frame| (TAU * hertz * frame as f32 / RATE as f32).sin() * 0.3).collect();
            decibels(&run(filter, 480, &tone)[RATE / 2..RATE - FRAME]) - decibels(&tone[RATE / 2..RATE - FRAME])
        };
        assert!(through(30.0) < -15.0, "{}", through(30.0));
        assert!(through(200.0) > -0.5, "{}", through(200.0));
    }

    #[test]
    fn the_gate_closes_between_sentences_without_a_click() {
        let mut seed = 7;
        // Um segundo de voz, um de respiração baixa, e voz de novo.
        let loud = |frame: usize| !(RATE..2 * RATE).contains(&frame);
        let sound: Vec<f32> =
            (0..3 * RATE).map(|frame| if loud(frame) { (frame as f32 * 0.05).sin() * 0.2 } else { hiss(&mut seed) * 0.002 }).collect();
        let output = run(VoiceFilter { gate: true, gate_db: -40.0, ..Default::default() }, 480, &sound);
        assert!(output[RATE + RATE / 2..2 * RATE - FRAME].iter().all(|sample| *sample == 0.0), "fechado, é silêncio");
        assert_eq!(output[RATE / 2..RATE], sound[RATE / 2..RATE], "aberto, a voz passa intacta");
        assert_eq!(output[2 * RATE + FRAME..], sound[2 * RATE + FRAME..], "abre em 10 ms");
        let jump = |samples: &[f32]| samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max);
        assert!(jump(&output) <= jump(&sound) * 1.05);
    }

    #[test]
    fn a_new_device_starts_clean() {
        let mut voice = Voice::default();
        let filter = VoiceFilter { gate: true, gate_db: -60.0, ..Default::default() };
        let block = |at, count, discontinuity| PcmBlock { at, samples: vec![0.5; count * 2], discontinuity };
        assert_eq!(voice.clean(block(0, 300, false), &filter), None);
        assert_eq!(voice.clean(block(SECOND, FRAME / 2, true), &filter), None);
        let rest = SECOND + audio::tick_of(FRAME as u64 / 2);
        let clean = voice.clean(block(rest, FRAME / 2, false), &filter).unwrap();
        assert_eq!((clean.at, clean.samples.len(), clean.discontinuity), (SECOND, FRAME * 2, true), "o resto do antigo fica de fora");
    }
}
