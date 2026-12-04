//! The detective looks for files: its eye fires a ray at each file, and a bubble encloses the file.

use super::display::Canvas;
use super::pixels::{self, BLACK};
use super::skin::Skin;
use super::sprites::File;
use eframe::egui::*;

/// The steps of a shot, in seconds: the eye charges, and the ray flies. Then the bubble closes.
const CHARGE: f32 = 0.2;
const FLY: f32 = 0.18;
const HIT: f32 = CHARGE + FLY;

/// The distance between a point and the line from `from` to `to`.
pub fn distance(from: Pos2, to: Pos2, point: Pos2) -> f32 {
    let way = to - from;
    let t = ((point - from).dot(way) / way.length_sq()).clamp(0.0, 1.0);
    (from + way * t).distance(point)
}

#[derive(Clone)]
struct Shot {
    file: (u32, i64),
    start: f32,
}

#[derive(Clone, Default)]
pub struct Hunt {
    shots: Vec<Shot>,
    /// The time of the next shot.
    next: f32,
}

impl Hunt {
    /// Starts the next shot, if there is a file in front of the eye. `speed` is the speed of the snake, and `free` tells
    /// if the body is not between the eye and a point.
    pub fn aim(&mut self, files: &[File], rect: Rect, eye: Pos2, now: f32, speed: f32, free: impl Fn(Pos2) -> bool) {
        self.shots.retain(|shot| files.iter().any(|file| file.key == shot.file));
        if now < self.next || !rect.contains(eye) {
            return;
        }
        let fits = |file: &&File| {
            let way = file.center - eye;
            rect.shrink(file.radius * 0.6).contains(file.center)
                // Not through the hat, and not through a different file.
                && way.x > 0.25 * way.length()
                && files.iter().all(|f| f.key == file.key || distance(eye, file.center, f.center) > 0.5 * f.radius)
                && way.length() > 1.6 * file.radius
                && self.shots.iter().all(|shot| shot.file != file.key)
                && free(file.center)
        };
        // The file that leaves first.
        let Some(file) = files.iter().filter(fits).min_by(|a, b| a.center.x.total_cmp(&b.center.x)) else { return };
        self.shots.push(Shot { file: file.key, start: now });
        // The rhythm is natural: the pauses are not the same.
        let pause = 0.75 + 0.5 * pixels::bayer(file.key.1 as usize, file.key.0 as usize);
        // A faster rhythm would flash more than 3 times in one second.
        self.next = now + (pause * 0.66 / (1.0 + 0.45 * speed)).max(0.34);
    }

    /// How near the next ray is, from 0 to 1.
    pub fn charge(&self, now: f32) -> f32 {
        let charge = |shot: &Shot| Some((now - shot.start) / CHARGE).filter(|t| (0.0..1.0).contains(t));
        self.shots.iter().filter_map(charge).fold(0.0, f32::max)
    }

    /// The files and their bubbles. `all`: all the files are in bubbles.
    pub fn draw_files(&self, canvas: &mut Canvas, rect: Rect, files: &[File], now: f32, all: bool, alpha: f32) {
        let skin = canvas.motion.skin;
        let mut mesh = Mesh::default();
        for file in files {
            let start = self.shots.iter().find(|shot| shot.file == file.key).map(|shot| now - shot.start - HIT);
            let time = if all { Some(9.0) } else { start.filter(|&t| t > 0.0) };
            let near = file.key.0 == 2;
            let quiet = if near { 0.58 } else { 0.34 };
            let Some(time) = time else {
                file.draw(&mut mesh, quiet, alpha);
                continue;
            };
            let bright = if near { 1.0 } else { 0.72 };
            bubble(&mut mesh, file, time, bright * alpha, &skin);
            file.draw(&mut mesh, quiet + (bright - quiet) * (time * 5.0).min(1.0), alpha);
            let flash = 1.0 + 9.0 * (-time * 7.0).exp();
            canvas.light.add(file.center, file.radius, skin.ray(0.82), 0.1 * bright * flash * alpha);
        }
        canvas.ui.painter().with_clip_rect(rect).add(mesh);
    }

