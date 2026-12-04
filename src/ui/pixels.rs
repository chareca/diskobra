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

/// The size of the cells of the background. They start at the corner of the window.
pub fn wave_pitch(pixels_per_point: f32) -> f32 {
    (4.0 * pixels_per_point).round() / pixels_per_point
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

    /// A grid on the grid of the background: each cell covers complete cells of it.
    pub fn on_wave(rect: Rect, pitch: f32, pixels_per_point: f32) -> Self {
        let wave = wave_pitch(pixels_per_point);
        let pitch = (pitch / wave).round().max(1.0) * wave;
        let (cols, rows) = ((rect.width() / pitch) as usize, (rect.height() / pitch) as usize);
        let rest = rect.size() - vec2(cols as f32, rows as f32) * pitch;
        let origin = ((rect.min + rest / 2.0).to_vec2() / wave).round() * wave;
        Self { origin: origin.to_pos2(), pitch, px: 1.0 / pixels_per_point, cols, rows }
    }

    /// Adds one cell of the cobra. Hot cells have no gap between them.
    pub fn cell(&self, mesh: &mut Mesh, at: (usize, usize), heat: f32, color: Color32) {
        let gap = if heat > 0.9 { 0.0 } else { (self.pitch * (0.2 - 0.14 * heat)).max(self.px) };
        self.square(mesh, at, gap, 1.0, color);
    }

    /// A cell of an item.
    pub fn color_cell(&self, mesh: &mut Mesh, at: (usize, usize), size: f32, color: Color32) {
        self.square(mesh, at, (self.pitch * 0.1).max(self.px), size, color);
    }

    /// The place below a cell, so that the background is not visible between the cells. It has a weak light.
    pub fn clear_cell(&self, mesh: &mut Mesh, at: (usize, usize), color: Color32) {
        self.square(mesh, at, 0.0, 1.0, color.lerp_to_gamma(BLACK, 0.7));
    }

    /// The place of a point of a curve on the screen.
    pub fn place(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.pitch
    }

    /// An area of the screen in cells.
    pub fn area(&self, rect: Rect) -> Rect {
        Rect::from_min_max(
            ((rect.min - self.origin) / self.pitch).to_pos2(),
            ((rect.max - self.origin) / self.pitch).to_pos2(),
        )
    }

    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    fn square(&self, mesh: &mut Mesh, (x, y): (usize, usize), gap: f32, size: f32, color: Color32) {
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
#[derive(Clone, Copy)]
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
    /// The distance from the center line, and the half width of the body there.
    pub side: f32,
    pub half: f32,
}

impl Cell {
    /// How deep the cell is in the body: 0 at the border and 3 in the core.
    pub fn depth(&self) -> usize {
        match self.half - self.side {
            inside if inside < 0.6 => 0,
            inside if inside < 1.3 => 1,
            _ if self.side < self.half * 0.34 && self.half > 3.0 => 3,
            _ => 2,
        }
    }
}

/// The cells of a body that follows the curve, from the head to the tail.
pub fn trace(cols: usize, rows: usize, curve: impl Iterator<Item = Point>) -> Vec<Cell> {
    let mut best = vec![(f32::MAX, 0.0, 1.0); cols * rows];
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
                    *slot = (distance, p.way, p.half);
                }
            }
        }
    }
    let mut cells: Vec<Cell> = best
        .iter()
        .enumerate()
        .filter(|(_, b)| b.0 < 0.0)
        .map(|(i, &(distance, way, half))| Cell { at: (i % cols, i / cols), way, side: distance + half, half })
        .collect();
    cells.sort_by(|a, b| a.way.total_cmp(&b.way));
    cells
}

/// The head is a little larger than the body.
fn head(way: f32) -> f32 {
    1.0 + 0.36 * (-(way / 0.022).powi(2)).exp()
}

/// A round spiral from the center to the edge of the area.
pub fn spiral(area: Rect) -> Vec<Point> {
    const TURNS: f32 = 2.35;
    let point = |u: f32| {
        let angle = (u * TURNS - 0.12) * TAU;
        (Vec2::angled(angle) * (0.13 + 0.87 * u.powf(1.1))).to_pos2()
    };
    let size = area.size().min_elem();
    let half = (size * 0.05).max(1.2);
    let bounds = Rect::from_points(&(0..=200).map(|i| point(i as f32 / 200.0)).collect::<Vec<_>>());
    let scale = ((size - 2.0 * half - 1.0) / bounds.size().max_elem()).max(1.0);
    let steps = (size * TURNS * 6.0).max(10.0) as usize;
    let mut length = 0.0;
    let mut last = None;
    let mut points: Vec<_> = (0..=steps)
        .map(|i| {
            let u = i as f32 / steps as f32;
            let at = (point(u) - bounds.center()) * scale + area.center().to_vec2();
            length += last.replace(at).map_or(0.0, |last: Vec2| (last - at).length());
            // The tail becomes thin.
            let half = half * (1.0 - ((u - 0.6) / 0.4).max(0.0).powi(2) * 0.55);
            Point { x: at.x, y: at.y, half, way: length }
        })
        .collect();
    for p in &mut points {
        p.way /= length;
        p.half *= head(p.way);
    }
    points
}

