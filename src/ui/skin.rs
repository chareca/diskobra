//! The appearance that the user selects: the colors of the cobra and of the background, and what moves.

use super::pixels::{self, BLACK, PARTS, contrast};
use eframe::egui::{Color32, ThemePreference};

#[derive(Clone, Copy, PartialEq)]
pub struct Skin {
    pub cobra: Color32,
    pub hat: Color32,
    pub eye: Color32,
    /// `None`: the color shows how full the disk is.
    pub background: Option<Color32>,
    /// The files and the cobra in the scan.
    pub files: bool,
    pub snake: bool,
    pub animations: bool,
    pub theme: ThemePreference,
}

/// The form of the saved data.
pub type Saved = ([Color32; 3], Option<Color32>, [bool; 3], ThemePreference);

const FIRE: Color32 = Color32::from_rgb(238, 120, 48);

/// The name of a color is for screen readers.
pub type Preset = (&'static str, Color32);

pub const COBRAS: [Preset; 6] = [
    ("Purple", Color32::from_rgb(176, 62, 255)),
    ("Fire", FIRE),
    ("Amber", Color32::from_rgb(255, 196, 84)),
    ("Pink", Color32::from_rgb(255, 84, 170)),
    ("Blue", Color32::from_rgb(50, 124, 255)),
    ("Green", Color32::from_rgb(64, 206, 110)),
];
pub const HATS: [Preset; 5] = [
    ("Charcoal", Color32::from_rgb(84, 68, 72)),
    ("Brown", Color32::from_rgb(112, 68, 42)),
    ("Violet", Color32::from_rgb(94, 34, 118)),
    ("Ivory", Color32::from_rgb(214, 188, 152)),
    ("Navy", Color32::from_rgb(46, 60, 104)),
];
pub const EYES: [Preset; 5] = [
    ("Orange", Color32::from_rgb(255, 96, 34)),
    ("Red", Color32::from_rgb(255, 48, 64)),
    ("Yellow", Color32::from_rgb(255, 206, 60)),
    ("Blue", Color32::from_rgb(70, 196, 255)),
    ("Green", Color32::from_rgb(96, 240, 120)),
];
pub const BACKGROUNDS: [Preset; 5] = [
    ("Blue", Color32::from_rgb(104, 172, 255)),
    ("Violet", Color32::from_rgb(142, 126, 255)),
    ("Pink", Color32::from_rgb(255, 66, 150)),
    ("Red", Color32::from_rgb(250, 40, 50)),
    ("Gray", Color32::from_rgb(150, 150, 164)),
];

impl Default for Skin {
    fn default() -> Self {
        Self {
            cobra: COBRAS[0].1,
            hat: HATS[0].1,
            eye: EYES[0].1,
            background: None,
            files: true,
            snake: true,
            animations: true,
            theme: ThemePreference::System,
        }
    }
}

/// Changes a color of the user only as much as necessary: its contrast on black must be between two limits.
fn legible(mut color: Color32, low: f32, high: f32) -> Color32 {
    for _ in 0..40 {
        let contrast = contrast(color, BLACK);
        let goal = match () {
            _ if contrast < low => Color32::WHITE,
            _ if contrast > high => BLACK,
            _ => break,
        };
        color = color.lerp_to_gamma(goal, 0.06);
    }
    color.to_opaque()
}

/// A color from dark (0) through the color itself (0.75) to almost white (1), as hot metal.
fn gradient(color: Color32, heat: f32) -> Color32 {
    let heat = heat.clamp(0.0, 1.0);
    if heat <= 0.75 {
        BLACK.lerp_to_gamma(color, (heat / 0.75).powf(0.85))
    } else {
        color.lerp_to_gamma(Color32::from_rgb(255, 238, 244), ((heat - 0.75) / 0.25).powf(1.2) * 0.9)
    }
}

impl Skin {
    pub fn save(&self) -> Saved {
        let switches = [self.files, self.snake, self.animations];
        ([self.cobra, self.hat, self.eye], self.background, switches, self.theme)
    }

    pub fn load(([cobra, hat, eye], background, [files, snake, animations], theme): Saved) -> Self {
        Self { cobra, hat, eye, background, files, snake, animations, theme }.legible()
    }

    /// All the colors can be free colors.
    pub fn legible(self) -> Self {
        Self {
            cobra: legible(self.cobra, 3.4, 15.0),
            hat: legible(self.hat, 1.7, 14.0),
            eye: legible(self.eye, 4.5, 16.0),
            background: self.background.map(|color| legible(color, 3.0, 12.0)),
            ..self
        }
    }

    /// The color of the cobra at a heat.
    pub fn heat(&self, heat: f32) -> Color32 {
        if self.cobra == FIRE { pixels::heat_color(heat) } else { gradient(self.cobra, heat) }
    }

    /// The color of the rays and of the bubbles. They come from the eye.
    pub fn ray(&self, heat: f32) -> Color32 {
        if self.eye == EYES[0].1 { pixels::heat_color(heat) } else { gradient(self.eye, heat) }
    }

    /// The colors of the items. The largest item has the color of the cobra. The other colors keep their order, so that
    /// light and strong colors alternate.
    pub fn parts(&self) -> [Color32; 16] {
        let distance = |a: Color32, b: Color32| (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>();
        // The second color must be different without the hue.
        let better =
            |a: usize, b: usize| if contrast(self.cobra, PARTS[b]) > contrast(self.cobra, PARTS[a]) { b } else { a };
        let mut first = better(1, 2);
        if contrast(self.cobra, PARTS[first]) < 1.6 {
            first = (1..12).fold(first, better);
        }
        let mut parts = [self.cobra; 16];
        for (i, part) in parts.iter_mut().enumerate().skip(1) {
            *part = PARTS[(first + i - 1) % 16];
        }
        // The color that is not in use replaces the first one that is too near to the cobra.
        let free = PARTS[first - 1];
        let near = (1..16).find(|&i| distance(parts[i], self.cobra) < 100);
        if let Some(near) = near.filter(|_| distance(free, self.cobra) >= 100) {
            parts[near] = free;
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbors_stay_different_with_each_cobra() {
        let free = (0..216).map(|i| Color32::from_rgb((i % 6 * 51) as u8, (i / 6 % 6 * 51) as u8, (i / 36 * 51) as u8));
        for cobra in COBRAS.map(|c| c.1).into_iter().chain(free) {
            let skin = Skin { cobra, ..Skin::default() }.legible();
            let parts = skin.parts();
            assert_eq!(parts[0], skin.cobra);
            assert!(contrast(parts[0], parts[1]) > 1.4, "{cobra:?}: {}", contrast(parts[0], parts[1]));
            for (i, a) in parts.iter().enumerate().skip(1) {
                assert!(!parts[i + 1..].contains(a), "{cobra:?}: two items have the color {a:?}");
            }
            let near =
                parts[1..4].iter().all(|c| (0..3).map(|i| c[i].abs_diff(skin.cobra[i]) as u32).sum::<u32>() > 70);
            assert!(near, "{cobra:?}: {:?}", &parts[..4]);
        }
    }

    #[test]
    fn free_colors_are_legible() {
        for color in [BLACK, Color32::WHITE, Color32::BLUE, Color32::from_rgb(10, 0, 0)] {
            let skin =
                Skin { cobra: color, hat: color, eye: color, background: Some(color), ..Skin::default() }.legible();
            assert!(contrast(skin.cobra, BLACK) >= 3.4 && contrast(skin.eye, BLACK) >= 4.5);
            assert!(contrast(skin.hat, BLACK) >= 1.7);
        }
        // The presets do not change.
        for skin in COBRAS.map(|(_, cobra)| Skin { cobra, ..Skin::default() }) {
            assert!(skin == skin.legible());
        }
        let others = HATS.into_iter().zip(EYES).zip(BACKGROUNDS);
        for (((_, hat), (_, eye)), (_, back)) in others {
            let skin = Skin { hat, eye, background: Some(back), ..Skin::default() };
            assert!(skin == skin.legible(), "{hat:?} {eye:?} {back:?}");
        }
    }
}
