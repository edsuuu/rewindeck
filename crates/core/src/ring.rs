//! Índice do replay: onde está cada pacote, que trecho apagar e de onde cortar. Não abre arquivo nenhum.

use std::collections::VecDeque;

use crate::contract::{SECOND, Tick, Track};

/// Duração de um trecho. O arquivo dele só é apagado inteiro.
const SEGMENT: Tick = 4 * SECOND;
/// Sobra além da janela. Cobre o quadro-chave que atrasou e o som que chega depois da imagem.
const SPARE: Tick = SECOND;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub track: Track,
    pub pts: Tick,
    pub duration: Tick,
    pub key: bool,
    pub size: u32,
    /// Posição no arquivo do trecho.
    pub offset: u64,
}

#[derive(Debug)]
struct Segment<F> {
    file: F,
    entries: Vec<Entry>,
    bytes: u64,
    start: Tick,
}

/// O que vai para o vídeo salvo. Começa num quadro-chave.
#[derive(Debug)]
pub struct Cut<F> {
    /// O arquivo de cada trecho e o que interessa dele, na ordem em que foi escrito.
    /// O primeiro pacote de som pode começar um pouco antes de `start`: é ele que tem o som desse instante.
    pub segments: Vec<(F, Vec<Entry>)>,
    pub start: Tick,
    pub length: Tick,
}

/// `F` é o arquivo do trecho para quem usa o anel. Quando o trecho vence, o anel larga o dele.
#[derive(Debug)]
pub struct Ring<F> {
    window: Tick,
    /// Fim do que já foi salvo. O corte seguinte começa daí.
    saved: Tick,
    opened: u32,
    segments: VecDeque<Segment<F>>,
}

impl<F> Ring<F> {
    /// `window` é quanto do passado precisa dar para salvar.
    pub fn new(window: Tick) -> Self {
        Self { window, saved: Tick::MIN, opened: 0, segments: VecDeque::new() }
    }

    /// Anota um pacote no fim do trecho aberto. Quando é hora de outro, `open` recebe o número dele e dá o arquivo.
    ///
    /// Se `open` falha, nada muda.
    pub fn push<E>(&mut self, mut entry: Entry, open: impl FnOnce(u32) -> Result<F, E>) -> Result<(), E> {
        if self.segments.back().is_none_or(|last| crosses(last.start, &entry)) {
            let file = open(self.opened)?;
            self.opened += 1;
            self.segments.push_back(Segment { file, entries: Vec::new(), bytes: 0, start: entry.pts });
            let oldest = entry.pts - self.window - SPARE;
            while self.segments.get(1).is_some_and(|second| second.start <= oldest) {
                self.segments.pop_front();
            }
        }
        if let Some(last) = self.segments.back_mut() {
            entry.offset = last.bytes;
            last.bytes += u64::from(entry.size);
            last.entries.push(entry);
        }
        Ok(())
    }

    /// O que vem antes de `end` já está num vídeo.
    pub fn mark_saved(&mut self, end: Tick) {
        self.saved = end;
    }

    /// O vídeo não deu certo: tudo que ainda está aqui volta a valer.
    pub fn forget_saved(&mut self) {
        self.saved = Tick::MIN;
    }

    /// Do quadro-chave em ou antes de `fim − janela`, ou do fim do último salvo, até o último pacote.
    /// `None` enquanto não há quadro-chave.
    pub fn cut(&self) -> Option<Cut<F>>
    where
        F: Clone,
    {
        let last = self.pictures().next()?;
        let end = last.pts + last.duration;
        let from = self.saved.max(end - self.window);
        let mut found = None;
        for key in self.pictures().filter(|entry| entry.key) {
            found = Some(key.pts);
            if key.pts <= from {
                break;
            }
        }
        let start = found?;
        // Pelo instante, e não pela posição: o codificador atrasa a imagem, e o som do começo pode ter sido escrito antes dela.
        let belongs = |entry: &&Entry| entry.pts >= start || (entry.track != Track::Video && entry.pts + entry.duration > start);
        let wanted = |segment: &Segment<F>| {
            let entries: Vec<_> = segment.entries.iter().filter(belongs).cloned().collect();
            (!entries.is_empty()).then(|| (segment.file.clone(), entries))
        };
        Some(Cut { segments: self.segments.iter().filter_map(wanted).collect(), start, length: end - start })
    }

    /// Os quadros, do mais novo para o mais velho.
    fn pictures(&self) -> impl Iterator<Item = &Entry> {
        self.segments.iter().rev().flat_map(|segment| segment.entries.iter().rev()).filter(|entry| entry.track == Track::Video)
    }
}

/// Só quadro-chave abre trecho, e só o primeiro depois de um múltiplo de 4 s: o pedido fora de hora não encurta nenhum.
fn crosses(start: Tick, entry: &Entry) -> bool {
    entry.track == Track::Video && entry.key && entry.pts / SEGMENT != start / SEGMENT
}

#[cfg(test)]
mod tests {
    use std::{convert::Infallible, rc::Rc};