/// The length of a curve in cells.
pub fn length(curve: &[Point]) -> f32 {
    curve.windows(2).map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y)).sum()
}

/// The spiral before its body is in place. The body comes from the left, below, and follows the curve to the center.
/// `left` is the rest of the way, from 1 to 0.
pub fn coil(curve: &[Point], left: f32) -> impl Iterator<Item = Point> {
    let (end, length) = (&curve[curve.len() - 1], length(curve));
    // At the start, the head and its hat are outside the display.
    let out = 1.0 + (end.x + 6.0 * curve[0].half) / length;
    curve.iter().map(move |body| {
        let way = body.way + left * out;
        let i = curve.partition_point(|p| p.way < way);
        match curve.get(i) {
            Some(at) => Point { x: at.x, y: at.y, half: body.half, way: body.way },
            None => Point { x: end.x - (way - 1.0) * length, y: end.y, half: body.half, way: body.way },
        }
    })
}

/// The fire snake of a scan. It swims to the right. `back` is how far it is behind its place, in parts of the width.
pub fn snake(cols: usize, rows: usize, phase: f32, back: f32) -> Vec<Point> {
    const LENGTH: f32 = 0.72;
    const WAVES: f32 = 8.2;
    let (w, h) = (cols as f32, rows as f32);
    let half = (w.min(h * 1.6) * 0.034).clamp(1.2, 2.9);
    let steps = (w * 3.5) as usize;
    // In a tall window the waves are not too steep.
    let swing = h.min(w * 0.62);
    // The body always follows the way of the head, also while the snake comes in.
    let phase = phase - back * WAVES / LENGTH;
    let point = |i| {
        let u = i as f32 / steps as f32;
        let phase = phase - u * WAVES;
        let y = h * 0.52 + swing * (0.21 * phase.sin() + 0.09 * (phase * 0.53 + 1.0).sin());
        Point { x: w * (0.7 - back - u * LENGTH), y, half: half * (1.0 - u * 0.5) * head(u * 0.45), way: u }
    };
    (0..=steps).map(point).collect()
}

/// The snake leaves through the right side. The head turns to a straight line, and the body follows its way.
/// `done` goes from 0 to 1, when the tail is out.
pub fn leave(snake: &[Point], cols: usize, done: f32) -> Vec<Point> {
    const STEP: f32 = 0.4;
    let head = snake[0];
    let body = length(snake);
    let out = body + (cols as f32 - head.x).max(0.0) + 2.0 * head.half;
    // The way of the head, from the tail of the snake, with the distance from the tail.
    let mut way = Vec::new();
    let mut add = |x: f32, y: f32| {
        let next = pos2(x, y);
        let distance = way.last().map_or(0.0, |&(last, d): &(Pos2, f32)| d + last.distance(next));
        way.push((next, distance));
    };
    snake.iter().rev().for_each(|p| add(p.x, p.y));
    let before = snake[snake.len().min(8) - 1];
    let angle = (head.y - before.y).atan2(head.x - before.x);
    let (mut x, mut y) = (head.x, head.y);
    let turn = cols as f32 * 0.05;
    for i in 1..(out / STEP) as usize + 3 {
        let angle = angle * (-(i as f32) * STEP / turn).exp();
        (x, y) = (x + angle.cos() * STEP, y + angle.sin() * STEP);
        add(x, y);
    }
    let mut behind = 0.0;
    let mut last = pos2(head.x, head.y);
    snake
        .iter()
        .map(|p| {
            behind += last.distance(pos2(p.x, p.y));
            last = pos2(p.x, p.y);
            let at = body - behind + out * done;
            let i = way.partition_point(|&(_, d)| d < at).min(way.len() - 1);
            Point { x: way[i].0.x, y: way[i].0.y, ..*p }
        })
        .collect()
}

/// The colors of the items: the hue goes around from amber to lime, so that the ribbon is harmonious. Light and strong
/// colors alternate, so that neighbors are different without the hue.
pub const PARTS: [Color32; 16] = [
    Color32::from_rgb(255, 196, 84),
    Color32::from_rgb(255, 66, 92),
    Color32::from_rgb(255, 168, 220),
    Color32::from_rgb(176, 62, 255),
    Color32::from_rgb(158, 190, 255),
    Color32::from_rgb(32, 112, 255),
    Color32::from_rgb(104, 238, 255),
    Color32::from_rgb(0, 160, 150),
    Color32::from_rgb(150, 255, 184),
    Color32::from_rgb(44, 168, 60),
    Color32::from_rgb(226, 255, 110),
    Color32::from_rgb(232, 112, 16),
    Color32::from_rgb(255, 220, 186),
    Color32::from_rgb(220, 40, 150),
    Color32::from_rgb(222, 200, 255),
    Color32::from_rgb(112, 84, 240),
];

