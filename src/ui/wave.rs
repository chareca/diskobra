//! The background of the display: a dithered wave. Its height and its color show how full the disk is.

use super::display::{Motion, SLOW};
use super::light::Light;
use super::pixels::{self, BLACK};
use eframe::egui::*;

#[derive(Default)]
pub struct Wave {
    /// The used part of the disk, from 0 to 1. `None` if the app does not know the disk.
    target: Option<f32>,
    level: f32,
    strength: f32,
    phase: f32,
    texture: Option<TextureHandle>,
    drawn: Option<Frame>,
    /// The time of the last picture.
    since: f64,
    /// The light of the things on the display.
    pub light: Light,
    /// The places of the wave and of the light, below all other things.
    slots: Option<[layers::ShapeIdx; 2]>,
}

/// A place with text, where the wave is dark. `lit` goes to 1 when the user points to a button: then its cells go on.
#[derive(Clone, PartialEq)]
pub struct Quiet {
    pub rect: Rect,
    pub lit: f32,
}

impl From<Rect> for Quiet {
    fn from(rect: Rect) -> Self {
        Self { rect, lit: 0.0 }
    }
}

/// The values that change the picture.
#[derive(PartialEq)]
struct Frame {
    size: [usize; 2],
    phase: i32,
    level: i32,
    strength: i32,
    color: Color32,
    light: i64,
    quiet: Vec<Quiet>,
}

/// Light sky blue for an empty disk, red for a full disk.
pub fn color(level: f32) -> Color32 {
    // Violet and pink between them: a dark yellow or green looks dirty on black.
    const STOPS: [(f32, Color32); 7] = [
        (0.0, Color32::from_rgb(140, 216, 255)),
        (0.3, Color32::from_rgb(104, 172, 255)),
        (0.5, Color32::from_rgb(142, 126, 255)),
        (0.65, Color32::from_rgb(212, 92, 246)),
        (0.77, Color32::from_rgb(255, 66, 150)),
        (0.86, Color32::from_rgb(250, 40, 50)),
        (0.97, Color32::from_rgb(230, 16, 26)),
    ];
    let level = level.clamp(0.0, 0.97);
    let i = STOPS[1..STOPS.len() - 1].iter().take_while(|s| s.0 < level).count();
    let ((a, from), (b, to)) = (STOPS[i], STOPS[i + 1]);
    from.lerp_to_gamma(to, (level - a) / (b - a))
}

/// The wave behind text. The text has the contrast of WCAG AA on it.
fn behind_text(color: Color32) -> Color32 {
    BLACK.lerp_to_gamma(color, 0.2)
}

/// The text of a button on the cells that are on.
pub const ON_LIGHT: Color32 = Color32::from_rgb(14, 6, 8);

fn lit(color: Color32) -> Color32 {
    color.lerp_to_gamma(Color32::WHITE, 0.45)
}

/// The place of the crest in a column, from 0 at the top to 1 at the bottom. It is always visible: a full disk has its
/// crest below the top of the display. `layer` 1 is the wave in the back.
fn crest(x: f32, level: f32, phase: f32, layer: f32) -> f32 {
    let x = x + layer * 37.0;
    let phase = phase * (1.0 - 0.35 * layer);
    let swell = 0.62 * (x * 0.041 + phase * 0.6).sin() + 0.38 * (x * 0.069 - phase * 0.43 + 1.3).sin();
    0.93 - 0.76 * level - 0.065 * layer - 0.05 * swell
}

/// How deep `y` is in the wave, from 0 at the crest to 1.
fn depth(y: f32, crest: f32) -> f32 {
    ((y - crest) / (1.05 - crest)).clamp(0.0, 1.0)
}

/// The number of steps of the density curve.
const DEPTHS: usize = 1024;

/// How many cells are lit: none at the crest, and gradually more to the bottom. There is no edge.
fn density(depth: f32) -> f32 {
    (1.25 * depth.powf(1.15)).min(0.92)
}

impl Wave {
    pub fn aim(&mut self, level: Option<f32>) {
        self.target = level.or(self.target);
    }

