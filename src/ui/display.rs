//! The moving parts of the display: the ribbon of the items, the fire snake and the large numbers.

use super::pixels::{self, BLACK, Cell, Leds, PARTS, Point, SMALL};
use super::theme;
use eframe::egui::*;
use std::time::Duration;

/// What the display does with the time.
#[derive(Clone, Copy)]
pub struct Motion {
    /// The user asked macOS for less motion.
    pub still: bool,
    pub now: f64,
    /// The time since the last frame.
    pub dt: f32,
    /// The strength of the slow movements: 0 when the user does nothing for some time.
    pub shimmer: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Lit,
    /// Small cells: the user selected this part.
    Selected,
    /// The app removes this part. `done` is the part that does not exist now. `now`: this part is in work.
    Removing {
        done: f32,
        now: bool,
    },
}

/// The length of the snake that eats the removed items, in cells.
const BODY: f32 = 22.0;
/// The length of the dots behind the snake.
const CRUMBS: f32 = 26.0;

#[derive(Default)]
pub struct Ribbon {
    weights: Vec<u64>,
    grid: (usize, usize),
    curve: Vec<Point>,
    length: f32,
    cells: Vec<Cell>,
    /// For each place of the grid: the way of its cell.
    places: Vec<Option<f32>>,
    /// The end of each part, from the head (0) to the tail (1).
    ends: Vec<f32>,
    born: Option<f64>,
    /// How far the snake went into each part, in cells.
    eaten: Vec<f32>,
    /// A removal is in progress.
    pub removing: bool,
    /// The snake did not eat all the removed parts.
    pub eating: bool,
}

impl Ribbon {
    /// Shows other sizes. `grow`: the ribbon uncoils from its head.
    pub fn set(&mut self, weights: Vec<u64>, grow: bool) {
        self.weights = weights;
        self.grid = (0, 0);
        self.eaten.clear();
        if grow {
            self.grow();
        }
    }

    /// The ribbon uncoils from its head again.
    pub fn grow(&mut self) {
        self.born = None;
    }

    /// The number of parts that have their own color.
    pub fn parts(&self) -> usize {
        self.ends.len()
    }

    /// The color of a part, the same in the list.
    pub fn color(&self, part: usize) -> Color32 {
        if part < self.ends.len() { PARTS[part] } else { SMALL }
    }

    fn layout(&mut self, leds: &Leds, margin: f32) {
        self.grid = (leds.cols, leds.rows);
        self.curve = pixels::spiral(leds.cols, leds.rows, margin);
        self.length = pixels::length(&self.curve);
        self.cells = pixels::trace(leds.cols, leds.rows, self.curve.iter().copied());
        self.places = vec![None; leds.cols * leds.rows];
        for cell in &self.cells {
            self.places[cell.at.1 * leds.cols + cell.at.0] = Some(cell.way);
        }
        let ends = pixels::split(&self.weights, self.cells.len(), 14);
        self.ends = ends.into_iter().map(|end| self.cells.get(end).map_or(2.0, |cell| cell.way)).collect();
    }

