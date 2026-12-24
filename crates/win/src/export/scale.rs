//! Muda o tamanho de uma imagem em NV12 pelo processador, para quando a placa não faz isso.

/// Os pontos de origem de cada ponto de destino, ao longo de um lado, e o peso de cada um.
struct Axis(Vec<(usize, Vec<f32>)>);

impl Axis {
    /// Filtro triangular. Ao reduzir ele alarga, e assim nenhum pixel da origem fica sem contar.
    fn new(from: usize, to: usize) -> Self {
        let step = from as f32 / to as f32;
        let reach = step.max(1.0);
        let point = |index: usize| {
            let center = (index as f32 + 0.5) * step - 0.5;
            let first = (center - reach).ceil().max(0.0) as usize;
            let last = ((center + reach).floor() as usize).min(from - 1);
            let weights: Vec<f32> = (first..=last).map(|at| (1.0 - (at as f32 - center).abs() / reach).max(0.0)).collect();
            let total: f32 = weights.iter().sum();
            (first, weights.into_iter().map(|weight| weight / total).collect())
        };
        Self((0..to).map(point).collect())
    }
}

/// Um plano da imagem: a luz tem um canal, e a cor, dois intercalados.
struct Plane {
    columns: Axis,
    rows: Axis,
    channels: usize,
}

impl Plane {
    /// `bytes` começa no canto do pedaço que interessa, e cada linha está a `stride` bytes da anterior.
    fn resize(&self, bytes: &[u8], stride: usize, output: &mut Vec<u8>) {
        let row = |at: usize| -> Vec<f32> {
            let line = &bytes[at * stride..];
            let sum = |(first, weights): &(usize, Vec<f32>), channel: usize| -> f32 {
                weights.iter().enumerate().map(|(tap, weight)| f32::from(line[(first + tap) * self.channels + channel]) * weight).sum()
            };
            self.columns.0.iter().flat_map(|point| (0..self.channels).map(move |channel| sum(point, channel))).collect()
        };
        // As linhas de origem já reduzidas que a linha de destino ainda usa.
        let mut ready: std::collections::VecDeque<(usize, Vec<f32>)> = std::collections::VecDeque::new();
        for (first, weights) in &self.rows.0 {
            while ready.front().is_some_and(|(at, _)| at < first) {
                ready.pop_front();
            }
            for at in *first..first + weights.len() {
                if ready.back().is_none_or(|(last, _)| *last < at) {
                    ready.push_back((at, row(at)));
                }
            }
            let mixed = (0..self.columns.0.len() * self.channels)
                .map(|column| ready.iter().zip(weights).map(|((_, line), weight)| line[column] * weight).sum::<f32>());
            output.extend(mixed.map(|value| value.round() as u8));
        }
    }
}

/// Recorta e muda de tamanho. As contas de cada ponto são feitas uma vez e valem para todos os quadros.
pub struct Scaler {
    luma: Plane,
    chroma: Plane,
    area: [usize; 4],
    size: (usize, usize),
}

impl Scaler {
    /// Todos os números são pares.
    pub fn new(area: [u32; 4], size: (u32, u32)) -> Self {
        let area = area.map(|side| side as usize);
        let size = (size.0 as usize, size.1 as usize);
        let plane = |part: usize, channels| Plane {
            columns: Axis::new(area[2] / part, size.0 / part),
            rows: Axis::new(area[3] / part, size.1 / part),
            channels,
        };
        Self { luma: plane(1, 1), chroma: plane(2, 2), area, size }
    }

    /// `width` e `height` são os da imagem inteira, e `nv12` tem o tamanho que eles pedem.
    pub fn resize(&self, nv12: &[u8], (width, height): (usize, usize)) -> Vec<u8> {
        let [left, top, ..] = self.area;
        let mut output = Vec::with_capacity(self.size.0 * self.size.1 * 3 / 2);
        self.luma.resize(&nv12[top * width + left..], width, &mut output);
        self.chroma.resize(&nv12[(height + top / 2) * width + left..], width, &mut output);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Luz que cresce para a direita, e cor diferente em cada metade.
    fn image(width: usize, height: usize) -> Vec<u8> {
        let luma = (0..width * height).map(|at| (16 + at % width) as u8);
        let chroma = (0..width * height / 2).map(|at| match (at % width < width / 2, at % 2) {
            (true, 0) => 60,
            (true, _) => 70,
            (false, 0) => 180,
            (false, _) => 190,
        });
        luma.chain(chroma).collect()
    }

    #[test]
    fn the_same_size_gives_the_same_bytes() {
        let whole = image(64, 32);
        assert!(Scaler::new([0, 0, 64, 32], (64, 32)).resize(&whole, (64, 32)) == whole);
    }

    #[test]
    fn a_piece_keeps_its_light_and_its_color_when_it_grows_or_shrinks() {
        let whole = image(128, 64);
        for size in [(64, 128), (32, 32), (16, 30)] {
            let piece = Scaler::new([64, 0, 32, 64], size).resize(&whole, (128, 64));
            let (width, height) = (size.0 as usize, size.1 as usize);
            assert_eq!(piece.len(), width * height * 3 / 2);
            let (luma, chroma) = piece.split_at(width * height);
            for row in luma.chunks(width) {
                assert!(row.is_sorted() && row[0].abs_diff(80) <= 2 && row[width - 1].abs_diff(111) <= 2, "{size:?}: {row:?}");
            }
            assert!(chroma.as_chunks::<2>().0.iter().all(|color| *color == [180, 190]), "{size:?}");
        }
    }
}
