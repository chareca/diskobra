//! The interface of Diskobra.

mod display;
mod hunt;
mod icons;
mod light;
pub mod pixels;
mod removal;
mod results;
mod selection;
mod settings;
pub mod skin;
mod sprites;
mod start;
mod task;
mod text;
mod theme;
mod wave;

use display::{Canvas, Motion, Snake, caption};
use eframe::egui::{self, *};
use engine::apps::App as InstalledApp;
use engine::i18n::t;
use engine::remote::Host;
use engine::remove::Removal;
use engine::volumes::Volume;
use engine::{Group, NodeId, Progress, Source, Tree};
use objc2_app_kit::NSWorkspace;
use results::{Results, View};
use settings::Settings;
pub use settings::request as open_settings;
use skin::Skin;
use start::Start;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::thread::JoinHandle;
use task::Task;
use wave::Wave;

/// The functions of the engine that the interface uses. The tests replace them.
#[derive(Clone)]
pub struct Engine {
    pub home: Option<PathBuf>,
    pub volumes: fn() -> Vec<Volume>,
    pub connect: fn(&Host) -> io::Result<Vec<Volume>>,
    pub scan: fn(&Source, &Progress) -> io::Result<Tree>,
    pub cleanup: fn(&Tree, Option<&Path>) -> Vec<Group>,
    pub largest: fn(&Tree, i64, usize) -> Vec<NodeId>,
    pub duplicates: fn(&Tree, &Progress) -> Vec<Vec<NodeId>>,
    pub apps: fn(&Tree, &Path) -> Vec<InstalledApp>,
    pub leftovers: fn(&Tree, &Path) -> Vec<Group>,
    pub removal: fn(&Source, &Path) -> Removal,
    pub remove: fn(&Source, &engine::Item, Removal) -> io::Result<()>,
    pub is_unchanged: fn(&Source, &engine::Item) -> bool,
    pub icon: icons::Load,
    /// The user asked macOS for less motion.
    pub reduce_motion: fn() -> bool,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            home: std::env::home_dir(),
            volumes: engine::volumes::list,
            connect: engine::remote::volumes,
            scan: Source::scan,
            cleanup: engine::cleanup::find,
            largest: engine::cleanup::largest,
            duplicates: engine::duplicates::find,
            apps: engine::apps::installed,
            leftovers: engine::apps::leftovers,
            removal: Source::removal,
            remove: Source::remove,
            is_unchanged: Source::is_unchanged,
            icon: engine::icon::load,
            reduce_motion: || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
        }
    }
}

/// The disk or the folder of a scan, with the name that the user sees.
#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub source: Source,
}

impl Target {
    pub fn folder(path: PathBuf) -> Self {
        let name = path.file_name().map_or_else(|| text::safe(&path), text::safe);
        Self { name, source: Source::Local(path) }
    }

    /// Records the end of a scan.
    fn log(&self, result: &str, reason: &str) {
        let place = match &self.source {
            Source::Local(path) => path.to_string_lossy().into_owned(),
            Source::Remote(host, path) => format!("{}:{}", host.as_str(), path.display()),
        };
        let (result, reason) = (result.to_owned(), reason.to_owned());
        let mut last = LOG.lock().unwrap_or_else(|e| e.into_inner());
        let previous = last.take();
        *last = Some(std::thread::spawn(move || {
            // The sequence of the events stays correct.
            previous.map(JoinHandle::join);
            engine::log::event("scan", &place, &result, &reason);
        }));
    }
}

/// The thread that writes the last event of a scan. A slow disk does not block the interface.
static LOG: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Waits until the log has all the events of the scans.
fn complete_log() {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).take().map(JoinHandle::join);
}

/// What a screen asks the app to do.
pub enum Action {
    Scan(Target, View),
    Back,
    /// The free space of the disk changed.
    Refresh,
}

enum Screen {
    Start,
    Scan { target: Target, view: View, task: Task<io::Result<Tree>>, snake: Snake },
    Results(Box<Results>),
}

pub struct App {
    engine: Engine,
    /// The user asked macOS for less motion.
    pub still: bool,
    /// The scale of the interface for the size of the window. `None`: the scale does not change.
    pub zoom: Option<f32>,
    last_input: f64,
    pub skin: Skin,
    settings: Settings,
    start: Start,
    wave: Wave,
    screen: Screen,
}

const HOSTS: &str = "ssh_hosts";
const APPEARANCE: &str = "appearance";
const IDLE_SECONDS: f64 = 10.0;