    /// Draws the ribbon. The result is the part below the pointer. The part after the last one has all the small items.
    /// `coil` is the way that the ribbon must still go to its place, from 1 to 0.
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        motion: Motion,
        hot: Option<usize>,
        coil: f32,
        look: impl Fn(usize) -> Look,
    ) -> Option<usize> {
        let pitch = (rect.width().min(rect.height()) / 74.0).clamp(4.0, 10.0);
        let leds = Leds::new(rect, pitch, ui.pixels_per_point());
        if self.grid != (leds.cols, leds.rows) {
            self.layout(&leds, 20.0 / pitch);
        }
        if self.weights.iter().all(|&w| w == 0) {
            return None;
        }

        let pointer =
            ui.input(|i| i.pointer.hover_pos()).filter(|&p| ui.rect_contains_pointer(rect) && rect.contains(p));
        let under = pointer
            .and_then(|p| leds.at(p))
            .and_then(|(x, y)| self.places[y * leds.cols + x])
            .map(|way| self.ends.partition_point(|&end| end <= way));
        let hot = under.or(hot).filter(|_| !self.removing);

        // The ribbon of a different folder uncoils from its head.
        let age = (motion.now - *self.born.get_or_insert(motion.now)) as f32 / 0.6;
        let grown = if motion.still || coil > 0.0 || age >= 1.0 { 2.0 } else { 1.0 - (1.0 - age).powi(3) };
        if coil > 0.0 {
            self.born = Some(motion.now - 1.0);
        }
        if !motion.still && (grown < 1.0 || coil > 0.0 || self.removing) {
            ui.ctx().request_repaint();
        } else if motion.shimmer > 0.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }

        let looks: Vec<_> = (0..self.ends.len()).map(look).collect();
        let snake = self.eat(&looks, motion);
        let moved;
        let cells = if coil > 0.0 {
            moved = pixels::trace(leds.cols, leds.rows, pixels::coil(&self.curve, coil));
            &moved
        } else {
            &self.cells
        };
        let (mut clear, mut mesh) = (Mesh::default(), Mesh::default());
        let (mut part, mut start) = (0, 0.0);
        for cell in cells.iter().take_while(|c| c.way <= grown) {
            while self.ends.get(part).is_some_and(|&end| cell.way >= end) {
                start = self.ends[part];
                part += 1;
            }
            let place = (cell.way - start) * self.length;
            if part > 0 && place < 1.0 {
                continue;
            }
            let heat = match snake {
                Some((eater, head)) if eater == part || eater == usize::MAX => {
                    let behind = if eater == part { head - place } else { head - cell.way * self.length };
                    (0.0..BODY).contains(&behind).then(|| 1.0 - 0.85 * behind / BODY)
                }
                _ => None,
            };
            if let Some(heat) = heat {
                leds.clear_cell(&mut clear, cell.at);
                leds.cell(&mut mesh, cell.at, if cell.edge { heat * 0.7 } else { heat }, 1.0);
                continue;
            }
            let mut size = 1.0;
            match looks.get(part) {
                Some(Look::Selected) => size = 0.5,
                Some(Look::Removing { .. }) => {
                    size = 0.5;
                    let behind = self.eaten.get(part).map_or(-1.0, |eaten| eaten - place);
                    if behind > 0.0 && pixels::bayer(cell.at.0, cell.at.1) > 0.6 * (1.0 - (behind - BODY) / CRUMBS) {
                        continue;
                    }
                }
                _ => {}
            }
            let mut color = self.color(part);
            if cell.edge && size == 1.0 {
                color = color.lerp_to_gamma(BLACK, 0.38);
            }
            if hot.is_some_and(|h| h != part) {
                color = color.lerp_to_gamma(BLACK, 0.62);
            } else if hot.is_none() && motion.shimmer > 0.0 {
                // A band of light travels to the head, in steps as on a LED panel.
                let step = (motion.now * 15.0).floor() as f32 / 15.0;
                let wave = ((cell.way * 3.0 + step * 0.2).fract() * std::f32::consts::PI).sin().powi(40);
                color = color.lerp_to_gamma(Color32::WHITE, wave * 0.35 * motion.shimmer);
            }
            leds.clear_cell(&mut clear, cell.at);
            leds.color_cell(&mut mesh, cell.at, size, color);
        }
        ui.painter().add(clear);
        ui.painter().add(mesh);
        under.filter(|_| coil == 0.0)
    }

    /// Moves the snake through the parts that the app removed, one after the other. The result is the part of the
    /// snake and its place there. `usize::MAX` is the full ribbon.
    fn eat(&mut self, looks: &[Look], motion: Motion) -> Option<(usize, f32)> {
        if !self.removing {
            return None;
        }
        let length = |part: usize| {
            let start = if part == 0 { 0.0 } else { self.ends[part - 1] };
            (self.ends[part].min(1.0) - start) * self.length
        };
        let goals: Vec<_> = looks
            .iter()
            .enumerate()
            .map(|(part, look)| match look {
                Look::Removing { done, .. } if *done >= 1.0 => length(part) + BODY + CRUMBS,
                Look::Removing { done, .. } => done * length(part),
                _ => 0.0,
            })
            .collect();
        self.eaten.resize(looks.len(), 0.0);
        let left: f32 = goals.iter().zip(&self.eaten).map(|(goal, eaten)| (goal - eaten).max(0.0)).sum();
        // If there is much to eat, the snake is faster, so that it does not delay the result.
        let mut step = if motion.still { f32::MAX } else { motion.dt * (110.0 + left * 1.6) };
        let mut snake = None;
        for (part, (goal, eaten)) in goals.iter().zip(&mut self.eaten).enumerate() {
            if *eaten < *goal && step > 0.0 {
                let bite = (goal - *eaten).min(step);
                *eaten += bite;
                step -= bite;
                snake = Some((part, *eaten));
            }
        }
        self.eating = goals.iter().zip(&self.eaten).any(|(goal, eaten)| goal - eaten > 1.0);
        if motion.still {
            return None;
        }
        // While an item is in work, the snake goes through it and back. It does not eat before the item is gone.
        let patrol = |length: f32| {
            let way = length + BODY;
            let place = (motion.now as f32 * 90.0) % (2.0 * way);
            if place < way { place } else { 2.0 * way - place }
        };
        let now = looks.iter().position(|look| matches!(look, Look::Removing { now: true, .. }));
        let hidden = !looks.iter().any(|look| matches!(look, Look::Removing { .. }));
        snake
            .or(now.map(|part| (part, self.eaten[part].max(patrol(length(part))))))
            .or(hidden.then(|| (usize::MAX, patrol(self.length))))
    }
}

