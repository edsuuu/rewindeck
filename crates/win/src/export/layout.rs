//! Que pedaço da imagem sai, e em que tamanho.

use super::Shape;

/// O tamanho do vertical quando a origem tem linhas para isso.
const VERTICAL: (u32, u32) = (1080, 1920);
/// O maior lado que os codificadores de H.264 aceitam. Só tela muito larga passa disso.
const LARGEST_SIDE: u32 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Esquerda, topo, largura e altura do pedaço, na imagem de origem. Tudo par, porque no NV12 a cor vale por dois pixels.
    pub area: [u32; 4],
    /// Tamanho do vídeo que sai.
    pub size: (u32, u32),
}

impl Layout {
    pub fn new((width, height): (u32, u32), shape: Shape, focus: f32) -> Self {
        let (whole, lines) = (width & !1, height & !1);
        // Metade da conta e o dobro depois: o par mais próximo de nove dezesseis avos da altura.
        let window = (lines * 9 + 16) / 32 * 2;
        if shape == Shape::Original || height > width || window >= whole {
            return Self { area: [0, 0, whole, lines], size: limited((whole, lines)) };
        }
        let focus = if focus.is_nan() { 0.5 } else { focus.clamp(0.0, 1.0) };
        let left = ((whole - window) as f32 * focus / 2.0).round() as u32 * 2;
        let size = if lines >= VERTICAL.0 { VERTICAL } else { (window, lines) };
        Self { area: [left, 0, window, lines], size }
    }

    /// Alguma parte da imagem fica de fora?
    pub fn crops(&self, source: (u32, u32)) -> bool {
        self.area != [0, 0, source.0, source.1]
    }

    /// Os pixels saem um a um, sem conta nenhuma.
    pub fn keeps_scale(&self) -> bool {
        (self.area[2], self.area[3]) == self.size
    }
}

/// Reduz, na mesma proporção, o que não cabe no H.264.
fn limited((width, height): (u32, u32)) -> (u32, u32) {
    let largest = width.max(height);
    if largest <= LARGEST_SIDE {
        return (width, height);
    }
    let side = |pixels: u32| (u64::from(pixels) * u64::from(LARGEST_SIDE) / u64::from(largest)) as u32 & !1;
    (side(width), side(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_goes_from_one_side_to_the_other() {
        let area = |focus| Layout::new((1920, 1080), Shape::Vertical, focus).area;
        assert_eq!(area(0.0), [0, 0, 608, 1080]);
        assert_eq!(area(0.5), [656, 0, 608, 1080]);
        assert_eq!(area(1.0), [1312, 0, 608, 1080]);
        assert_eq!((area(-3.0), area(7.0), area(f32::NAN)), (area(0.0), area(1.0), area(0.5)));
    }

    #[test]
    fn every_side_is_even_and_inside_the_image() {
        for source in [(1366, 768), (2560, 1440), (3440, 1440), (3840, 2160), (640, 360), (1280, 1024), (320, 192)] {
            for step in 0..=20 {
                let layout = Layout::new(source, Shape::Vertical, step as f32 / 20.0);
                let [left, top, width, height] = layout.area;
                assert!([left, top, width, height, layout.size.0, layout.size.1].iter().all(|side| side % 2 == 0), "{layout:?}");
                assert!(left + width <= source.0 && (top, height) == (0, source.1), "{layout:?}");
                // Esticar menos de meio por cento ninguém vê, e é o que o lado par custa.
                let (before, after) = (width as f32 / height as f32, layout.size.0 as f32 / layout.size.1 as f32);
                assert!((before / after - 1.0).abs() < 0.005, "{layout:?}");
                assert_eq!(layout.size == VERTICAL, source.1 >= 1080, "{layout:?}");
            }
        }
    }

    #[test]
    fn what_is_already_vertical_or_was_not_asked_to_change_stays_whole() {
        for (source, shape) in [((1080, 1920), Shape::Vertical), ((1200, 1920), Shape::Vertical), ((1920, 1080), Shape::Original)] {
            let layout = Layout::new(source, shape, 0.0);
            assert_eq!((layout.area, layout.size), ([0, 0, source.0, source.1], source));
            assert!(!layout.crops(source) && layout.keeps_scale());
        }
    }

    #[test]
    fn a_screen_too_wide_for_h264_is_reduced_without_cropping() {
        let layout = Layout::new((5120, 1440), Shape::Original, 0.5);
        assert_eq!((layout.size, layout.crops((5120, 1440)), layout.keeps_scale()), ((4096, 1152), false, false));
    }
}
