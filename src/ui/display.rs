//! The moving parts of the display: the ribbon of the items, the fire snake and the large numbers.

use super::hunt::{self, Hunt};
use super::light::Light;
use super::pixels::{self, BLACK, Cell, Leds, Point, SMALL};
use super::skin::Skin;
use super::sprites::{self, Head};
use super::{theme, wave};
use eframe::egui::*;
use std::ops::Range;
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
    /// A different app is active, or the window is not visible. Nothing moves.
    pub away: bool,
    pub skin: Skin,
}

impl Motion {
    /// True if changes must be immediate.
    pub fn jumps(&self) -> bool {
        self.still || self.away
    }

    /// Asks for the next frame of an animation. There are no frames for animations while the user is away.
    pub fn animate(&self, ctx: &Context, frames: u64) {
        if !self.jumps() {
            ctx.request_repaint_after(Duration::from_micros(1_000_000 / frames));
        }
    }

    /// Asks for the next frame of numbers that change.
    pub fn watch(&self, ctx: &Context) {
        ctx.request_repaint_after(Duration::from_millis(if self.away { 1000 } else { 100 }));
    }
}

/// The frames in one second of a fast animation, and of a slow one.
pub const FAST: u64 = 60;
pub const SLOW: u64 = 30;

/// Where the things of the display draw, and their light.
pub struct Canvas<'a> {
    pub ui: &'a Ui,
    pub motion: Motion,
    pub light: &'a mut Light,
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
    /// The colors of the parts.
    pub colors: [Color32; 16],
    /// The sizes of the parts with a color.
    weights: Vec<u64>,
    /// The size of all the other items together.
    rest: u64,
    /// The display and the place of the spiral.
    grid: Option<(Rect, Rect)>,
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
    pub fn set(&mut self, weights: Vec<u64>, rest: u64, grow: bool) {
        (self.weights, self.rest) = (weights, rest);
        self.grid = None;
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
        self.weights.len()
    }

    /// The color of a part, the same in the list.
    pub fn color(&self, part: usize) -> Color32 {
        if part < self.weights.len() { self.colors[part] } else { SMALL }
    }

    fn layout(&mut self, leds: &Leds, area: Rect) {
        self.curve = pixels::spiral(leds.area(area));
        self.length = pixels::length(&self.curve);
        self.cells = pixels::trace(leds.cols, leds.rows, self.curve.iter().copied());
        self.places = vec![None; leds.cols * leds.rows];
        for cell in &self.cells {
            self.places[cell.at.1 * leds.cols + cell.at.0] = Some(cell.way);
        }
        let mut weights = self.weights.clone();
        weights.push(self.rest);
        // Each part is at least a round bead.
        let mut ends = pixels::split(&weights, 1000, 22);
        ends.pop();
        self.ends = ends.into_iter().map(|end| if end == 1000 { 2.0 } else { end as f32 / 1000.0 }).collect();
    }

    /// Draws the ribbon in `area`. The result is the part below the pointer. The part after the last one has all the
    /// small items. `coil` is the way that the ribbon must still go to its place, from 1 to 0.
    pub fn show(
        &mut self,
        canvas: &mut Canvas,
        (display, area): (Rect, Rect),
        hot: Option<Range<usize>>,
        coil: f32,
        look: impl Fn(usize) -> Look,
    ) -> Option<usize> {
        let (ui, motion) = (canvas.ui, canvas.motion);
        let leds = Leds::on_wave(display, (area.width() / 84.0).clamp(4.0, 20.0), ui.pixels_per_point());
        if self.grid != Some((display, area)) {
            self.grid = Some((display, area));
            self.layout(&leds, area);
        }
        if self.weights.is_empty() {
            return None;
        }

        let pointer = ui.input(|i| i.pointer.hover_pos());
        let under = pointer
            .filter(|&p| ui.rect_contains_pointer(display) && display.contains(p))
            .and_then(|p| leds.at(p))
            .and_then(|(x, y)| self.places[y * leds.cols + x])
            .map(|way| self.ends.partition_point(|&end| end <= way));
        let hot = under.map(|part| part..part + 1).or(hot).filter(|_| !self.removing);

        // The ribbon of a different folder uncoils from its head.
        let age = (motion.now - *self.born.get_or_insert(motion.now)) as f32 / 0.9;
        let grown =
            if motion.jumps() || coil > 0.0 || age >= 1.0 { 2.0 } else { 0.04 + 0.96 * (1.0 - (1.0 - age).powi(3)) };
        if coil > 0.0 {
            self.born = Some(motion.now - 1.0);
        }
        if grown < 1.0 || coil > 0.0 || self.removing {
            motion.animate(ui.ctx(), FAST);
        } else if motion.shimmer > 0.0 {
            motion.animate(ui.ctx(), SLOW);
        }

        let looks: Vec<_> = (0..self.ends.len()).map(look).collect();
        let snake = self.eat(&looks, motion);
        let (curve, moved);
        let (curve, cells) = if coil > 0.0 {
            curve = pixels::coil(&self.curve, coil).collect::<Vec<_>>();
            moved = pixels::trace(leds.cols, leds.rows, curve.iter().copied());
            (&curve, &moved)
        } else {
            (&self.curve, &self.cells)
        };
        let (mut clear, mut mesh) = (Mesh::default(), Mesh::default());
        let (mut part, mut start) = (0, 0.0);
        for cell in cells.iter().take_while(|c| c.way <= grown) {
            while self.ends.get(part).is_some_and(|&end| cell.way >= end) {
                start = self.ends[part];
                part += 1;
            }
            let place = (cell.way - start) * self.length;
            let end = self.ends.get(part).copied().unwrap_or(2.0);
            if !in_capsule(cell, (part > 0).then_some(place), (end < 1.0).then_some((end - cell.way) * self.length)) {
                continue;
            }
            let depth = cell.depth();
            let center = leds.place(cell.at.0 as f32 + 0.5, cell.at.1 as f32 + 0.5);
            let heat = match snake {
                Some((eater, head)) if eater == part || eater == usize::MAX => {
                    let behind = if eater == part { head - place } else { head - cell.way * self.length };
                    (0.0..BODY).contains(&behind).then(|| 1.0 - 0.8 * behind / BODY)
                }
                _ => None,
            };
            if let Some(heat) = heat {
                let heat = heat * [0.62, 0.85, 1.0, 1.0][depth];
                let color = motion.skin.heat(heat);
                leds.clear_cell(&mut clear, cell.at, color);
                leds.cell(&mut mesh, cell.at, heat, color);
                canvas.light.add(center, leds.pitch(), color, 1.3);
                continue;
            }
            let mut size = 1.0;
            match looks.get(part) {
                // The head stays, so that the face is visible.
                Some(Look::Selected) if cell.way > 0.025 => size = 0.5,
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
            let dim = hot.as_ref().is_some_and(|hot| !hot.contains(&part));
            if dim {
                color = color.lerp_to_gamma(BLACK, 0.66);
            }
            let strength = if size < 1.0 { 0.25 } else { 0.8 };
            canvas.light.add(center, leds.pitch(), color, strength);
            if size == 1.0 {
                color = pixels::neon(color, depth);
            }
            if hot.is_none() && motion.shimmer > 0.0 {
                // A band of light travels to the head, in steps as on a LED panel.
                let step = (motion.now * 15.0).floor() as f32 / 15.0;
                let wave = ((cell.way * 2.0 + step * 0.13).fract() * std::f32::consts::PI).sin().powi(60);
                color = color.lerp_to_gamma(Color32::WHITE, wave * 0.16 * motion.shimmer);
            }
            leds.clear_cell(&mut clear, cell.at, if size == 1.0 { color } else { color.lerp_to_gamma(BLACK, 0.5) });
            leds.color_cell(&mut mesh, cell.at, size, color);
        }
        ui.painter().add(clear);
        ui.painter().add(mesh);

        // The detective is at the head, or it eats.
        let way = match snake {
            Some((usize::MAX, head)) => head / self.length,
            Some((part, head)) => {
                let start = if part == 0 { 0.0 } else { self.ends[part - 1] };
                (start + head / self.length).min(self.ends[part])
            }
            None => 0.0,
        };
        let i = curve.partition_point(|p| p.way < way.min(1.0)).min(curve.len() - 1);
        let other = if i == 0 { curve[6.min(curve.len() - 1)] } else { curve[i - 1] };
        let at = leds.place(curve[i].x, curve[i].y);
        let direction = (at - leds.place(other.x, other.y)).normalized();
        let size = curve[0].half * leds.pitch();
        let body = if snake.is_some() { motion.skin.heat(0.76) } else { self.color(0) };
        let near = near_head(&leds, cells, at, size);
        sprites::detective(ui, Head { at, size, way: direction, charge: 0.0, body }, &motion.skin, &near);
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
        let mut step = if motion.jumps() { f32::MAX } else { motion.dt * (110.0 + left * 1.6) };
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

/// True if the cell is in the round ends of its part. `start` and `end` are the distances to the ends, if they are round.
fn in_capsule(cell: &Cell, start: Option<f32>, end: Option<f32>) -> bool {
    let inside = |distance: f32| {
        // A small space between two parts.
        let distance = distance - 0.45;
        let round = cell.half * 0.85;
        distance > 0.0
            && (distance >= round || cell.side / cell.half <= (1.0 - (1.0 - distance / round).powi(2)).sqrt())
    };
    start.is_none_or(inside) && end.is_none_or(inside)
}

/// A button on the display. When the user points to it, or it has the focus, the cells of the wave behind it go on.
pub fn lamp(ui: &mut Ui, text: &str) -> (Response, wave::Quiet) {
    let galley = ui.painter().layout_no_wrap(text.into(), TextStyle::Button.resolve(ui.style()), Color32::PLACEHOLDER);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(32.0, 16.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let on = response.hovered() || response.has_focus();
    let lit = ui.ctx().animate_bool_with_time(response.id, on, 0.16);
    let edge = theme::ON_BLACK_WEAK.gamma_multiply(1.0 - lit);
    ui.painter().rect_stroke(rect, 2, Stroke::new(1.0, edge), StrokeKind::Inside);
    let color = theme::ON_BLACK.lerp_to_gamma(wave::ON_LIGHT, (lit * 2.0).min(1.0));
    let press = if response.is_pointer_button_down_on() { 1.0 } else { 0.0 };
    ui.painter().galley(rect.center() - galley.size() / 2.0 + vec2(0.0, press), galley, color);
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(3.0), 3, Stroke::new(2.0, Color32::WHITE), StrokeKind::Outside);
    }
    (response.on_hover_cursor(CursorIcon::PointingHand), wave::Quiet { rect, lit })
}

/// A large number in cells, with its unit and one line of text below it. The result is the place of the text.
pub fn caption(ui: &Ui, display: Rect, pitch: f32, color: Color32, number: &str, unit: &str, text: &str) -> Rect {
    // The cells have complete pixels.
    let pitch = (pitch * ui.pixels_per_point()).round() / ui.pixels_per_point();
    let narrow = display.width() < 330.0;
    let (margin, style) = if narrow { (15.0, TextStyle::Small) } else { (28.0, TextStyle::Body) };
    let corner = display.left_bottom() + vec2(margin, 4.0 - margin);
    let width = display.width() - 2.0 * margin;
    let painter = ui.painter();
    let detail = theme::line(ui, text, style, theme::ON_BLACK_WEAK, width);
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
#[derive(Clone)]
pub struct Snake {
    /// The time of the scan. It stops when the scan ends.
    age: f32,
    phase: f32,
    speed: f32,
    /// The distance that the files behind the snake moved.
    way: f32,
    /// The scanned part, from 0 to 1. It is an estimate if the app does not know the size.
    pub done: f32,
    hunt: Hunt,
}

/// The snake comes in slowly.
const ENTER: f32 = 2.6;

impl Snake {
    pub fn new() -> Self {
        Self { age: 0.0, phase: 2.1, speed: 0.4, way: 0.0, done: 0.0, hunt: Hunt::default() }
    }

    /// The snake swims faster near the end of the scan. `done` is the scanned part, if the app knows it.
    pub fn swim(&mut self, motion: Motion, done: Option<f32>) {
        self.age += motion.dt;
        self.done = done.unwrap_or(1.0 - (-self.age / 14.0).exp()).clamp(0.0, 1.0);
        let goal = 1.5 + 7.0 * self.done * self.done;
        self.speed += (goal - self.speed) * (1.0 - (-motion.dt * 0.9).exp());
        self.phase += motion.dt * self.speed;
        self.way += motion.dt * self.wind();
    }

    /// The speed of the files.
    fn wind(&self) -> f32 {
        (50.0 + self.speed * 46.0) * (self.age / ENTER).min(1.0)
    }

    /// How far the snake is behind its place, from 1 to 0.
    fn back(&self) -> f32 {
        let t = (self.age / ENTER).min(1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// The time that the snake needs to leave, in seconds. It is longer if the snake is still on its way in.
    pub fn exit_time(&self) -> f32 {
        0.6 + 0.6 * self.back()
    }

    /// `after` is the time since the end of the scan. Then the snake leaves.
    pub fn show(&mut self, canvas: &mut Canvas, rect: Rect, after: f32) {
        let (ui, motion) = (canvas.ui, canvas.motion);
        let leds = Leds::on_wave(rect, (rect.width() / 84.0).clamp(7.0, 14.0), ui.pixels_per_point());
        let mut curve = if motion.still {
            pixels::snake(leds.cols, leds.rows, 2.9, 0.0)
        } else {
            pixels::snake(leds.cols, leds.rows, self.phase, 0.95 * self.back())
        };
        let leave = (after / self.exit_time()).powf(1.9);
        if after > 0.0 {
            curve = pixels::leave(&curve, leds.cols, leave);
        }
        let place = |p: &Point| leds.place(p.x, p.y);
        let at = place(&curve[0]);
        let now = self.age + after;
        let mut head = Head {
            at,
            size: curve[0].half * leds.pitch(),
            way: (at - place(&curve[8])).normalized(),
            charge: self.hunt.charge(now),
            body: motion.skin.heat(0.76),
        };
        let eye = head.eye();
        let mut files = sprites::files(rect, self.way + after * self.wind(), head.size, 1.0 / ui.pixels_per_point());
        if !motion.skin.files {
            files.clear();
        }
        if after == 0.0 && !motion.still && motion.skin.snake {
            // The ray does not go through the body.
            let body: Vec<_> = curve.iter().filter(|p| p.way > 0.07).step_by(6).map(place).collect();
            let free = |to: Pos2| body.iter().all(|&p| hunt::distance(eye, to, p) > head.size * 0.9);
            self.hunt.aim(&files, rect, eye, now, self.speed, free);
            head.charge = self.hunt.charge(now);
        }
        let found = motion.still && motion.skin.snake;
        self.hunt.draw_files(canvas, rect, &files, now, found, (1.0 - leave).max(0.0));
        motion.animate(ui.ctx(), FAST);
        if !motion.skin.snake {
            return;
        }

        body(canvas, &leds, &curve, head);
        if !motion.still {
            self.hunt.draw_rays(canvas, rect, &files, eye, now);
        }
    }
}

/// Draws the cobra of a scan.
fn body(canvas: &mut Canvas, leds: &Leds, curve: &[Point], head: Head) {
    let skin = canvas.motion.skin;
    let (mut clear, mut mesh) = (Mesh::default(), Mesh::default());
    let cells = pixels::trace(leds.cols, leds.rows, curve.iter().copied());
    for cell in &cells {
        let heat = 0.42 + 0.58 * (1.0 - cell.way).powf(1.5);
        let heat = heat * [0.6, 0.85, 1.0, 1.0][cell.depth()];
        let color = skin.heat(heat);
        leds.clear_cell(&mut clear, cell.at, color);
        leds.cell(&mut mesh, cell.at, heat, color);
        let center = leds.place(cell.at.0 as f32 + 0.5, cell.at.1 as f32 + 0.5);
        canvas.light.add(center, leds.pitch(), color, 0.5 + 0.9 * heat);
    }
    canvas.ui.painter().add(clear);
    canvas.ui.painter().add(mesh);
    sprites::detective(canvas.ui, head, &skin, &near_head(leds, &cells, head.at, head.size));
}

/// The cells of the head on the screen.
fn near_head(leds: &Leds, cells: &[Cell], at: Pos2, size: f32) -> Vec<Rect> {
    let rect = |c: &Cell| Rect::from_min_size(leds.place(c.at.0 as f32, c.at.1 as f32), Vec2::splat(leds.pitch()));
    cells.iter().map(rect).filter(|r| r.center().distance(at) < 1.12 * size).collect()
}

/// The cobra in the settings.
pub fn preview(canvas: &mut Canvas, rect: Rect) {
    let leds = Leds::on_wave(rect, 8.0, canvas.ui.pixels_per_point());
    let (w, h) = (leds.cols as f32, leds.rows as f32);
    let steps = (w * 4.0) as usize;
    let curve: Vec<_> = (0..=steps)
        .map(|i| {
            let u = i as f32 / steps as f32;
            let y = h * (0.62 - 0.2 * (u * 7.0 + 0.4).cos());
            Point {
                x: w * (0.84 - 0.95 * u),
                y,
                half: 2.5 * (1.0 - 0.35 * u) + 0.7 * (-(u * 14.0).powi(2)).exp(),
                way: u,
            }
        })
        .collect();
    let at = leds.place(curve[0].x, curve[0].y);
    let body_color = canvas.motion.skin.heat(0.76);
    let head = Head { at, size: curve[0].half * leds.pitch(), way: Vec2::RIGHT, charge: 0.0, body: body_color };
    body(canvas, &leds, &curve, head);
}
