//! O ícone do programa. Um desenho só alimenta a bandeja, a janela e o `.ico` do executável e do instalador.

const PLATE: [u8; 3] = [0x76, 0xB9, 0x00];
const ARROWS: [u8; 3] = [0x12, 0x17, 0x1A];
/// Amostras por lado de cada pixel. Sem isso, a diagonal fica serrilhada em 16 pixels.
const SAMPLES: u32 = 8;

/// Dois triângulos voltando, numa placa de canto cortado. As medidas são de uma grade de 64 x 64.
pub struct AppIcon;

impl AppIcon {
    /// RGBA sem alfa pré-multiplicado, de cima para baixo.
    pub fn rgba(side: u32) -> Vec<u8> {
        (0..side * side).flat_map(|index| Self::pixel(index % side, index / side, side)).collect()
    }

    fn pixel(column: u32, row: u32, side: u32) -> [u8; 4] {
        let at = |pixel: u32, sample: u32| (pixel as f32 + (sample as f32 + 0.5) / SAMPLES as f32) * 64.0 / side as f32;
        let (mut sum, mut covered) = ([0u32; 3], 0u32);
        for sample in 0..SAMPLES * SAMPLES {
            if let Some(color) = Self::color(at(column, sample % SAMPLES), at(row, sample / SAMPLES)) {
                covered += 1;
                for (sum, channel) in sum.iter_mut().zip(color) {
                    *sum += u32::from(channel);
                }
            }
        }
        if covered == 0 {
            return [0; 4];
        }
        let [red, green, blue] = sum.map(|sum| (sum / covered) as u8);
        [red, green, blue, (covered * 255 / (SAMPLES * SAMPLES)) as u8]
    }

    fn color(x: f32, y: f32) -> Option<[u8; 3]> {
        const HALF: f32 = 29.0;
        const RADIUS: f32 = 9.0;
        let past = |value: f32| ((value - 32.0).abs() - (HALF - RADIUS)).max(0.0);
        let plate = past(x).hypot(past(y)) <= RADIUS && x - y <= 40.0;
        let arrow = [11.0, 30.0].iter().any(|tip| (0.0..=19.0).contains(&(x - tip)) && (y - 32.0).abs() <= (x - tip) * 15.0 / 19.0);
        plate.then_some(if arrow { ARROWS } else { PLATE })
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use super::*;

    /// Monta o `.ico`: bitmaps nos tamanhos pequenos, que todo leitor entende, e PNG no de 256.
    struct IconFile;

    impl IconFile {
        const SIDES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

        fn bytes() -> Vec<u8> {
            let images = Self::SIDES.map(|side| if side == 256 { Self::png(side) } else { Self::bitmap(side) });
            let mut file = [0u16, 1, Self::SIDES.len() as u16].map(u16::to_le_bytes).concat();
            let mut offset = 6 + 16 * Self::SIDES.len();
            for (side, image) in Self::SIDES.iter().zip(&images) {
                // Zero quer dizer 256.
                let side = *side as u8;
                file.extend([side, side, 0, 0, 1, 0, 32, 0]);
                file.extend((image.len() as u32).to_le_bytes());
                file.extend((offset as u32).to_le_bytes());
                offset += image.len();
            }
            file.extend(images.concat());
            file
        }

        fn png(side: u32) -> Vec<u8> {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, side, side);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&AppIcon::rgba(side)).unwrap();
            bytes
        }

        /// BGRA de baixo para cima, seguido da máscara antiga, que fica zerada: quem manda é o alfa.
        fn bitmap(side: u32) -> Vec<u8> {
            let mut bytes: Vec<u8> =
                [40, side, side * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|word: &u32| word.to_le_bytes()).collect();
            for row in AppIcon::rgba(side).chunks_exact(side as usize * 4).rev() {
                bytes.extend(row.as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]]));
            }
            bytes.resize(bytes.len() + (side.div_ceil(32) * 4 * side) as usize, 0);
            bytes
        }
    }

    /// Mudou o desenho? Rode com `REWINDECK_WRITE_ICON=1` para refazer o arquivo.
    #[test]
    fn the_icon_file_matches_the_drawing() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/rewindeck.ico");
        let bytes = IconFile::bytes();
        if env::var_os("REWINDECK_WRITE_ICON").is_some() {
            fs::write(&path, &bytes).unwrap();
        }
        assert!(fs::read(&path).unwrap() == bytes, "assets/icons/rewindeck.ico não é o desenho atual");
    }

    #[test]
    fn the_corners_are_clear_and_the_plate_is_green() {
        let image = AppIcon::rgba(64);
        let pixel = |x: usize, y: usize| &image[(y * 64 + x) * 4..][..4];
        assert_eq!(image.len(), 64 * 64 * 4);
        assert_eq!(pixel(0, 0), [0; 4]);
        assert_eq!(pixel(57, 6), [0; 4], "canto cortado");
        assert_eq!(pixel(32, 55), [PLATE[0], PLATE[1], PLATE[2], 255]);
        assert_eq!(pixel(26, 32), [ARROWS[0], ARROWS[1], ARROWS[2], 255]);
    }
}
