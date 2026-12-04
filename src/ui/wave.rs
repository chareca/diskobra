//! The background of the display: a dithered wave. Its height and its color show how full the disk is.

use super::display::Motion;
use super::pixels::{self, BLACK};
use eframe::egui::*;
use std::time::Duration;

#[derive(Default)]
pub struct Wave {
    /// The used part of the disk, from 0 to 1. `None` if the app does not know the disk.
    target: Option<f32>,
    level: f32,
    strength: f32,
    phase: f32,
    texture: Option<TextureHandle>,
    drawn: Option<Frame>,
}

/// The values that change the picture.
#[derive(PartialEq)]
struct Frame {
    size: [usize; 2],
    phase: i32,
    level: i32,
    strength: i32,
    quiet: Vec<Rect>,
}

/// Light sky blue for an empty disk, red for a full disk.
pub fn color(level: f32) -> Color32 {
    const STOPS: [(f32, Color32); 6] = [
        (0.0, Color32::from_rgb(140, 216, 255)),
        (0.35, Color32::from_rgb(92, 208, 232)),
        (0.6, Color32::from_rgb(98, 222, 172)),
        (0.72, Color32::from_rgb(252, 208, 78)),
        (0.84, Color32::from_rgb(244, 124, 50)),
        (0.97, Color32::from_rgb(232, 40, 30)),
    ];
    let level = level.clamp(0.0, 0.97);
    let i = STOPS[1..STOPS.len() - 1].iter().take_while(|s| s.0 < level).count();
    let ((a, from), (b, to)) = (STOPS[i], STOPS[i + 1]);
    from.lerp_to_gamma(to, (level - a) / (b - a))
}

/// The height of the wave in a column, from 0 at the top to 1 at the bottom.
fn surface(x: f32, level: f32, phase: f32) -> f32 {
    // A wave that is almost empty or almost full has less space to move.
    let height = 0.14 * (4.0 * level * (1.0 - level)).clamp(0.25, 1.0);
    let swell = 0.62 * (x * 0.052 + phase * 0.55).sin() + 0.38 * (x * 0.087 - phase * 0.4 + 1.3).sin();
    1.0 - level - height * swell
}

/// How many cells are lit at `y`, from 0 (none) to 1 (all).
fn density(y: f32, surface: f32) -> f32 {
    (y - surface) / 0.42 + 0.5
}

impl Wave {
    pub fn aim(&mut self, level: Option<f32>) {
        self.target = level.or(self.target);
    }

    /// Draws the wave into `slot`. There are no cells near the texts in `quiet`.
    pub fn paint(
        &mut self,
        ui: &Ui,
        slot: layers::ShapeIdx,
        rect: Rect,
        quiet: &[Rect],
        strength: f32,
        motion: Motion,
    ) {
        let Some(target) = self.target else { return };
        let ease = |from: f32, to: f32, speed: f32| {
            let next = to + (from - to) * (-motion.dt * speed).exp();
            if motion.still || (next - to).abs() < 0.002 { to } else { next }
        };
        if self.drawn.is_none() {
            (self.level, self.strength) = (if motion.still { target } else { 0.0 }, strength);
        }
        self.level = ease(self.level, target, 2.6);
        self.strength = ease(self.strength, strength, 5.0);
        self.phase += motion.dt * motion.shimmer;
        if self.level != target || self.strength != strength || motion.shimmer > 0.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }

        let pitch = pixels::wave_pitch(ui.pixels_per_point());
        let size = [(rect.width() / pitch).ceil() as usize, (rect.height() / pitch).ceil() as usize];
        let frame = Frame {
            size,
            phase: (self.phase * 30.0) as i32,
            level: (self.level * 2000.0) as i32,
            strength: (self.strength * 200.0) as i32,
            quiet: quiet.to_vec(),
        };
        if self.drawn.as_ref() != Some(&frame) {
            self.drawn = Some(frame);
            let image = self.image(size, rect, pitch, quiet);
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

    fn image(&self, [cols, rows]: [usize; 2], rect: Rect, pitch: f32, quiet: &[Rect]) -> ColorImage {
        let color = color(self.level);
        let shades: Vec<_> = (0..=16)
            .map(|i| BLACK.lerp_to_gamma(color, (0.28 + 0.72 * self.strength) * (1.0 - 0.2 * i as f32 / 16.0)))
            .collect();
        let surfaces: Vec<_> = (0..cols).map(|x| surface(x as f32, self.level, self.phase)).collect();
        let mut cells = Vec::with_capacity(cols * rows);
        for y in 0..rows {
            for (x, &surface) in surfaces.iter().enumerate() {
                let mut density = density((y as f32 + 0.5) / rows as f32, surface);
                let shade = (density.clamp(0.0, 1.0) * 16.0) as usize;
                // A weak wave has only some cells, so that it stays behind the ribbon.
                density = density.min(self.strength);
                if density > 0.0 {
                    // The cells go out gradually near the text.
                    let at = rect.min + vec2(x as f32 + 0.5, y as f32 + 0.5) * pitch;
                    let distance = quiet.iter().map(|q| q.distance_to_pos(at)).fold(f32::MAX, f32::min);
                    density = density.min((distance - 6.0) / 70.0);
                }
                cells.push(if density > pixels::bayer(x, y) { shades[shade] } else { BLACK });
            }
        }
        ColorImage::new([cols, rows], cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fuller_disk_has_a_higher_wave() {
        let covered = |level: f32| {
            let cells = (0..120).flat_map(|x| (0..100).map(move |y| (x, y)));
            let lit =
                cells.filter(|&(x, y)| density(y as f32 / 100.0, surface(x as f32, level, 2.0)) > pixels::bayer(x, y));
            lit.count() as f32 / 12_000.0
        };
        for level in [0.25, 0.5, 0.75] {
            assert!((covered(level) - level).abs() < 0.06, "{level}: {}", covered(level));
        }
        assert!(covered(0.02) < 0.12 && covered(0.98) > 0.88);
    }

    #[test]
    fn an_empty_disk_is_blue_and_a_full_disk_is_red() {
        let (empty, full) = (color(0.02), color(0.99));
        assert!(empty.b() > 240 && empty.b() > empty.r());
        assert!(full.r() > 220 && full.g() < 60 && full.b() < 60);
    }
}