    use super::*;
    use crate::pacing::tick_of;

    const FPS: u32 = 60;
    /// Um quadro a 130 Mbps.
    const FRAME: u32 = 130_000_000 / 8 / FPS;

    fn frame(index: u64, key: bool) -> Entry {
        let pts = tick_of(index, FPS);
        Entry { track: Track::Video, pts, duration: tick_of(index + 1, FPS) - pts, key, size: FRAME, offset: 0 }
    }

    fn push<F>(ring: &mut Ring<F>, entry: Entry, file: F) {
        ring.push(entry, |_| Ok::<_, Infallible>(file)).unwrap();
    }

    /// Um quadro por tique, com chave no primeiro de cada segundo que não foi pulado.
    fn fill(ring: &mut Ring<()>, frames: impl IntoIterator<Item = u64>, mut check: impl FnMut(&Ring<()>, &Entry)) {
        let mut last = None;
        for index in frames {
            let entry = frame(index, crate::pacing::starts_second(last, index, FPS));
            last = Some(index);
            push(ring, entry.clone(), ());
            check(ring, &entry);
        }
    }

    fn on_disk<F>(ring: &Ring<F>) -> u64 {
        ring.segments.iter().map(|segment| segment.bytes).sum()
    }

    /// Enche por `seconds` e devolve o maior tamanho que o anel teve. Em nenhum pacote ele passa dos últimos N + 9 s.
    fn largest(window: i64, seconds: u64, skipped: impl Fn(u64) -> bool) -> u64 {
        let mut ring = Ring::new(window * SECOND);
        let mut recent = VecDeque::new();
        let mut recent_bytes = 0;
        let mut largest = 0;
        fill(&mut ring, (0..seconds * u64::from(FPS)).filter(|index| !skipped(*index)), |ring, entry| {
            recent.push_back((entry.pts, u64::from(entry.size)));
            recent_bytes += u64::from(entry.size);
            while recent.front().is_some_and(|(pts, _)| *pts <= entry.pts - (window + 9) * SECOND) {
                recent_bytes -= recent.pop_front().unwrap().1;
            }
            let bytes = on_disk(ring);
            assert!(bytes <= recent_bytes + 1_000_000, "aos {} s: {bytes} bytes, teto {recent_bytes}", entry.pts / SECOND);
            largest = largest.max(bytes);
            // O que sobra sempre dá para salvar inteiro.
            if entry.key && entry.pts > window * SECOND && entry.pts / SECOND % 7 == 0 {
                assert!(ring.cut().unwrap().length >= window * SECOND, "aos {} s", entry.pts / SECOND);
            }
        });
        largest
    }

    #[test]
    fn two_hours_of_five_minutes_at_130_mbps_stay_under_the_ceiling() {
        let largest = largest(300, 7_200, |_| false);
        assert_eq!(largest / 1_000_000, 5_004, "o pior caso é de 308 s");
        assert!(largest <= 309 * 130_000_000 / 8 + 1_000_000);
    }

    #[test]
    fn one_hour_of_thirty_minutes_at_130_mbps_stays_under_the_ceiling() {
        let largest = largest(1_800, 3_600, |_| false);
        assert_eq!(largest / 1_000_000, 29_379, "o pior caso é de 1808 s");
        assert!(largest <= 1_809 * 130_000_000 / 8 + 1_000_000);
    }

    #[test]
    fn ticks_skipped_at_the_edge_of_a_segment_change_nothing() {
        let fps = u64::from(FPS);
        // 300 ms pulados em volta de cada múltiplo de 4 s: o quadro-chave só vem depois.
        largest(300, 1_800, |index| index > 10 && (index + 6) % (4 * fps) < 18);
        largest(15, 600, |index| index > 10 && (index + 6) % (4 * fps) < 18);
    }

    #[test]
    fn a_save_starts_at_the_key_frame_before_the_window() {
        let mut ring = Ring::new(15 * SECOND);
        // 40,5 s: a janela começa em 25,5 e o quadro-chave de antes é o de 25.
        fill(&mut ring, 0..2_430, |_, _| ());
        let cut = ring.cut().unwrap();
        assert_eq!((cut.start, cut.length), (25 * SECOND, 15 * SECOND + SECOND / 2));
        let first = &cut.segments[0].1[0];
        assert!(first.key);
        assert_eq!((first.pts, first.offset), (25 * SECOND, 60 * u64::from(FRAME)));
        let kept: Vec<_> = cut.segments.iter().flat_map(|(_, entries)| entries).map(|entry| entry.pts).collect();
        assert_eq!(kept, (1_500..2_430).map(|index| tick_of(index, FPS)).collect::<Vec<_>>());
    }