impl App {
    /// `path`: the folder that the app scans immediately.
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, path: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let hosts = cc.storage.and_then(|s| eframe::get_value(s, HOSTS)).unwrap_or_default();
        let skin = cc.storage.and_then(|s| eframe::get_value(s, APPEARANCE)).map_or_else(Skin::default, Skin::load);
        if skin.theme != ThemePreference::System {
            cc.egui_ctx.set_theme(skin.theme);
        }
        let mut app = Self {
            skin,
            settings: Settings::default(),
            start: Start::new(&cc.egui_ctx, &engine, hosts),
            still: (engine.reduce_motion)(),
            engine,
            zoom: None,
            last_input: 0.0,
            wave: Wave::default(),
            screen: Screen::Start,
        };
        if let Some(path) = path {
            app.act(&cc.egui_ctx, Action::Scan(Target::folder(path), View::Map));
        }
        app
    }

    /// For `tests/ui.rs`. The unit tests of the app do not use it.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn wave_level(&self) -> Option<f32> {
        self.wave.target()
    }

    fn act(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::Back => {
                self.start.refresh(ctx, &self.engine);
                self.screen = Screen::Start;
            }
            Action::Scan(target, view) => {
                self.start.error = None;
                let (scan, source) = (self.engine.scan, target.source.clone());
                let task = Task::start(ctx, move |progress| scan(&source, progress));
                self.screen = Screen::Scan { target, view, task, snake: Snake::new() };
            }
            Action::Refresh => {
                if let Screen::Results(results) = &self.screen {
                    self.start.refresh_disk(ctx, &self.engine, &results.target.source);
                }
            }
        }
    }

    fn motion(&mut self, ctx: &Context) -> Motion {
        let now = ctx.input(|i| i.time);
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.still = (self.engine.reduce_motion)();
        }
        let active = ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving());
        let away = ctx.input(|i| i.viewport().focused == Some(false) || i.viewport().visible() == Some(false));
        // While the user is away, the time of the animations stops.
        let dt = if away { 0.0 } else { ctx.input(|i| i.stable_dt.min(0.1)) };
        if active {
            self.last_input = now;
        }
        let left = IDLE_SECONDS - (now - self.last_input);
        let still = self.still || !self.skin.animations;
        let shimmer = match self.screen {
            _ if still || away => 0.0,
            Screen::Scan { .. } => 1.0,
            _ => left.clamp(0.0, 1.0) as f32,
        };
        Motion { still, now, dt, shimmer, away, skin: self.skin }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let motion = self.motion(ui.ctx());
        if let Some(old) = self.zoom {
            let factor = ui.ctx().zoom_factor();
            let new = zoom(ui.ctx().content_rect().size() * factor);
            if new != old {
                self.zoom = Some(new);
                // The user can also change the scale with Command and + or -.
                ui.ctx().set_zoom_factor(factor / old * new);
            }
        }
        drag_window(ui);
        self.start.poll();
        let disk = match &self.screen {
            Screen::Start => self.start.selected_disk(),
            Screen::Scan { target, .. } => self.start.disk_of(&target.source),
            Screen::Results(results) => self.start.disk_of(&results.target.source),
        };
        // The wave rises with the scan, up to the level of the disk.
        let scanned = if let Screen::Scan { snake, .. } = &self.screen { snake.done } else { 1.0 };
        self.wave.aim(disk.as_ref().map(|d| scanned * used(d) as f32 / d.total.max(1) as f32));
        let wave = &mut self.wave;
        let mut action = None;
        match &mut self.screen {
            Screen::Start => {
                let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
                action = match dropped {
                    Some(path) => Some(Action::Scan(Target::folder(path), View::Map)),
                    None => self.start.show(ui, &self.engine, motion, wave),
                };
            }
            Screen::Scan { target, view, task, snake } => {
                // A folder is only a part of the disk, so its size is not known.
                let whole = disk.filter(|d| root(&target.source) == d.path);
                let bytes = task.progress.bytes.load(Relaxed) as f32;
                snake.swim(motion, whole.map(|d| bytes / used(&d).max(1) as f32));
                if scan_screen(ui, target, &task.progress, snake, motion, wave) {
                    target.log("stopped", "The user stopped the scan.");
                    action = Some(Action::Back);
                } else if let Some(result) = task.poll() {
                    let denied = task.progress.denied.load(Relaxed);
                    let result = result
                        .unwrap_or_else(|| Err(io::Error::other("The scan stopped because of an internal error.")));
                    match &result {
                        Ok(_) => target.log("ok", &format!("{denied} items denied")),
                        Err(error) => target.log("error", &error.to_string()),
                    }
                    match result {
                        Ok(tree) => {
                            let results =
                                Results::new(&self.engine, target.clone(), tree, denied, *view, snake.clone());
                            self.screen = Screen::Results(Box::new(results));
                        }
                        Err(error) => {
                            let place = target.name.clone();
                            action = Some(Action::Back);
                            self.start.error = Some(
                                t("Could not scan {place}: {error}")
                                    .replace("{error}", &failure(&error))
                                    .replace("{place}", &place),
                            );
                        }
                    }
                    ui.ctx().request_repaint();
                }
            }
            Screen::Results(results) => action = results.show(ui, motion, wave),
        }
        if let Some(action) = action {
            self.act(ui.ctx(), action);
        }
        let all = ui.max_rect();
        let black = matches!(self.screen, Screen::Scan { .. }) || panes(all).1.top() > all.top();
        if settings::gear(ui, black, motion) {
            self.settings.open();
        }
        self.settings.show(ui.ctx(), &mut self.skin, &mut self.start, motion);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, HOSTS, &self.start.hosts);
        eframe::set_value(storage, APPEARANCE, &self.skin.save());
    }

    fn on_exit(&mut self) {
        complete_log();
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

/// The text of an error, for the user.
fn failure(error: &io::Error) -> String {
    // An error of the engine has its own text.
    let text = match error.kind() {
        _ if error.get_ref().is_some() => return text::safe(t(&error.to_string())),
        io::ErrorKind::NotFound => t("This item does not exist."),
        io::ErrorKind::NotADirectory => t("Select a folder, not a file."),
        io::ErrorKind::PermissionDenied => t("macOS does not permit access."),
        // The scan does not download files.
        io::ErrorKind::Deadlock => t("The content of this folder is only in the cloud. Open it in Finder first."),
        _ => t("The disk or the system reported an error. Make sure that the disk is connected, then try again."),
    };
    text.into()
}

/// The display is below the title bar, so the top of the window moves it.
fn drag_window(ui: &Ui) {
    let rect = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 28.0));
    let bar = ui.interact(rect, Id::unique("title bar"), Sense::CLICK | Sense::DRAG);
    if bar.double_clicked() {
        let zoomed = ui.input(|i| i.viewport().maximized == Some(true));
        ui.send_viewport_cmd(ViewportCommand::Maximized(!zoomed));
    } else if bar.drag_started_by(PointerButton::Primary) {
        ui.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

fn root(source: &Source) -> &Path {
    let (Source::Local(path) | Source::Remote(_, path)) = source;
    path
}

fn used(disk: &Volume) -> u64 {
    disk.total.saturating_sub(disk.free)
}

/// The scale of the interface. On a very large screen, all things become larger, not only the space between them.
pub fn zoom(window: Vec2) -> f32 {
    let large = (window.x / 1500.0).min(window.y / 900.0).max(1.0);
    ((1.0 + (large - 1.0) * 0.7) * 10.0).floor() / 10.0
}

/// Divides the window into the black display and the chrome: left and right, or top and bottom in a tall window.
fn panes(all: Rect) -> (Rect, Rect) {
    let (w, h) = (all.width(), all.height());
    if w >= 600.0 && w >= h * 1.08 {
        let chrome = (w * 0.45).clamp(320.0, 600.0).round();
        all.split_left_right_at_x(all.right() - chrome)
    } else {
        // A tall window has more space for the spiral.
        let share = 0.46 + 0.1 * ((h - 900.0) / 500.0).clamp(0.0, 1.0);
        all.split_top_bottom_at_y(all.top() + (h * share).round())
    }
}

/// The largest spiral. On a large display, only the wave fills the rest.
pub const MAX_SPIRAL: f32 = 780.0;
/// The widest list. The name and the size of an item must be near each other.
pub const MAX_LIST: f32 = 600.0;

/// The place of the spiral in the display, and the size of the cells of the large numbers. The spiral is in the
/// center, if it is not much larger above the number or next to it.
fn stage(display: Rect) -> (Rect, f32) {
    const TOP: f32 = 30.0;
    const SPACE: f32 = 18.0;
    let (w, h) = (display.width(), display.height());
    let pitch = (w.min(h) / 110.0).round().clamp(3.0, 7.0);
    // The text below the number, and the widest usual number.
    let text = vec2(34.0 * pitch + 80.0, 7.0 * pitch + 56.0);
    let (high, middle) = (h - TOP - SPACE, (TOP + h - SPACE) / 2.0);
    let places = [
        (high.min(w - 2.0 * text.x), pos2(w / 2.0, middle)),
        ((h - TOP - text.y).min(w - 2.0 * SPACE), pos2(w / 2.0, (TOP + h - text.y) / 2.0)),
        (high.min(w - text.x - SPACE), pos2((w + text.x - SPACE) / 2.0, middle)),
    ];
    let mut best = places[0];
    for place in places {
        if place.0.min(MAX_SPIRAL) > best.0.min(MAX_SPIRAL) * 1.2 {
            best = place;
        }
    }
    let size = best.0.clamp(40.0, MAX_SPIRAL);
    (Rect::from_center_size(display.min + best.1.to_vec2(), Vec2::splat(size)), pitch)
}

/// The chrome. `shift` moves only its picture, so the controls always work at their final place.
fn chrome<R>(ui: &mut Ui, side: Rect, shift: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let mut pane = ui.new_child(UiBuilder::new().id_salt("chrome").max_rect(side));
    let top = if side.top() > ui.max_rect().top() { 12.0 } else { 24.0 };
    pane.with_visual_transform(emath::TSTransform::from_translation(vec2(shift, 0.0)), |ui| {
        ui.set_clip_rect(side);
        ui.painter().rect_filled(side, 0, theme::palette(ui).back);
        let inner = side.shrink2(vec2(24.0, top));
        let column = Rect::from_center_size(inner.center(), vec2(inner.width().min(MAX_LIST), inner.height()));
        ui.scope_builder(UiBuilder::new().max_rect(column), content).inner
    })
    .inner
}

/// The first row of the chrome does not go below the gear.
fn beside_gear(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let gear = settings::gear_place(ui.ctx().content_rect());
    let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 30.0));
    let space = if row.y_range().intersects(gear.y_range()) { (row.right() - gear.left() + 8.0).max(0.0) } else { 0.0 };
    let width = row.width() - space;
    ui.allocate_ui_with_layout(vec2(width, 30.0), Layout::left_to_right(Align::Center).with_main_wrap(true), content);
}

