//! Cena nossa, uma estrada ao amanhecer: fundo da demonstração, vídeo do tocador simulado e fonte de quadros.

use std::f32::consts::TAU;

use egui::{Color32, ColorImage};

const HORIZON: f32 = 0.54;
const SPEED: f32 = 9.0;
/// Pinheiros por lado e a distância entre eles, em unidades de profundidade.
const PINES: usize = 14;
const SPACING: f32 = 4.0;

type Color = [f32; 3];

const SKY_TOP: Color = [0.05, 0.16, 0.22];
const SKY_LOW: Color = [0.93, 0.72, 0.50];
const HAZE: Color = [0.78, 0.62, 0.48];
/// Da serra mais longe à mais perto: cor, altura, frequência e velocidade.
const RIDGES: [(Color, f32, f32, f32); 3] =
    [([0.38, 0.49, 0.50], 0.17, 3.1, 0.004), ([0.20, 0.35, 0.37], 0.11, 5.3, 0.010), ([0.10, 0.22, 0.24], 0.06, 9.7, 0.022)];
const GRASS: [Color; 2] = [[0.13, 0.24, 0.20], [0.15, 0.27, 0.22]];
const ROAD: [Color; 2] = [[0.19, 0.21, 0.23], [0.21, 0.23, 0.25]];
const PAINT: Color = [0.90, 0.86, 0.76];
const PINE: Color = [0.05, 0.13, 0.13];

/// O mesmo `seconds` dá sempre a mesma imagem.
// ponytail: uma thread, para prévia e vídeo de demonstração. Em 1080p a 60 quadros, renderize menor e amplie.
pub fn draw([width, height]: [usize; 2], seconds: f64) -> ColorImage {
    // Dá a volta antes de o `f32` perder a precisão.
    let time = (seconds % 3600.0) as f32;
    let aspect = width as f32 / height as f32;
    let mut canvas = Canvas { width, height, pixels: vec![[0.0; 3]; width * height] };
    let ridges: Vec<[f32; 3]> = (0..width).map(|x| ridge_heights(x as f32 / width as f32 * aspect, time)).collect();
    for row in 0..height {
        let v = (row as f32 + 0.5) / height as f32;
        for (column, heights) in ridges.iter().enumerate() {
            let u = ((column as f32 + 0.5) / width as f32 - 0.5) * aspect;
            canvas.pixels[row * width + column] = if v < HORIZON { sky(u, v, heights) } else { ground(u, v, time) };
        }
    }
    pines(&mut canvas, aspect, time);
    car(&mut canvas, aspect, time);
    let pixels = canvas.pixels.iter().map(|&[red, green, blue]| Color32::from_rgb(byte(red), byte(green), byte(blue))).collect();
    ColorImage::new([width, height], pixels)
}

/// A mesma imagem em BGRA, o formato da captura.
pub fn bgra(image: &ColorImage) -> Vec<u8> {
    image.pixels().iter().flat_map(|pixel| [pixel.b(), pixel.g(), pixel.r(), 255]).collect()
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let amount = amount.clamp(0.0, 1.0);
    std::array::from_fn(|channel| from[channel] + (to[channel] - from[channel]) * amount)
}

fn ridge_heights(x: f32, time: f32) -> [f32; 3] {
    RIDGES.map(|(_, height, frequency, speed)| {
        let x = (x + time * speed) * frequency;
        height * (0.62 + 0.24 * x.sin() + 0.10 * (x * 2.3 + 1.0).sin() + 0.04 * (x * 7.1).sin())
    })
}

fn sky(u: f32, v: f32, heights: &[f32; 3]) -> Color {
    let above = HORIZON - v;
    for ((color, ..), height) in RIDGES.iter().zip(heights).rev() {
        if above < *height {
            return mix(HAZE, *color, 0.55 + above * 2.5);
        }
    }
    let color = mix(SKY_TOP, SKY_LOW, (v / HORIZON).powf(1.6));
    let sun = (u - 0.36).hypot(v - 0.27);
    let glow = mix(color, [1.0, 0.86, 0.62], 0.55 * (1.0 - sun / 0.34).max(0.0).powi(2));
    mix(glow, [1.0, 0.95, 0.82], (0.052 - sun) * 300.0)
}

/// Meio da estrada na profundidade `depth`: a curva cresce para longe.
fn bend(depth: f32, time: f32) -> f32 {
    0.010 * (time * 0.22).sin() * (depth / 6.0).powi(2).min(9.0)
}

