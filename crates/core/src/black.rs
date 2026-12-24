//! Compara as imagens dos dois métodos de captura e decide quando trocar.

use crate::contract::{Probe, SECOND, Tick};

/// Tamanho da imagem que cada sonda entrega.
pub const PROBE_SIZE: (usize, usize) = (160, 90);
pub const GRID_SIZE: (usize, usize) = (32, 18);

const BLOCK: usize = PROBE_SIZE.0 / GRID_SIZE.0;
const CELLS: usize = GRID_SIZE.0 * GRID_SIZE.1;
/// Pixels da sonda que não contam em cada lado: ali o Desktop Duplication vê a borda que o Windows desenha durante o WGC.
const EDGE: usize = 2;
/// Menos células vizinhas que isto não é buraco: pode ser o cursor ou um contorno.
const SMALLEST_REGION: u32 = 4;
const CONFIRM_EVERY: Tick = SECOND / 4;
const SWITCH_EVERY: Tick = 30 * SECOND;

/// Médias de luminância da imagem da sonda, em blocos de 5 × 5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid(pub [u8; CELLS]);

/// O que a última comparação dos dois métodos mostrou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verdict {
    #[default]
    NotChecked,
    Same,
    /// Só o método em uso tem buraco preto.
    Hole,
    /// O método em uso está todo preto, e o outro não.
    AllBlack,
    /// O Windows avisou que escondeu conteúdo protegido.
    Protected,
}

/// Uma linha da grade por número, um bit por célula.
type Cells = [u32; GRID_SIZE.1];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Luminância até a qual uma célula conta como preta.
    pub black_max: u8,
    /// Luminância a partir da qual o outro método prova que havia imagem.
    pub lit_min: u8,
    /// Intervalo entre sondas. Zero desliga.
    pub probe_every: Tick,
}