/// A cell of a glowing tube. `depth` is 0 at the border and 3 in the core. The color is exact at 2.
pub fn neon(color: Color32, depth: usize) -> Color32 {
    match depth {
        0 => color.lerp_to_gamma(BLACK, 0.45),
        1 => color.lerp_to_gamma(BLACK, 0.16),
        2 => color,
        _ => color.lerp_to_gamma(Color32::WHITE, 0.3),
    }
}

/// The items that are too small for a color of their own.
pub const SMALL: Color32 = Color32::from_rgb(140, 134, 132);

/// The threshold of a cell for ordered dithering, between 0 and 1.
pub fn bayer(x: usize, y: usize) -> f32 {
    let mut value = 0;
    for bit in 0..3 {
        let (x, y) = (x >> bit & 1, y >> bit & 1);
        value |= ((x ^ y) << 1 | y) << (2 * (2 - bit));
    }
    (value as f32 + 0.5) / 64.0
}

/// The share of each weight in the cells. The result is the end of each part. Each part that is not empty gets at
/// least `least` cells, and the other parts keep their proportions.
pub fn split(weights: &[u64], cells: usize, least: usize) -> Vec<usize> {
    let used = weights.iter().filter(|&&w| w > 0).count();
    let least = least.min(cells / (2 * used).max(1)) as f64;
    let mut small = vec![false; weights.len()];
    let scale = loop {
        let sum = |which: bool| weights.iter().zip(&small).filter(move |(_, s)| **s == which);
        let free = cells as f64 - least * sum(true).count() as f64;
        let scale = free / sum(false).map(|(&w, _)| w as f64).sum::<f64>().max(1.0);
        let next: Vec<_> = weights.iter().map(|&w| w > 0 && w as f64 * scale < least).collect();
        let next: Vec<_> = next.iter().zip(&small).map(|(a, b)| a | b).collect();
        if next == small {
            break scale;
        }
        small = next;
    };
    let mut end = 0.0;
    weights
        .iter()
        .zip(&small)
        .map(|(&weight, &small)| {
            end += if small { least } else { weight as f64 * scale };
            end.round() as usize
        })
        .collect()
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
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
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

fn luminance(color: Color32) -> f32 {
    let channel = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// The contrast of WCAG.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbors_are_different_without_the_hue() {
        for pair in PARTS.windows(2) {
            assert!(contrast(pair[0], pair[1]) > 1.8, "{pair:?}: {}", contrast(pair[0], pair[1]));
        }
        for (i, &a) in PARTS.iter().enumerate() {
            assert!(contrast(a, BLACK) > 3.0, "{a:?}: {}", contrast(a, BLACK));
            for &b in &PARTS[i + 1..] {
                let distance: u32 = (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum();
                assert!(distance > 60, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn dithering_uses_each_threshold_once() {
        let mut values: Vec<_> = (0..64).map(|i| (bayer(i % 8, i / 8) * 64.0) as usize).collect();
        values.sort();
        assert_eq!(values, (0..64).collect::<Vec<_>>());
    }

    #[test]
    fn each_item_is_visible() {
        let ends = split(&[593_000_000_000, 18_000_000, 0, 1], 3000, 14);
        assert_eq!(ends, [2972, 2986, 2986, 3000]);
        // Without very small items, the proportions are exact.
        assert_eq!(split(&[50, 30, 20], 1000, 14), [500, 800, 1000]);
        // A small display does not have the space for the minimum.
        assert_eq!(split(&[100, 1, 1, 1], 40, 14), [25, 30, 35, 40]);
    }

    #[test]
    fn the_snake_swims_out() {
        for phase in [0.0, 0.8, 1.6, 2.4, 3.2, 4.0, 4.8, 5.6] {
            let snake = snake(100, 60, phase, 0.0);
            let start = leave(&snake, 100, 0.0);
            assert!(start.iter().zip(&snake).all(|(a, b)| (a.x - b.x).hypot(a.y - b.y) < 1.0));
            // The part of the body that is after the turn of the head is straight.
            let half = leave(&snake, 100, 0.5);
            let straight: Vec<_> = half.iter().filter(|p| p.x > snake[0].x + 22.0).map(|p| p.y).collect();
            let (low, high) = straight.iter().fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
            assert!(straight.len() > 5 && high - low < 1.0, "{phase}: {low} to {high}");
            assert!((0.0..60.0).contains(&low), "{phase}: {low}");
            // The rest of the body is on the old way.
            let on_way = |p: &&Point| snake.iter().any(|old| (old.x - p.x).hypot(old.y - p.y) < 1.0);
            assert!(half.iter().filter(|p| p.x < snake[0].x - 1.0).all(|p| on_way(&p)));
            assert!(leave(&snake, 100, 1.0).iter().all(|p| p.x - p.half > 99.0));
        }
    }
}