fn ground(u: f32, v: f32, time: f32) -> Color {
    let below = (v - HORIZON).max(0.001);
    let depth = 0.5 / below;
    let along = depth + time * SPEED;
    let across = (u - bend(depth, time)) / below;
    let band = usize::from((along / 3.0).rem_euclid(2.0) < 1.0);
    let edge = across.abs();
    let color = match edge {
        edge if edge > 1.55 => GRASS[band],
        edge if edge > 1.47 => PAINT,
        edge if edge < 0.03 && (along / 2.4).rem_euclid(1.0) < 0.5 => PAINT,
        _ => ROAD[band],
    };
    mix(color, HAZE, (depth - 3.0) / 40.0)
}

struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<Color>,
}

impl Canvas {
    /// Trapézio de pé, em frações da altura da imagem.
    fn trapezoid(&mut self, center: f32, (top, bottom): (f32, f32), (above, below): (f32, f32), color: Color) {
        let scale = self.height as f32;
        let middle = self.width as f32 / 2.0 + center * scale;
        let first = (top * scale).max(0.0) as usize;
        let last = ((bottom * scale).max(0.0) as usize).min(self.height);
        for row in first..last {
            let along = ((row as f32 + 0.5) / scale - top) / (bottom - top);
            let half = (above + (below - above) * along.clamp(0.0, 1.0)) * scale;
            let from = (middle - half).round().max(0.0) as usize;
            let to = ((middle + half).round().max(0.0) as usize).min(self.width);
            if from < to {
                self.pixels[row * self.width + from..row * self.width + to].fill(color);
            }
        }
    }
}

fn pines(canvas: &mut Canvas, aspect: f32, time: f32) {
    let travelled = time * SPEED;
    let first = (travelled / SPACING).ceil();
    for index in (0..PINES).rev() {
        let number = first + index as f32;
        let depth = number * SPACING - travelled + 0.9;
        let below = 0.5 / depth;
        let base = HORIZON + below;
        let color = mix(PINE, HAZE, (depth - 3.0) / 70.0);
        for side in [-1.0, 1.0] {
            // Cada pinheiro tem altura e distância próprias, sempre as mesmas.
            let variation = (number * 12.9 + side * 4.1).sin();
            let center = bend(depth, time) + side * below * (2.5 + 0.5 * variation);
            let tall = below * (2.1 + 0.5 * variation);
            if center.abs() - tall > aspect / 2.0 {
                continue;
            }
            canvas.trapezoid(center, (base - tall * 0.2, base), (tall * 0.03, tall * 0.03), color);
            for (top, bottom, half) in [(0.52, 0.12, 0.25), (0.76, 0.36, 0.19), (1.0, 0.62, 0.13)] {
                canvas.trapezoid(center, (base - tall * top, base - tall * bottom), (0.0, tall * half), color);
            }
        }
    }
}

fn car(canvas: &mut Canvas, aspect: f32, time: f32) {
    let sway = 0.008 * (time * 0.9 * TAU / 6.0).sin();
    let center = sway + 0.10 * aspect.min(1.8);
    let bounce = 0.0015 * (time * 11.0).sin();
    let at = |top: f32, bottom: f32| (0.70 + top + bounce, 0.70 + bottom + bounce);
    canvas.trapezoid(center, (0.872, 0.886), (0.135, 0.145), [0.07, 0.08, 0.09]);
    for side in [-1.0, 1.0] {
        canvas.trapezoid(center + side * 0.098, at(0.13, 0.182), (0.024, 0.024), [0.03, 0.03, 0.04]);
    }
    canvas.trapezoid(center, at(0.0, 0.07), (0.066, 0.104), [0.62, 0.20, 0.13]);
    canvas.trapezoid(center, at(0.012, 0.062), (0.058, 0.090), [0.10, 0.16, 0.19]);
    canvas.trapezoid(center, at(0.066, 0.15), (0.128, 0.132), [0.80, 0.29, 0.17]);
    canvas.trapezoid(center, at(0.128, 0.158), (0.132, 0.126), [0.16, 0.09, 0.08]);
    for side in [-1.0, 1.0] {
        canvas.trapezoid(center + side * 0.098, at(0.084, 0.104), (0.026, 0.026), [1.0, 0.62, 0.36]);
    }
    canvas.trapezoid(center, at(0.092, 0.118), (0.034, 0.034), PAINT);
}