impl Default for Limits {
    fn default() -> Self {
        Self { black_max: 2, lit_min: 12, probe_every: SECOND }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Comparison {
    pub verdict: Verdict,
    hole: Cells,
}

impl Grid {
    pub fn new(bgra: &[u8]) -> Self {
        let (mut sums, mut counts) = ([0; CELLS], [0; CELLS]);
        for (index, &[blue, green, red, _]) in bgra.as_chunks::<4>().0.iter().take(PROBE_SIZE.0 * PROBE_SIZE.1).enumerate() {
            let (x, y) = (index % PROBE_SIZE.0, index / PROBE_SIZE.0);
            if x.min(PROBE_SIZE.0 - 1 - x) < EDGE || y.min(PROBE_SIZE.1 - 1 - y) < EDGE {
                continue;
            }
            let cell = y / BLOCK * GRID_SIZE.0 + x / BLOCK;
            sums[cell] += (54 * u32::from(red) + 183 * u32::from(green) + 19 * u32::from(blue)) / 256;
            counts[cell] += 1;
        }
        Self(std::array::from_fn(|cell| (sums[cell] / counts[cell].max(1)) as u8))
    }
}

/// Reduz uma imagem BGRA para `PROBE_SIZE`, pela média de cada área.
pub fn shrink(bgra: &[u8], (width, height): (usize, usize)) -> Vec<u8> {
    let span = |index: usize, from: usize, to: usize| index * from / to..((index + 1) * from / to).max(index * from / to + 1);
    let pixels = bgra.as_chunks::<4>().0;
    let mut small = Vec::with_capacity(PROBE_SIZE.0 * PROBE_SIZE.1 * 4);
    for row in 0..PROBE_SIZE.1 {
        for column in 0..PROBE_SIZE.0 {
            let (mut sum, mut count) = ([0u32; 4], 0);
            for y in span(row, height, PROBE_SIZE.1) {
                for pixel in &pixels[y * width..][span(column, width, PROBE_SIZE.0)] {
                    sum.iter_mut().zip(pixel).for_each(|(sum, &value)| *sum += u32::from(value));
                    count += 1;
                }
            }
            small.extend(sum.map(|sum| (sum / count) as u8));
        }
    }
    small
}

pub fn compare(active: &Probe, other: &Probe, limits: &Limits) -> Comparison {
    let (active_grid, other_grid) = (Grid::new(&active.bgra).0, Grid::new(&other.bgra).0);
    let is_black = |cell: usize| active_grid[cell] <= limits.black_max;
    let is_lit = |cell: usize| other_grid[cell] >= limits.lit_min;
    let hole = cells(|cell| is_black(cell) && is_lit(cell));
    let verdict = if active.protected || other.protected {
        Verdict::Protected
    } else if !has_region(&hole) {
        Verdict::Same
    } else if (0..CELLS).all(is_black) && (0..CELLS).filter(|&cell| is_lit(cell)).count() * 2 >= CELLS {
        Verdict::AllBlack
    } else {
        Verdict::Hole
    };
    Comparison { verdict, hole }
}

/// A imagem mudou em algum lugar maior que o cursor.
pub fn changed(before: &Grid, now: &Grid, limits: &Limits) -> bool {
    has_region(&cells(|cell| before.0[cell].abs_diff(now.0[cell]) >= limits.lit_min))
}

fn cells(is_set: impl Fn(usize) -> bool) -> Cells {
    std::array::from_fn(|row| {
        (0..GRID_SIZE.0).filter(|column| is_set(row * GRID_SIZE.0 + column)).fold(0, |bits, column| bits | 1 << column)
    })
}

fn has_region(cells: &Cells) -> bool {
    let mut left = *cells;
    while let Some(row) = left.iter().position(|&bits| bits != 0) {
        let mut region: Cells = [0; GRID_SIZE.1];
        region[row] = 1 << left[row].trailing_zeros();
        loop {
            let grown = std::array::from_fn(|row| {
                let above = if row == 0 { 0 } else { region[row - 1] };
                let below = region.get(row + 1).copied().unwrap_or(0);
                (region[row] | region[row] << 1 | region[row] >> 1 | above | below) & left[row]
            });
            if grown == region {
                break;
            }
            region = grown;
        }
        if region.iter().map(|bits| bits.count_ones()).sum::<u32>() >= SMALLEST_REGION {
            return true;
        }
        left.iter_mut().zip(region).for_each(|(left, region)| *left &= !region);
    }
    false
}

/// Junta comparações seguidas até ter certeza de que o buraco é da captura.
pub struct Decider {
    limits: Limits,
    suspect: Option<Suspect>,
    switched_at: Option<Tick>,
}

struct Suspect {
    /// Células pretas em todas as sondas desde a primeira.
    hole: Cells,
    all_black: bool,
    seen: u32,
}

impl Suspect {
    fn is_confirmed(&self) -> bool {
        self.seen >= if self.all_black { 2 } else { 3 }
    }
}

impl Decider {
    pub fn new(limits: Limits) -> Self {
        Self { limits, suspect: None, switched_at: None }
    }

    /// Verdadeiro quando é hora de trocar de método.
    pub fn observe(&mut self, now: Tick, comparison: &Comparison) -> bool {
        let all_black = comparison.verdict == Verdict::AllBlack;
        let mut suspect = self.suspect.take().unwrap_or(Suspect { hole: comparison.hole, all_black, seen: 0 });
        suspect.hole.iter_mut().zip(comparison.hole).for_each(|(kept, seen)| *kept &= seen);
        if !matches!(comparison.verdict, Verdict::Hole | Verdict::AllBlack) || !has_region(&suspect.hole) {
            return false;
        }
        suspect.all_black &= all_black;
        suspect.seen += 1;
        let confirmed = suspect.is_confirmed();
        self.suspect = Some(suspect);
        confirmed && self.may_switch(now)
    }

    /// Há um buraco à espera de confirmação.
    pub fn is_suspicious(&self) -> bool {
        self.suspect.as_ref().is_some_and(|suspect| !suspect.is_confirmed())
    }

    /// Tempo até a próxima sonda.
    pub fn interval(&self) -> Tick {
        if self.is_suspicious() { CONFIRM_EVERY.min(self.limits.probe_every) } else { self.limits.probe_every }
    }

    pub fn may_switch(&self, now: Tick) -> bool {
        self.switched_at.is_none_or(|at| now - at >= SWITCH_EVERY)
    }

    pub fn switched(&mut self, now: Tick) {
        self.suspect = None;
        self.switched_at = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIT: u8 = 90;

    /// Imagem de um tom só, com células pretas.
    fn probe(luma: u8, black: impl Fn(usize, usize) -> bool) -> Probe {
        let pixels = (0..PROBE_SIZE.0 * PROBE_SIZE.1).flat_map(|index| {
            let (column, row) = (index % PROBE_SIZE.0 / BLOCK, index / PROBE_SIZE.0 / BLOCK);
            let luma = if black(column, row) { 0 } else { luma };
            [luma, luma, luma, 255]
        });
        Probe { bgra: pixels.collect(), protected: false }
    }

    fn lit() -> Probe {
        probe(LIT, |_, _| false)
    }

    fn with_hole() -> Probe {
        probe(LIT, |column, row| (10..14).contains(&column) && (5..8).contains(&row))
    }

    fn verdict(active: &Probe, other: &Probe) -> Verdict {
        compare(active, other, &Limits::default()).verdict
    }

    /// Alimenta o `Decider` no ritmo que ele mesmo pede e diz em que instante mandou trocar.
    fn decide(probes: &[(Probe, Probe)]) -> Option<Tick> {
        let mut decider = Decider::new(Limits::default());
        let mut now = 0;
        for (active, other) in probes {
            if decider.observe(now, &compare(active, other, &Limits::default())) {
                return Some(now);
            }
            now += decider.interval();
        }
        None
    }

    #[test]
    fn a_grid_is_the_mean_of_each_block() {
        let mut image = with_hole().bgra;
        assert_eq!(Grid::new(&image).0[..3], [LIT; 3]);
        assert_eq!(Grid::new(&image).0[5 * GRID_SIZE.0 + 9..][..6], [LIT, 0, 0, 0, 0, LIT]);
        // Dez dos 25 pixels do segundo bloco da segunda linha em branco.
        for pixel in (5..7).flat_map(|row| (5..10).map(move |column| row * PROBE_SIZE.0 + column)) {
            image[pixel * 4..][..3].fill(255);
        }
        assert_eq!(Grid::new(&image).0[GRID_SIZE.0 + 1], ((255 * 10 + 90 * 15) / 25) as u8);
        assert_eq!(Grid::new(&[]).0, [0; CELLS]);
    }

    #[test]
    fn shrinking_keeps_every_area_in_its_place() {
        // Metade esquerda preta e direita branca, em 1080p e no próprio tamanho da sonda.
        for (width, height) in [(1920, 1080), (400, 225), PROBE_SIZE, (90, 60)] {
            let half: Vec<u8> = (0..width * height).flat_map(|index| [if index % width < width / 2 { 0 } else { 255 }; 4]).collect();
            let small = shrink(&half, (width, height));
            assert_eq!(small.len(), PROBE_SIZE.0 * PROBE_SIZE.1 * 4);
            let grid = Grid::new(&small);
            assert_eq!((grid.0[0], grid.0[14], grid.0[17], grid.0[CELLS - 1]), (0, 0, 255, 255), "{width} × {height}");
        }
    }

    #[test]
    fn a_hole_counts_only_when_the_other_method_shows_a_picture_there() {
        assert_eq!(verdict(&with_hole(), &lit()), Verdict::Hole);
        assert_eq!(verdict(&with_hole(), &with_hole()), Verdict::Same);
        assert_eq!(verdict(&lit(), &with_hole()), Verdict::Same);
        assert_eq!(verdict(&probe(0, |_, _| false), &probe(0, |_, _| false)), Verdict::Same);
        assert_eq!(verdict(&probe(0, |_, _| false), &lit()), Verdict::AllBlack);
    }

    /// O Windows desenha uma borda em volta da tela durante o WGC, e só o Desktop Duplication a enxerga.
    #[test]
    fn the_border_of_the_capture_is_not_a_picture() {
        let mut bordered = probe(0, |_, _| false);
        for (index, pixel) in bordered.bgra.chunks_exact_mut(4).enumerate() {
            let (x, y) = (index % PROBE_SIZE.0, index / PROBE_SIZE.0);
            if x < 2 || y < 2 || x >= PROBE_SIZE.0 - 2 || y >= PROBE_SIZE.1 - 2 {
                pixel.fill(255);
            }
        }
        assert_eq!(verdict(&probe(0, |_, _| false), &bordered), Verdict::Same);
        // Buraco encostado na beira continua sendo buraco.
        assert_eq!(verdict(&probe(LIT, |column, row| column < 4 && row == 0), &lit()), Verdict::Hole);
    }

    #[test]
    fn the_thresholds_are_the_ones_asked_for() {
        assert_eq!(verdict(&probe(2, |_, _| false), &probe(12, |_, _| false)), Verdict::AllBlack);
        assert_eq!(verdict(&probe(3, |_, _| false), &probe(12, |_, _| false)), Verdict::Same);
        assert_eq!(verdict(&probe(2, |_, _| false), &probe(11, |_, _| false)), Verdict::Same);
        let loose = Limits { black_max: 5, lit_min: 9, ..Limits::default() };
        assert_eq!(compare(&probe(5, |_, _| false), &probe(9, |_, _| false), &loose).verdict, Verdict::AllBlack);
    }

    #[test]
    fn four_neighbours_make_a_hole_and_scattered_cells_do_not() {
        let in_a_row = probe(LIT, |column, row| row == 3 && (30..32).contains(&column) || row == 4 && (30..32).contains(&column));
        assert_eq!(verdict(&in_a_row, &lit()), Verdict::Hole);
        assert_eq!(verdict(&probe(LIT, |column, row| row == 3 && column < 3), &lit()), Verdict::Same);
        assert_eq!(verdict(&probe(LIT, |column, row| (column + row) % 2 == 0), &lit()), Verdict::Same);
        // O fim de uma linha não é vizinho do começo da seguinte.
        assert_eq!(verdict(&probe(LIT, |column, row| row == 3 && column > 29 || row == 4 && column < 2), &lit()), Verdict::Same);
    }

    #[test]
    fn a_hole_seen_three_times_in_a_row_switches_half_a_second_after_the_first() {
        assert_eq!(decide(&vec![(with_hole(), lit()); 5]), Some(SECOND / 2));
        assert_eq!(decide(&vec![(with_hole(), with_hole()); 50]), None);
        assert_eq!(decide(&[(with_hole(), lit()), (with_hole(), lit()), (lit(), lit()), (with_hole(), lit()), (with_hole(), lit())]), None);
    }

    #[test]
    fn a_black_screen_switches_on_the_first_confirmation() {
        assert_eq!(decide(&vec![(probe(0, |_, _| false), lit()); 5]), Some(SECOND / 4));
    }

    #[test]
    fn protected_content_never_switches() {
        for (active, other) in [(true, false), (false, true)] {
            let pair = (Probe { protected: active, ..with_hole() }, Probe { protected: other, ..lit() });
            assert_eq!(verdict(&pair.0, &pair.1), Verdict::Protected);
            assert_eq!(decide(&vec![pair; 50]), None);
        }
    }

    #[test]
    fn a_difference_that_moves_does_not_switch_and_the_pace_goes_back_to_one_second() {
        let mut decider = Decider::new(Limits::default());
        assert_eq!(decider.interval(), SECOND);
        for step in 0..50 {
            let moving = probe(LIT, |column, row| (step * 5 % 28..step * 5 % 28 + 4).contains(&column) && (5..8).contains(&row));
            assert!(!decider.observe(step as Tick * SECOND, &compare(&moving, &lit(), &Limits::default())));
            assert_eq!(decider.interval(), if step % 2 == 0 { CONFIRM_EVERY } else { SECOND }, "sonda {step}");
        }
    }

    #[test]
    fn switches_are_at_least_thirty_seconds_apart() {
        let mut decider = Decider::new(Limits::default());
        let hole = compare(&with_hole(), &lit(), &Limits::default());
        decider.switched(5 * SECOND);
        let mut now = 6 * SECOND;
        let mut probes = 0;
        while !decider.observe(now, &hole) {
            now += decider.interval();
            probes += 1;
        }
        assert_eq!(now / SECOND, 35);
        // Buraco já confirmado espera no ritmo normal, sem sondar quatro vezes por segundo.
        assert!(probes < 35, "{probes} sondas");
    }

    #[test]
    fn a_cursor_is_not_a_change_and_a_video_is() {
        let limits = Limits::default();
        let still = Grid::new(&lit().bgra);
        let cursor = Grid::new(&probe(LIT, |column, row| row == 3 && column < 2).bgra);
        assert!(!changed(&still, &still, &limits));
        assert!(!changed(&still, &cursor, &limits));
        assert!(changed(&still, &Grid::new(&with_hole().bgra), &limits));
        assert!(changed(&Grid::new(&with_hole().bgra), &still, &limits));
    }
}
