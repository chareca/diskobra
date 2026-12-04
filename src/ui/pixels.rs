//! The black display: ribbons of square cells that glow from ember red to white.

use eframe::egui::{Color32, Mesh, Pos2, Rect, Vec2, pos2, vec2};
use std::f32::consts::TAU;

pub const BLACK: Color32 = Color32::from_rgb(0, 0, 0);

/// 0 is an ember, 1 is white-hot.
pub fn heat_color(heat: f32) -> Color32 {
    const STOPS: [(f32, [f32; 3]); 9] = [
        (0.00, [0.0, 0.0, 0.0]),
        (0.10, [44.0, 6.0, 8.0]),
        (0.30, [112.0, 16.0, 16.0]),
        (0.48, [182.0, 30.0, 22.0]),
        (0.62, [232.0, 52.0, 34.0]),
        (0.75, [238.0, 120.0, 48.0]),
        (0.86, [244.0, 182.0, 60.0]),
        (0.94, [252.0, 234.0, 78.0]),
        (1.00, [255.0, 255.0, 206.0]),
    ];
    let heat = heat.clamp(0.0, 1.0);
    let i = STOPS[1..STOPS.len() - 1].iter().take_while(|s| s.0 < heat).count();
    let ((a, from), (b, to)) = (STOPS[i], STOPS[i + 1]);
    let k = (heat - a) / (b - a);
    let [r, g, b] = std::array::from_fn(|c| (from[c] + (to[c] - from[c]) * k) as u8);
    Color32::from_rgb(r, g, b)
}

/// A grid of cells on the screen.
#[derive(Clone, Copy)]
pub struct Leds {
    origin: Pos2,
    pitch: f32,
    /// One physical pixel.
    px: f32,
    pub cols: usize,
    pub rows: usize,
}

impl Leds {
    pub fn new(rect: Rect, pitch: f32, pixels_per_point: f32) -> Self {
        let px = 1.0 / pixels_per_point;
        let snap = |v: f32| (v * pixels_per_point).round() * px;
        let pitch = snap(pitch).max(2.0 * px);
        let (cols, rows) = ((rect.width() / pitch) as usize, (rect.height() / pitch) as usize);
        let rest = rect.size() - vec2(cols as f32, rows as f32) * pitch;
        let origin = pos2(snap(rect.left() + rest.x / 2.0), snap(rect.top() + rest.y / 2.0));
        Self { origin, pitch, px, cols, rows }
    }

    /// Adds one cell. `size` is 1 for a full cell. Hot cells have no gap between them.
    pub fn cell(&self, mesh: &mut Mesh, at: (usize, usize), heat: f32, size: f32) {
        self.colored_cell(mesh, at, heat, size, heat_color(heat));
    }

    pub fn colored_cell(&self, mesh: &mut Mesh, (x, y): (usize, usize), heat: f32, size: f32, color: Color32) {
        let gap = if heat > 0.9 { 0.0 } else { (self.pitch * (0.2 - 0.14 * heat)).max(self.px) };
        let side = (((self.pitch - gap) * size) / self.px).round().max(1.0) * self.px;
        let inset = ((self.pitch - side) / 2.0 / self.px).floor() * self.px;
        let min = self.origin + vec2(x as f32, y as f32) * self.pitch + vec2(inset, inset);
        mesh.add_colored_rect(Rect::from_min_size(min, vec2(side, side)), color);
    }

    pub fn at(&self, pos: Pos2) -> Option<(usize, usize)> {
        let p = (pos - self.origin) / self.pitch;
        (p.x >= 0.0 && p.y >= 0.0 && p.x < self.cols as f32 && p.y < self.rows as f32)
            .then_some((p.x as usize, p.y as usize))
    }
}

/// One point of a curve: the position and the half width in cells, and the way from the head (0) to the tail (1).
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub half: f32,
    pub way: f32,
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub at: (usize, usize),
    pub way: f32,
    /// The cell is on the outline of the ribbon.
    pub edge: bool,
}