    /// For `tests/ui.rs`. The unit tests of the app do not use it.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn target(&self) -> Option<f32> {
        self.target
    }

    /// Starts the picture of the display. The other things come after this function and before `paint`.
    pub fn start(&mut self, ui: &Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0, BLACK);
        self.slots = Some([ui.painter().add(Shape::Noop), ui.painter().add(Shape::Noop)]);
        self.light.clear(rect);
    }

    /// Draws the wave and the light.
    pub fn paint(&mut self, ui: &Ui, rect: Rect, quiet: Vec<Quiet>, strength: f32, motion: Motion) {
        let Some([slot, light]) = self.slots.take() else { return };
        self.light.spread();
        self.light.paint(ui, light);
        let target = self.target.unwrap_or(0.0);
        let ease = |from: f32, to: f32, speed: f32| {
            let next = to + (from - to) * (-motion.dt * speed).exp();
            if motion.jumps() || (next - to).abs() < 0.002 { to } else { next }
        };
        if self.drawn.is_none() {
            (self.level, self.strength) = (if motion.still { target } else { 0.0 }, strength);
        }
        self.level = ease(self.level, target, 2.6);
        self.strength = ease(self.strength, strength, 5.0);
        self.phase += motion.dt * motion.shimmer;
        if self.level != target || self.strength != strength || motion.shimmer > 0.0 {
            motion.animate(ui.ctx(), SLOW);
        }

        let pitch = pixels::wave_pitch(ui.pixels_per_point());
        let size = [(rect.width() / pitch).ceil() as usize, (rect.height() / pitch).ceil() as usize];
        let frame = Frame {
            size,
            phase: (self.phase * 30.0) as i32,
            level: (self.level * 2000.0) as i32,
            strength: (self.strength * 200.0) as i32,
            color: motion.skin.background.unwrap_or(color(self.level)),
            light: self.light.amount(),
            quiet,
        };
        // The snake has more frames than the wave. This picture waits, except if it has a different size.
        let wait = !motion.jumps()
            && motion.now - self.since < 0.9 / SLOW as f64
            && self.drawn.as_ref().is_some_and(|old| old.size == frame.size && old.strength == frame.strength);
        if wait && self.drawn.as_ref() != Some(&frame) {
            motion.animate(ui.ctx(), SLOW);
        } else if self.drawn.as_ref() != Some(&frame) {
            self.since = motion.now;
            let image = self.image(frame.color, size, rect, pitch, &frame.quiet);
            self.drawn = Some(frame);
            match &mut self.texture {
                Some(texture) => texture.set(image, TextureOptions::NEAREST),
                None => self.texture = Some(ui.ctx().load_texture("wave", image, TextureOptions::NEAREST)),
            }
        }
        if let Some(texture) = &self.texture {
            let full = Rect::from_min_size(rect.min, vec2(size[0] as f32, size[1] as f32) * pitch);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().with_clip_rect(rect).set(slot, Shape::image(texture.id(), full, uv, Color32::WHITE));
        }
    }

    fn image(&self, color: Color32, [cols, rows]: [usize; 2], rect: Rect, pitch: f32, quiet: &[Quiet]) -> ColorImage {
        let known = self.target.is_some();
        let power = 0.4 + 0.6 * self.strength;
        // The color is dim at the crest, strong below it, and deeper at the bottom.
        let shade = |depth: f32| power * (0.45 + 2.2 * depth).min(1.0) * (1.0 - 0.45 * depth);
        let shades: Vec<_> = (0..=32).map(|i| BLACK.lerp_to_gamma(color, shade(i as f32 / 32.0))).collect();
        let crests: Vec<_> =
            (0..cols).map(|x| [0.0, 1.0].map(|layer| crest(x as f32, self.level, self.phase, layer))).collect();
        // The curve of the density, because the power is slow.
        let curve: Vec<_> = (0..=DEPTHS).map(|i| density(i as f32 / DEPTHS as f32)).collect();
        let density = |y: f32, crest: f32| curve[(depth(y, crest) * DEPTHS as f32) as usize];
        let strength = self.strength.powf(0.8);
        let high = |y: usize| (y as f32 + 0.5) / rows as f32;
        let mut cells = vec![BLACK; cols * rows];
        for (y, row) in cells.chunks_mut(cols).enumerate() {
            let (high, middle) = (high(y), rect.top() + (y as f32 + 0.5) * pitch);
            // The texts near this row.
            let near: Vec<_> = quiet.iter().filter(|q| q.rect.y_range().expand(138.0).contains(middle)).collect();
            let buttons = near.iter().any(|q| q.lit > 0.0);
            for (x, (out, &[front, far])) in row.iter_mut().zip(&crests).enumerate() {
                let bayer = pixels::bayer(x, y);
                // The wave in the back goes into the front wave without an edge.
                let mut part = 0.0;
                if known && high > front.min(far) {
                    part = (density(high, front) + 0.22 * density(high, far).min(0.5)).min(0.94) * strength;
                }
                // The light adds a maximum of 0.08. Most cells end here.
                if part + 0.08 <= bayer && !buttons {
                    continue;
                }
                let at = pos2(rect.left() + (x as f32 + 0.5) * pitch, middle);
                let top = front.min(far);
                let depth = ((high - top) / (1.0 - top)).clamp(0.0, 1.0);
                let mut cell = shades[(depth * 31.0 + pixels::bayer(y, x)) as usize];
                // The snake lights the cells near it, also some that were off.
                let light = self.light.at(at);
                let sum = light[0] + light[1] + light[2];
                if sum > 0.02 {
                    part += (sum * 0.06).min(0.08);
                    let add = |base: u8, light: f32| (base as f32 + light * 76.0).min(255.0) as u8;
                    cell = Color32::from_rgb(add(cell.r(), light[0]), add(cell.g(), light[1]), add(cell.b(), light[2]));
                }
                let mut on = part > bayer;
                if !near.is_empty() {
                    let place = pixels::bayer(x + 3, y + 5);
                    for q in &near {
                        let distance = q.rect.distance_to_pos(at);
                        // Near text, more and more cells are dark. Below the pointer, the cells of a button go on.
                        if (distance - 8.0) / 130.0 < place {
                            cell = behind_text(color);
                        }
                        if q.lit * (1.0 - (distance - 9.0) / 34.0).clamp(0.0, 1.0) > place {
                            (on, cell) = (true, lit(color));
                        }
                    }
                }
                if on {
                    *out = cell;
                }
            }
        }
        ColorImage::new([cols, rows], cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fuller_disk_has_a_higher_wave_with_a_visible_crest() {
        let crests = |level: f32| {
            let crest = move |i: usize| crest((i % 200) as f32, level, (i / 200) as f32 * 0.4, 0.0);
            (0..20_000).map(crest).fold((f32::MAX, f32::MIN), |(low, high), c| (low.min(c), high.max(c)))
        };
        let mut last = f32::MAX;
        for level in [0.0, 0.2, 0.4, 0.6, 0.8, 0.9, 1.0] {
            let (top, bottom) = crests(level);
            assert!(top > 0.08 && bottom < 0.99 && bottom - top > 0.05, "{level}: {top} to {bottom}");
            assert!(top < last);
            last = top;
        }
        // The cells are dense at the bottom and sparse at the crest.
        let density = |y, crest| density(depth(y, crest));
        assert!(density(0.95, 0.29) > 0.9);
        // There is no edge: from one row to the next one, the number of cells changes only a little.
        for y in 0..200 {
            let y = y as f32 / 200.0;
            assert!((density(y + 0.005, 0.29) - density(y, 0.29)).abs() < 0.02);
        }
    }

    #[test]
    fn text_has_contrast_on_the_wave() {
        for level in 0..=100 {
            let back = behind_text(color(level as f32 / 100.0));
            for text in [super::super::theme::ON_BLACK, super::super::theme::ON_BLACK_WEAK] {
                assert!(pixels::contrast(text, back) > 4.5, "{level} %");
            }
            assert!(pixels::contrast(ON_LIGHT, lit(color(level as f32 / 100.0))) > 4.5, "{level} %");
        }
    }

    #[test]
    fn an_empty_disk_is_blue_and_a_full_disk_is_red() {
        let (empty, full) = (color(0.02), color(0.99));
        assert!(empty.b() > 240 && empty.b() > empty.r());
        assert!(full.r() > 220 && full.g() < 60 && full.b() < 60);
        // Not brown: an almost full disk is clearly red.
        let almost = color(0.88);
        assert!(almost.r() > 220 && almost.g() < 60 && almost.b() < 60);
    }
}