/// True if the user cancels.
fn scan_screen(
    ui: &mut Ui,
    target: &Target,
    progress: &Progress,
    snake: &mut Snake,
    motion: Motion,
    wave: &mut Wave,
) -> bool {
    let all = ui.max_rect();
    wave.start(ui, all);
    snake.show(&mut Canvas { ui, motion, light: &mut wave.light }, snake_rect(all), 0.0);

    let bytes = progress.bytes.load(Relaxed);
    let files = text::count(progress.files.load(Relaxed));
    let (number, unit) = text::size_parts(bytes);
    let detail = t("{n} files in {place}").replace("{n}", &files).replace("{place}", &target.name);
    let mut pitch = stage(panes(all).0).1;
    if !motion.skin.snake && !motion.skin.files {
        // The numbers are the only thing that moves.
        pitch *= 2.0;
    }
    let text = caption(ui, all.with_max_x(all.right() - 140.0), pitch, DIGITS, &number, unit, &detail);
    motion.watch(ui.ctx());

    let mut corner = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(all.right() - 220.0, all.bottom() - 70.0), all.max - vec2(30.0, 24.0)))
            .layout(Layout::right_to_left(Align::Max)),
    );
    corner.ctx().accesskit_node_builder(corner.scope_id(), |node| {
        node.set_label(format!("{} {unit}, {detail}", number));
        node.set_live(egui::accesskit::Live::Polite);
    });
    let (stop, lamp) = display::lamp(&mut corner, t("Stop"));
    wave.paint(ui, all, vec![text.into(), lamp], 0.42, motion);
    stop.clicked() || (!has_dialog(ui) && ui.input(|i| i.key_pressed(Key::Escape)))
}

/// The keys of a dialog do not act on the screen behind it.
fn has_dialog(ui: &Ui) -> bool {
    ui.ctx().memory(|m| m.top_modal_layer().is_some())
}

/// The snake does not swim through the text below it.
fn snake_rect(all: Rect) -> Rect {
    all.with_max_y(all.bottom() - 110.0)
}

/// The color of the large numbers.
const DIGITS: Color32 = Color32::from_rgb(255, 240, 200);
/// The strength of the wave behind the ribbon.
const BEHIND: f32 = 0.22;