/// The cells of a ribbon that follows the curve, from the head to the tail.
pub fn trace(cols: usize, rows: usize, curve: impl Iterator<Item = Point>) -> Vec<Cell> {
    let mut best = vec![(f32::MAX, 0.0); cols * rows];
    for p in curve {
        let range = |center: f32, limit: usize| {
            let low = (center - p.half - 1.0).floor().max(0.0) as usize;
            low..((center + p.half + 2.0).max(0.0) as usize).min(limit)
        };
        for y in range(p.y, rows) {
            for x in range(p.x, cols) {
                let distance = (x as f32 + 0.5 - p.x).hypot(y as f32 + 0.5 - p.y) - p.half;
                let slot = &mut best[y * cols + x];
                if distance < slot.0 {
                    *slot = (distance, p.way);
                }
            }
        }
    }
    let mut cells: Vec<Cell> = best
        .iter()
        .enumerate()
        .filter(|(_, b)| b.0 < 0.0)
        .map(|(i, &(distance, way))| Cell { at: (i % cols, i / cols), way, edge: distance > -0.75 })
        .collect();
    cells.sort_by(|a, b| a.way.total_cmp(&b.way));
    cells
}

/// A spiral from the center to the edge of the grid.
pub fn spiral(cols: usize, rows: usize) -> impl Iterator<Item = Point> {
    const TURNS: f32 = 2.35;
    let point = |u: f32| {
        let angle = (u * TURNS - 0.12) * TAU;
        (Vec2::angled(angle) * (0.1 + 0.9 * u.powf(1.15))).to_pos2()
    };
    let (w, h) = (cols as f32, rows as f32);
    let half = (w.min(h) * 0.052).max(1.2);
    // The curve fills the grid, but it does not become too flat.
    let bounds = Rect::from_points(&(0..=200).map(|i| point(i as f32 / 200.0)).collect::<Vec<_>>());
    let scale = (vec2(w, h) - Vec2::splat(2.0 * half + 1.0)) / bounds.size();
    let scale = scale.min(Vec2::splat(scale.min_elem() * 1.3));
    let steps = (w.min(h) * TURNS * 6.0) as usize;
    (0..=steps).map(move |i| {
        let u = i as f32 / steps as f32;
        let at = (point(u) - bounds.center()) * scale + vec2(w, h) / 2.0;
        // The tail becomes thin.
        let half = half * (1.0 - ((u - 0.72) / 0.28).max(0.0).powi(2) * 0.72);
        Point { x: at.x, y: at.y, half, way: u }
    })
}

/// The comet of a scan: a ribbon that swims to the right.
pub fn comet(cols: usize, rows: usize, time: f32) -> impl Iterator<Item = Point> {
    let (w, h) = (cols as f32, rows as f32);
    let length = w * 1.15;
    let half = (w.min(h * 1.6) * 0.031).max(1.2);
    let steps = (length * 3.0) as usize;
    (0..=steps).map(move |i| {
        let u = i as f32 / steps as f32;
        let x = w * 0.8 - u * w * 0.72;
        let phase = time * 2.1 - u * 8.2;
        let y = h * (0.5 + 0.23 * phase.sin() + 0.1 * (phase * 0.53 + 1.0).sin());
        Point { x, y, half: half * (1.0 - u * 0.45), way: u }
    })
}

/// The share of each weight in the cells, largest first. The result is the end of each part.
///
/// Parts that are too small for `least` cells are not in the result: the rest of the ribbon shows them together.
pub fn split(weights: &[u64], cells: usize, least: usize) -> Vec<usize> {
    let total = weights.iter().map(|&w| w as f64).sum::<f64>().max(1.0);
    let mut sum = 0.0;
    let mut ends: Vec<usize> = Vec::new();
    for &weight in weights {
        sum += weight as f64;
        let end = (sum / total * cells as f64).round() as usize;
        if end - ends.last().copied().unwrap_or(0) < least {
            break;
        }
        ends.push(end);
    }
    ends
}

/// A digit, a point or a letter of the product name, 5 × 7 cells. Each number is one row.
fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 0, 1],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'N' => [17, 17, 25, 21, 19, 17, 17],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'I' => [7, 2, 2, 2, 2, 2, 7],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        _ => [0; 7],
    }
}

/// The lit cells of a text, and its width in cells.
pub fn lettering(text: &str) -> (Vec<(usize, usize)>, usize) {
    let mut cells = Vec::new();
    let mut left = 0;
    for c in text.chars() {
        let width = match c {
            '.' => 1,
            'I' => 3,
            _ => 5,
        };
        for (y, row) in glyph(c).iter().enumerate() {
            cells.extend((0..width).filter(|x| row >> (width - 1 - x) & 1 == 1).map(|x| (left + x, y)));
        }
        left += width + 1;
    }
    (cells, left.saturating_sub(1))
}
