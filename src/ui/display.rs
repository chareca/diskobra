//! The ribbon of a list of sizes, on the black display.

use super::pixels::{self, Cell, Leds};
use super::theme;
use eframe::egui::*;
use std::time::Duration;

/// What the display does with the time.
#[derive(Clone, Copy)]
pub struct Motion {
    /// The user asked macOS for less motion.
    pub still: bool,
    pub now: f64,
    /// The strength of the shimmer: 0 when the user does nothing for some time.
    pub shimmer: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Lit,
    /// Small cells: the user selected this part.
    Selected,
    /// The removal of this part, from 0 to 1.
    Cooling(f32),
    /// Free space.
    Off,
}

#[derive(Default)]
pub struct Ribbon {
    weights: Vec<u64>,
    grid: (usize, usize),
    cells: Vec<Cell>,
    /// For each place of the grid: the index of its cell.
    places: Vec<Option<u32>>,
    ends: Vec<usize>,
    born: Option<f64>,
}

/// The heat at a place of the ribbon, from the head (0) to the tail (1).
pub fn heat_at(way: f32) -> f32 {
    0.2 + 0.8 * (1.0 - way).powf(1.3)
}

impl Ribbon {
    /// Shows other sizes. `grow`: the ribbon uncoils from its head.
    pub fn set(&mut self, weights: Vec<u64>, grow: bool) {
        self.weights = weights;
        self.grid = (0, 0);
        if grow {
            self.born = None;
        }
    }

    /// The number of parts that have their own cells.
    pub fn parts(&self) -> usize {
        self.ends.len()
    }

    /// Draws the ribbon. The result is the part below the pointer. The part after the last one has all the small items.
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        motion: Motion,
        hot: Option<usize>,
        look: impl Fn(usize) -> Look,
    ) -> Option<usize> {
        let pitch = (rect.width().min(rect.height()) / 70.0).clamp(4.0, 10.0);
        let leds = Leds::new(rect, pitch, ui.pixels_per_point());
        if self.grid != (leds.cols, leds.rows) {
            self.grid = (leds.cols, leds.rows);
            self.cells = pixels::trace(leds.cols, leds.rows, pixels::spiral(leds.cols, leds.rows));
            self.places = vec![None; leds.cols * leds.rows];
            for (i, cell) in self.cells.iter().enumerate() {
                self.places[cell.at.1 * leds.cols + cell.at.0] = Some(i as u32);
            }
            self.ends = pixels::split(&self.weights, self.cells.len(), 5);
        }
        if self.weights.iter().all(|&w| w == 0) {
            return None;
        }

        let total = self.cells.len() as f32;
        let pointer =
            ui.input(|i| i.pointer.hover_pos()).filter(|&p| ui.rect_contains_pointer(rect) && rect.contains(p));
        let under = pointer
            .and_then(|p| leds.at(p))
            .and_then(|(x, y)| self.places[y * leds.cols + x])
            .map(|cell| self.ends.partition_point(|&end| end <= cell as usize));
        let hot = under.or(hot);

        // The ribbon uncoils from its head when it appears.
        let age = (motion.now - *self.born.get_or_insert(motion.now)) as f32 / 0.6;
        let grown = if motion.still || age >= 1.0 { 1.0 } else { 1.0 - (1.0 - age).powi(3) };
        let moves = grown < 1.0 || motion.shimmer > 0.0;
        if moves && !motion.still {
            ui.ctx().request_repaint_after(Duration::from_millis(if grown < 1.0 { 8 } else { 33 }));
        }

        let width = self.cells.len() / (leds.cols.min(leds.rows) * 4).max(1) + 1;
        let mut mesh = Mesh::default();
        mesh.reserve_triangles(self.cells.len() * 2);
        mesh.reserve_vertices(self.cells.len() * 4);
        let (mut part, mut start) = (0, 0);
        let mut current = look(0);
        for (i, cell) in self.cells.iter().enumerate() {
            while self.ends.get(part).is_some_and(|&end| i >= end) {
                start = self.ends[part];
                part += 1;
                current = if part < self.ends.len() { look(part) } else { Look::Lit };
            }
            let way = i as f32 / total;
            if way > grown {
                break;
            }
            let long = self.ends.get(part).is_some_and(|&end| end - start > width * 4);
            let mut heat = heat_at(way);
            if part > 0 && i - start < width && long {
                heat = 0.05;
            } else if cell.edge {
                heat *= 0.6;
            } else if part % 2 == 1 {
                heat *= 0.9;
            }
            let mut size = 1.0;
            match current {
                Look::Lit => {}
                Look::Selected => size = 0.45,
                Look::Cooling(k) => {
                    heat *= (1.0 - k).powi(2);
                    size = 0.45;
                }
                Look::Off => (heat, size) = (0.13, 0.4),
            }
            if hot.is_some_and(|h| h == part) {
                heat = 0.68 + heat * 0.32;
            } else if hot.is_none() && motion.shimmer > 0.0 && current != Look::Off {
                // A band of light travels to the head, in steps as on a LED panel.
                let step = (motion.now * 15.0).floor() as f32 / 15.0;
                let wave = ((cell.way * 4.0 + step * 0.22).fract() * std::f32::consts::PI).sin().powi(12);
                heat += wave * 0.16 * motion.shimmer;
            }
            if heat > 0.02 {
                let light = if hot.is_some_and(|h| h != part) { 0.42 } else { 1.0 };
                let color = pixels::heat_color(heat).lerp_to_gamma(pixels::BLACK, 1.0 - light);
                leds.colored_cell(&mut mesh, cell.at, heat, size, color);
            }
        }
        ui.painter().add(mesh);
        under
    }
}

/// A large number in cells, with its unit and one line of text below it.
pub fn caption(ui: &Ui, corner: Pos2, width: f32, number: &str, unit: &str, text: &str) {
    let painter = ui.painter();
    let detail = theme::line(ui, text, TextStyle::Body, theme::ON_BLACK_WEAK, width);
    let top = corner.y - detail.size().y - 8.0 - 28.0;
    painter.galley(pos2(corner.x, corner.y - detail.size().y), detail, theme::ON_BLACK_WEAK);
    let mut mesh = Mesh::default();
    let (cells, columns) = pixels::lettering(number);
    let leds = Leds::new(
        Rect::from_min_size(pos2(corner.x, top), vec2(columns as f32, 7.0) * 4.0 + Vec2::splat(0.5)),
        4.0,
        ui.pixels_per_point(),
    );
    for at in cells {
        leds.cell(&mut mesh, at, 0.9, 1.0);
    }
    painter.add(mesh);
    let unit = theme::line(ui, unit, TextStyle::Body, theme::ON_BLACK, width);
    painter.galley(pos2(corner.x + columns as f32 * 4.0 + 8.0, top + 29.0 - unit.size().y), unit, theme::ON_BLACK);
}

/// The comet of a running scan. Without motion, it stays in one place.
pub fn comet(ui: &Ui, rect: Rect, motion: Motion) {
    let leds = Leds::new(rect, (rect.width() / 84.0).clamp(7.0, 14.0), ui.pixels_per_point());
    let time = if motion.still { 1.4 } else { (motion.now * 30.0).floor() as f32 / 30.0 };
    let mut mesh = Mesh::default();
    for cell in pixels::trace(leds.cols, leds.rows, pixels::comet(leds.cols, leds.rows, time)) {
        let heat = 0.08 + 0.92 * (1.0 - cell.way).powf(1.4);
        leds.cell(&mut mesh, cell.at, if cell.edge { heat * 0.6 } else { heat }, 1.0);
    }
    ui.painter().add(mesh);
    if !motion.still {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}