    #[test]
    fn what_was_saved_does_not_come_again_unless_the_video_failed() {
        let mut ring = Ring::new(15 * SECOND);
        fill(&mut ring, 0..20 * u64::from(FPS), |_, _| {});
        let first = ring.cut().unwrap();
        assert_eq!((first.start, first.length), (5 * SECOND, 15 * SECOND));
        ring.mark_saved(first.start + first.length);
        let mut last = Some(20 * u64::from(FPS) - 1);
        for index in 20 * u64::from(FPS)..24 * u64::from(FPS) {
            push(&mut ring, frame(index, crate::pacing::starts_second(last, index, FPS)), ());
            last = Some(index);
        }
        let second = ring.cut().unwrap();
        assert_eq!((second.start, second.length), (20 * SECOND, 4 * SECOND));
        ring.forget_saved();
        assert_eq!(ring.cut().unwrap().length, 15 * SECOND);
    }

    #[test]
    fn before_the_window_is_full_everything_is_saved() {
        let mut ring = Ring::new(300 * SECOND);
        assert!(ring.cut().is_none());
        fill(&mut ring, 90..600, |_, _| ());
        let cut = ring.cut().unwrap();
        assert_eq!((cut.start, cut.length), (tick_of(90, FPS), 10 * SECOND - tick_of(90, FPS)));
    }

    #[test]
    fn only_a_key_frame_that_crosses_four_seconds_opens_a_segment() {
        let mut ring = Ring::new(300 * SECOND);
        let mut opened = Vec::new();
        for index in 0..600 {
            // 100 e 250 são quadros-chave pedidos fora de hora.
            let entry = frame(index, index % 60 == 0 || index == 100 || index == 250);
            ring.push(entry, |number| {
                opened.push((number, index));
                Ok::<_, Infallible>(())
            })
            .unwrap();
        }
        assert_eq!(opened, [(0, 0), (1, 240), (2, 480)]);
    }

    #[test]
    fn sound_that_comes_first_waits_for_the_first_key_frame() {
        let mut ring = Ring::new(15 * SECOND);
        let sound = |pts| Entry { track: Track::System, pts, duration: SECOND / 50, key: true, size: 100, offset: 0 };
        push(&mut ring, sound(0), ());
        assert!(ring.cut().is_none());
        push(&mut ring, frame(0, true), ());
        push(&mut ring, sound(SECOND / 50), ());
        let cut = ring.cut().unwrap();
        let tracks: Vec<_> = cut.segments[0].1.iter().map(|entry| (entry.track, entry.offset)).collect();
        assert_eq!(tracks, [(Track::System, 0), (Track::Video, 100), (Track::System, 100 + u64::from(FRAME))]);
    }

    #[test]
    fn sound_written_before_a_late_key_frame_is_saved_with_it() {
        let mut ring = Ring::new(SECOND);
        // O codificador segura 6 quadros, e o som de cada instante chega ao arquivo antes da imagem.
        for index in 0..546 {
            let sound = frame(index, true);
            push(&mut ring, Entry { track: Track::System, size: 100, pts: sound.pts + SECOND / 120, ..sound }, ());
            if let Some(late) = index.checked_sub(6) {
                push(&mut ring, frame(late, late % 60 == 0), ());
            }
        }
        // O quadro-chave dos 8 s abriu um trecho, e parte do som dele ficou no anterior.
        let cut = ring.cut().unwrap();
        assert_eq!((cut.start, cut.length), (8 * SECOND, SECOND));
        let heard = cut.segments.iter().flat_map(|(_, entries)| entries).filter(|entry| entry.track == Track::System);
        // O pacote 479 começa antes do corte e acaba depois dele.
        let expected: Vec<_> = (479..546).map(|index| tick_of(index, FPS) + SECOND / 120).collect();
        assert_eq!(heard.map(|entry| entry.pts).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_segment_held_by_a_save_outlives_the_ring() {
        let mut ring = Ring::new(15 * SECOND);
        let files: Vec<_> = (0..20).map(Rc::new).collect();
        let fill = |ring: &mut Ring<Rc<usize>>, frames: std::ops::Range<u64>| {
            for index in frames {
                ring.push(frame(index, index % 60 == 0), |number| Ok::<_, Infallible>(files[number as usize].clone())).unwrap();
            }
        };
        let held = || files.iter().filter(|file| Rc::strong_count(file) > 1).map(|file| **file).collect::<Vec<_>>();
        fill(&mut ring, 0..1_200);
        let cut = ring.cut().unwrap();
        fill(&mut ring, 1_200..3_600);
        // O anel já está nos 60 s e só precisa do trecho 10 em diante. O salvamento segura os dos 5 aos 20 s.
        assert_eq!(held(), [1, 2, 3, 4, 10, 11, 12, 13, 14]);
        drop(cut);
        assert_eq!(held(), [10, 11, 12, 13, 14]);
    }

    #[test]
    fn a_segment_that_does_not_open_leaves_the_index_as_it_was() {
        let mut ring = Ring::new(15 * SECOND);
        push(&mut ring, frame(0, true), ());
        assert_eq!(ring.push(frame(240, true), |_| Err("disco cheio")), Err("disco cheio"));
        assert_eq!(on_disk(&ring), u64::from(FRAME));
    }
}
