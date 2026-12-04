//! The icons of apps. The interface asks for them when a row is visible, and a thread loads them.

use super::task::Task;
use eframe::egui::*;
use engine::{NodeId, Tree};
use std::collections::HashMap;
use std::path::Path;

pub type Load = fn(&Path, usize) -> Option<Vec<u8>>;

/// The size in pixels is in the key, because a window can go to a different screen.
type Key = (NodeId, usize);

enum Icon {
    /// The app has no icon.
    Missing,
    Ready {
        texture: TextureHandle,
        since: f64,
        used: f64,
    },
}

/// The limit for the memory: approximately 5 MB.
const MAX_ICONS: usize = 256;
const FADE: f64 = 0.2;

pub struct Icons {
    load: Load,
    icons: HashMap<Key, Icon>,
    /// One icon at a time. The rows that are still visible ask again.
    loading: Option<(Key, Task<Option<Vec<u8>>>)>,
}

/// True for the bundle of an app.
pub fn is_app(tree: &Tree, node: NodeId) -> bool {
    tree.is_dir(node) && Path::new(tree.name(node)).extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
}

impl Icons {
    pub fn new(load: Load) -> Self {
        Self { load, icons: HashMap::new(), loading: None }
    }

    /// Draws the icon, if it is ready. It has the size of the place in complete pixels, so it stays sharp.
    pub fn paint(&mut self, ui: &Ui, tree: &Tree, node: NodeId, center: Pos2, size: f32, still: bool) {
        let scale = ui.pixels_per_point();
        let side = (size * scale).round() as usize;
        let (key, now) = ((node, side), ui.input(|i| i.time));
        self.poll(ui, now);
        match self.icons.get_mut(&key) {
            None if self.loading.is_none() => {
                let (load, path) = (self.load, tree.path(node));
                self.loading = Some((key, Task::start(ui.ctx(), move |_| load(&path, side))));
            }
            None | Some(Icon::Missing) => {}
            Some(Icon::Ready { texture, since, used }) => {
                *used = now;
                let alpha = if still { 1.0 } else { ((now - *since) / FADE).min(1.0) as f32 };
                if alpha < 1.0 {
                    ui.ctx().request_repaint();
                }
                let size = Vec2::splat(side as f32 / scale);
                let min = ((center - size / 2.0).to_vec2() * scale).round() / scale;
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let rect = Rect::from_min_size(min.to_pos2(), size);
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE.gamma_multiply(alpha));
            }
        }
    }

    fn poll(&mut self, ui: &Ui, now: f64) {
        let Some(result) = self.loading.as_ref().and_then(|(_, task)| task.poll()) else { return };
        let Some((key, _)) = self.loading.take() else { return };
        let side = key.1;
        let icon = match result.flatten().filter(|pixels| pixels.len() == side * side * 4) {
            None => Icon::Missing,
            Some(pixels) => {
                let image = ColorImage::from_rgba_premultiplied([side, side], &pixels);
                let texture = ui.ctx().load_texture("app icon", image, TextureOptions::LINEAR);
                Icon::Ready { texture, since: now, used: now }
            }
        };
        if self.icons.len() >= MAX_ICONS {
            let last_use = |icon: &Icon| if let Icon::Ready { used, .. } = icon { *used } else { f64::MIN };
            let oldest = self.icons.iter().min_by(|a, b| last_use(a.1).total_cmp(&last_use(b.1))).map(|(key, _)| *key);
            oldest.and_then(|key| self.icons.remove(&key));
        }
        self.icons.insert(key, icon);
        // The next visible row can ask now.
        ui.ctx().request_repaint();
    }
}