/// A large number in cells, with its unit and one line of text below it. The result is the place of the text.
pub fn caption(ui: &Ui, display: Rect, pitch: f32, color: Color32, number: &str, unit: &str, text: &str) -> Rect {
    let corner = display.left_bottom() + vec2(28.0, -24.0);
    let width = display.width() - 56.0;
    let painter = ui.painter();
    let detail = theme::line(ui, text, TextStyle::Body, theme::ON_BLACK_WEAK, width);
    let (cells, columns) = pixels::lettering(number);
    let size = vec2(columns as f32, 7.0) * pitch;
    let top = corner.y - detail.size().y - 8.0 - size.y;
    let mut place = put(painter, pos2(corner.x, corner.y - detail.size().y), detail, theme::ON_BLACK_WEAK);
    let digits = Rect::from_min_size(pos2(corner.x, top), size);
    let leds = Leds::new(digits.expand(0.25), pitch, ui.pixels_per_point());
    let mut mesh = Mesh::default();
    for at in cells {
        leds.color_cell(&mut mesh, at, 1.0, color);
    }
    painter.add(mesh);
    let unit = theme::line(ui, unit, TextStyle::Body, theme::ON_BLACK, width - size.x - 8.0);
    place = place.union(digits);
    let at = pos2(digits.right() + 8.0, digits.bottom() + 1.0 - unit.size().y);
    place.union(put(painter, at, unit, theme::ON_BLACK))
}

fn put(painter: &Painter, at: Pos2, galley: std::sync::Arc<Galley>, color: Color32) -> Rect {
    let place = Rect::from_min_size(at, galley.size());
    painter.galley(at, galley, color);
    place
}

/// The fire snake of a scan.
#[derive(Clone, Copy)]
pub struct Snake {
    born: Option<f64>,
    phase: f32,
    speed: f32,
}

impl Snake {
    pub fn new() -> Self {
        Self { born: None, phase: 2.1, speed: 2.1 }
    }

    /// The snake swims faster near the end of the scan. `done` is the scanned part, if the app knows it.
    pub fn swim(&mut self, motion: Motion, done: Option<f32>) {
        let age = (motion.now - *self.born.get_or_insert(motion.now)) as f32;
        let done = done.unwrap_or(1.0 - (-age / 10.0).exp()).clamp(0.0, 1.0);
        let goal = 2.1 + 8.5 * done * done;
        self.speed += (goal - self.speed) * (1.0 - (-motion.dt * 2.0).exp());
        self.phase += motion.dt * self.speed;
    }

    /// `leave` is the time since the end of the scan, in seconds.
    pub fn show(&self, ui: &Ui, rect: Rect, motion: Motion, leave: f32) {
        let leds = Leds::new(rect, (rect.width() / 84.0).clamp(7.0, 14.0), ui.pixels_per_point());
        let (phase, shift) = if motion.still {
            (2.9, 0.0)
        } else {
            let age = self.born.map_or(0.0, |born| (motion.now - born) as f32 - leave);
            let enter = -0.9 * (1.0 - age / 0.45).clamp(0.0, 1.0).powi(3);
            (self.phase, enter + 14.0 * leave * leave)
        };
        let (mut clear, mut mesh) = (Mesh::default(), Mesh::default());
        for cell in pixels::trace(leds.cols, leds.rows, pixels::snake(leds.cols, leds.rows, phase, shift)) {
            let heat = 0.16 + 0.84 * (1.0 - cell.way).powf(1.4);
            leds.clear_cell(&mut clear, cell.at);
            leds.cell(&mut mesh, cell.at, if cell.edge { heat * 0.6 } else { heat }, 1.0);
        }
        ui.painter().add(clear);
        ui.painter().add(mesh);
        if !motion.still {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
}
