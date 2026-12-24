//! Curvas e transições da interface.
use egui::{Context, Id, Response, Ui};

pub const FADE: f32 = 0.5;
pub const HOVER: f32 = 0.15;

pub fn reduced(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(Id::unique("rewindeck-reduce-motion")).unwrap_or(false))
}

pub fn set_reduced(ctx: &Context, reduced: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("rewindeck-reduce-motion"), reduced));
}

fn bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    let axis = |s: f32, p1: f32, p2: f32| 3.0 * (1.0 - s).powi(2) * s * p1 + 3.0 * (1.0 - s) * s * s * p2 + s * s * s;
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..18 {
        let middle = (low + high) * 0.5;
        if axis(middle, x1, x2) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    axis((low + high) * 0.5, y1, y2)
}

/// CSS `ease`, curva padrão do notifier extraído.
pub fn ease(t: f32) -> f32 {
    bezier(t, 0.25, 0.1, 0.25, 1.0)
}
pub fn ease_in_out(t: f32) -> f32 {
    bezier(t, 0.42, 0.0, 0.58, 1.0)
}

/// Interpolação retargetável: inverter a abertura não provoca salto.
#[derive(Debug, Default)]
pub struct Transition {
    value: f32,
    from: f32,
    target: f32,
    since: f64,
    initialized: bool,
}

impl Transition {
    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn initialize(&mut self, value: f32) {
        if !self.initialized {
            *self = Self { value, from: value, target: value, initialized: true, ..Self::default() };
        }
    }

    pub fn sample(&mut self, target: f32, now: f64, duration: f32, reduced: bool) -> f32 {
        if !self.initialized || reduced {
            *self = Self { value: target, from: target, target, since: now, initialized: true };
            return target;
        }
        if self.target != target {
            self.from = self.value;
            self.target = target;
            self.since = now;
        }
        let progress = ((now - self.since).max(0.0) as f32 / duration.max(f32::EPSILON)).clamp(0.0, 1.0);
        self.value = self.from + (self.target - self.from) * ease_in_out(progress);
        self.value
    }
}

pub fn hover(ui: &Ui, response: &Response, channel: &'static str) -> f32 {
    let wanted = response.enabled() && (response.hovered() || response.has_focus());
    if reduced(ui.ctx()) {
        return f32::from(wanted);
    }
    ui.ctx().animate_bool_with_time_and_easing(response.id.with(channel), wanted, HOVER, ease)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn css_curves_match_reference_control_points() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.802403).abs() < 0.0001);
        assert!((ease_in_out(0.5) - 0.5).abs() < 0.0001);
    }
    #[test]
    fn closing_remains_visible_until_fade_finishes_and_can_reverse() {
        let mut fade = Transition::default();
        assert_eq!(fade.sample(0.0, 0.0, FADE, false), 0.0);
        assert_eq!(fade.sample(1.0, 1.0, FADE, false), 0.0);
        let half = fade.sample(1.0, 1.25, FADE, false);
        assert!((half - 0.5).abs() < 0.001);
        assert_eq!(fade.sample(0.0, 1.25, FADE, false), half);
        assert_eq!(fade.sample(0.0, 1.75, FADE, false), 0.0);
        assert_eq!(fade.sample(1.0, 1.8, FADE, true), 1.0);
        assert_eq!(fade.sample(0.0, 1.9, FADE, true), 0.0);
    }
}
