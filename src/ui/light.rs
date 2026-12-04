//! The light of the snake on the things around it.

use eframe::egui::*;

/// A field of light with large cells. It is smooth, so it needs only a small texture.
pub struct Light {
    rect: Rect,
    pitch: f32,
    size: [usize; 2],
    field: Vec<[f32; 3]>,
    texture: Option<TextureHandle>,
}

impl Default for Light {
    fn default() -> Self {
        Self { rect: Rect::ZERO, pitch: 8.0, size: [0; 2], field: Vec::new(), texture: None }
    }
}

impl Light {
    pub fn clear(&mut self, rect: Rect) {
        self.rect = rect;
        self.pitch = (rect.width().max(rect.height()) / 110.0).max(8.0);
        self.size = [rect.width(), rect.height()].map(|side| (side / self.pitch) as usize + 1);
        self.field.clear();
        self.field.resize(self.size[0] * self.size[1], [0.0; 3]);
    }

    fn cell(&self, at: Pos2) -> Option<usize> {
        let place = (at - self.rect.min) / self.pitch;
        let (x, y) = (place.x as usize, place.y as usize);
        (place.x >= 0.0 && place.y >= 0.0 && x < self.size[0] && y < self.size[1]).then(|| y * self.size[0] + x)
    }

    /// `side` is the size of the cell that shines.
    pub fn add(&mut self, at: Pos2, side: f32, color: Color32, strength: f32) {
        let share = strength * (side / self.pitch).powi(2) / 255.0;
        if let Some(cell) = self.cell(at) {
            for c in 0..3 {
                self.field[cell][c] += color[c] as f32 * share;
            }
        }
    }

    /// A number that changes with the light.
    pub fn amount(&self) -> i64 {
        self.field
            .iter()
            .enumerate()
            .map(|(i, [r, g, b])| ((r + 2.0 * g + 4.0 * b) * 500.0) as i64 * (i as i64 % 7 + 1))
            .sum()
    }

    pub fn at(&self, at: Pos2) -> [f32; 3] {
        self.cell(at).map_or([0.0; 3], |cell| self.field[cell])
    }

    /// The light goes out from its cells: strong near them, and weak up to some centimeters.
    pub fn spread(&mut self) {
        let mut near = self.field.clone();
        let mut far = near.clone();
        let mut space = near.clone();
        for _ in 0..3 {
            blur(&mut near, &mut space, self.size, 1);
        }
        for _ in 0..3 {
            blur(&mut far, &mut space, self.size, 5);
        }
        for (cell, (near, far)) in self.field.iter_mut().zip(near.iter().zip(&far)) {
            *cell = std::array::from_fn(|c| 0.6 * near[c] + 0.9 * far[c]);
        }
    }

    /// Adds the light to the colors that are already there.
    pub fn paint(&mut self, ui: &Ui, slot: layers::ShapeIdx) {
        let pixels = self.field.iter().map(|light| {
            let [r, g, b] = light.map(|v| ((1.0 - (-v * 0.95).exp()) * 200.0) as u8);
            // Without alpha, egui adds the color.
            Color32::from_rgba_premultiplied(r, g, b, 0)
        });
        let image = ColorImage::new(self.size, pixels.collect());
        match &mut self.texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => self.texture = Some(ui.ctx().load_texture("light", image, TextureOptions::LINEAR)),
        }
        if let Some(texture) = &self.texture {
            let full = Rect::from_min_size(self.rect.min, vec2(self.size[0] as f32, self.size[1] as f32) * self.pitch);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().with_clip_rect(self.rect).set(slot, Shape::image(texture.id(), full, uv, Color32::WHITE));
        }
    }
}

/// The mean of the cells around each cell, first in the rows and then in the columns.
fn blur(field: &mut [[f32; 3]], space: &mut [[f32; 3]], [cols, rows]: [usize; 2], radius: usize) {
    let share = 1.0 / (2 * radius + 1) as f32;
    let line = |start: usize, step: usize, count: usize, from: &[[f32; 3]], to: &mut [[f32; 3]]| {
        let get = |i: isize| if i >= 0 && (i as usize) < count { from[start + i as usize * step] } else { [0.0; 3] };
        let mut sum = [0.0; 3];
        for i in 0..=radius as isize {
            let value = get(i);
            sum = std::array::from_fn(|c| sum[c] + value[c]);
        }
        for i in 0..count {
            to[start + i * step] = sum.map(|v| v * share);
            let (next, last) = (get((i + radius + 1) as isize), get(i as isize - radius as isize));
            sum = std::array::from_fn(|c| sum[c] + next[c] - last[c]);
        }
    };
    for y in 0..rows {
        line(y * cols, 1, cols, field, space);
    }
    for x in 0..cols {
        line(x, cols, rows, space, field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_goes_out_from_its_cell() {
        let mut light = Light::default();
        light.clear(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0)));
        light.add(pos2(200.0, 200.0), 8.0, Color32::RED, 10.0);
        light.spread();
        let red = |x: f32| light.at(pos2(x, 200.0))[0];
        assert!(red(200.0) > red(220.0) && red(220.0) > red(260.0) && red(260.0) > 0.0);
        assert!(red(390.0) < 0.001 && light.at(pos2(200.0, 200.0))[2] == 0.0);
    }
}