    /// The charge, the rays and the impacts, above the snake.
    pub fn draw_rays(&self, canvas: &mut Canvas, rect: Rect, files: &[File], eye: Pos2, now: f32) {
        let skin = canvas.motion.skin;
        let grid = pixels::wave_pitch(canvas.ui.pixels_per_point());
        let mut mesh = Mesh::default();
        let mut cell = |at: Pos2, heat: f32| {
            let min = (at.to_vec2() / grid).floor() * grid;
            mesh.add_colored_rect(Rect::from_min_size(min.to_pos2(), Vec2::splat(grid)), skin.ray(heat));
        };
        for shot in &self.shots {
            let Some(file) = files.iter().find(|file| file.key == shot.file) else { continue };
            let time = now - shot.start;
            if (0.0..CHARGE).contains(&time) {
                // The light goes into the eye.
                let t = time / CHARGE;
                for i in 0..7 {
                    let way = Vec2::angled(i as f32 * 0.9 + 0.4) * (1.0 - t) * 11.0 * grid;
                    cell(eye + way, 0.6 + 0.4 * t);
                }
                canvas.light.add(eye, 4.0 * grid, skin.ray(0.9), 2.5 * t * t);
            }
            let fly = (time - CHARGE) / FLY;
            let way = file.center - eye;
            let length = (way.length() - 0.5 * file.radius).max(grid);
            let way = way.normalized();
            // The ray is long, and its end is thin.
            let (tip, end) = (fly.powf(1.4).min(1.0) * length, ((fly - 0.55).max(0.0) * 1.3).min(1.0) * length);
            if fly > 0.0 && end < length {
                for i in (end / grid) as usize..=(tip / grid) as usize {
                    let at = eye + way * i as f32 * grid;
                    let behind = (tip - i as f32 * grid) / length;
                    let aside = way.rot90() * grid;
                    for (side, limit) in [(1.0, 0.75), (-1.0, 0.75), (2.0, 0.2), (-2.0, 0.2)] {
                        if pixels::bayer(i * 3, (side + 2.0) as usize) < limit - 0.7 * behind {
                            cell(at + aside * side, 0.68 - 0.25 * behind);
                        }
                    }
                    cell(at, 1.0 - 0.25 * behind);
                    canvas.light.add(at, 2.0 * grid, skin.ray(0.85), 1.5);
                }
            }
            let hit = time - HIT;
            if (0.0..0.5).contains(&hit) {
                let flash = (1.0 - hit / 0.16) * 5.0;
                for (x, y) in (-5..=5).flat_map(|x| (-5..=5).map(move |y| (x, y))) {
                    let distance = (x as f32).hypot(y as f32);
                    if distance < flash && pixels::bayer((x + 5) as usize, (y + 5) as usize) < 0.75 - distance / 9.0 {
                        cell(file.center + vec2(x as f32, y as f32) * grid, 1.0 - distance * 0.05);
                    }
                }
                for i in 0..11 {
                    let speed = 0.7 + 0.8 * pixels::bayer(i, shot.file.1 as usize);
                    let far = file.radius * (0.5 + speed * (1.0 - (-hit * 7.0).exp()));
                    let heat = 0.98 - 1.5 * hit;
                    if heat > 0.3 {
                        cell(
                            file.center + Vec2::angled(i as f32 * 0.571 + 0.2) * far + vec2(0.0, 90.0 * hit * hit),
                            heat,
                        );
                    }
                }
            }
        }
        canvas.ui.painter().with_clip_rect(rect).add(mesh);
    }
}

/// A bubble that closes with a small elastic movement. `time` is the time since the impact.
fn bubble(mesh: &mut Mesh, file: &File, time: f32, light: f32, skin: &Skin) {
    let spring = |phase: f32| 1.0 - (-6.0 * time).exp() * (16.0 * time + phase).cos();
    let radius = vec2(spring(0.0), spring(0.5)) * file.radius;
    let side = file.side;
    let cells = (file.radius * 1.5 / side) as i32;
    let color = skin.ray(0.84);
    for (x, y) in (-cells..=cells).flat_map(|x| (-cells..=cells).map(move |y| (x, y))) {
        let at = vec2(x as f32, y as f32) * side;
        let distance = (at / radius.max(Vec2::splat(side))).length();
        let ring = (distance - 1.0).abs() * radius.min_elem() < side * 0.62;
        let bayer = pixels::bayer((x + cells) as usize, (y + cells) as usize);
        // The light comes from above, at the left.
        let shine = (-(at.x + at.y) / (file.radius * 1.42)).clamp(-1.0, 1.0);
        let power = match () {
            _ if ring => 0.5 + 0.4 * shine,
            _ if (0.72..0.84).contains(&distance) && shine > 0.6 => 0.75,
            _ if distance < 1.0 && bayer < 0.1 => 0.22,
            _ => continue,
        };
        let min = file.center + at - Vec2::splat(side / 2.0);
        let color = BLACK.lerp_to_gamma(color, power * light);
        mesh.add_colored_rect(Rect::from_min_size(min, Vec2::splat(side)), color);
    }
}

#[cfg(test)]
mod tests {
    use super::super::sprites;
    use super::*;

    #[test]
    fn most_files_are_in_bubbles_and_each_one_gets_one_shot() {
        for size in [vec2(720.0, 765.0), vec2(1180.0, 650.0), vec2(1970.0, 970.0)] {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), size);
            let mut hunt = Hunt::default();
            let (mut now, mut behind, mut found) = (0.0_f32, 0, 0);
            let mut starts = 0;
            while now < 20.0 {
                let eye = pos2(0.72 * size.x, size.y * (0.5 + 0.25 * (now * 3.0).sin()));
                let files = sprites::files(rect, now * 250.0, 48.0, 0.5);
                let before = hunt.shots.len();
                hunt.aim(&files, rect, eye, now, 4.0, |_| true);
                starts += usize::from(hunt.shots.len() > before);
                if now > 8.0 {
                    let old: Vec<_> = files.iter().filter(|f| (0.0..eye.x).contains(&f.center.x)).collect();
                    behind += old.len();
                    found += old.iter().filter(|f| hunt.shots.iter().any(|s| s.file == f.key)).count();
                }
                let mut keys: Vec<_> = hunt.shots.iter().map(|s| s.file).collect();
                keys.sort();
                keys.dedup();
                assert_eq!(keys.len(), hunt.shots.len());
                now += 1.0 / 60.0;
            }
            assert!(found * 10 > behind * 6, "{size}: {found} of {behind}");
            assert!((20..60).contains(&starts), "{size}: {starts} shots in 20 s");
        }
    }
}
