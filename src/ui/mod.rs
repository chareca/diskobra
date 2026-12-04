//! The interface of RonusDisk.

mod display;
pub mod pixels;
mod removal;
mod results;
mod selection;
mod start;
mod task;
mod text;
mod theme;

use display::Motion;
use eframe::egui::{self, *};
use results::{Results, View};
use ronus::apps::App as InstalledApp;
use ronus::i18n::t;
use ronus::remote::Host;
use ronus::remove::Removal;
use ronus::volumes::Volume;
use ronus::{Group, NodeId, Progress, Source, Tree};
use start::Start;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use task::Task;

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
    pub remove: fn(&Source, &Path, Removal) -> io::Result<()>,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            home: std::env::home_dir(),
            volumes: ronus::volumes::list,
            connect: ronus::remote::volumes,
            scan: Source::scan,
            cleanup: ronus::cleanup::find,
            largest: ronus::cleanup::largest,
            duplicates: ronus::duplicates::find,
            apps: ronus::apps::installed,
            leftovers: ronus::apps::leftovers,
            removal: Source::removal,
            remove: Source::remove,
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
}

/// What a screen asks the app to do.
pub enum Action {
    Scan(Target, View),
    Back,
}

enum Screen {
    Start,
    Scan { target: Target, view: View, task: Task<io::Result<Tree>> },
    Results(Box<Results>),
}

pub struct App {
    engine: Engine,
    /// The user asked macOS for less motion.
    pub still: bool,
    last_input: f64,
    start: Start,
    screen: Screen,
}

const HOSTS: &str = "ssh_hosts";
const IDLE_SECONDS: f64 = 10.0;

impl App {
    /// `path`: the folder that the app scans immediately.
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, path: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let hosts = cc.storage.and_then(|s| eframe::get_value(s, HOSTS)).unwrap_or_default();
        let mut app = Self {
            start: Start::new(&cc.egui_ctx, &engine, hosts),
            engine,
            still: false,
            last_input: 0.0,
            screen: Screen::Start,
        };
        if let Some(path) = path {
            app.act(&cc.egui_ctx, Action::Scan(Target::folder(path), View::Map));
        }
        app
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
                self.screen = Screen::Scan { target, view, task };
            }
        }
    }

    fn motion(&mut self, ctx: &Context) -> Motion {
        let (now, active, focused) =
            ctx.input(|i| (i.time, !i.events.is_empty() || i.pointer.is_moving(), i.viewport().focused != Some(false)));
        if active {
            self.last_input = now;
        }
        let left = IDLE_SECONDS - (now - self.last_input);
        let shimmer = if self.still || !focused { 0.0 } else { left.clamp(0.0, 1.0) as f32 };
        Motion { still: self.still, now, shimmer }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let motion = self.motion(ui.ctx());
        drag_window(ui);
        let mut action = None;
        match &mut self.screen {
            Screen::Start => {
                let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
                action = match dropped {
                    Some(path) => Some(Action::Scan(Target::folder(path), View::Map)),
                    None => self.start.show(ui, &self.engine, motion),
                };
            }
            Screen::Scan { target, view, task } => {
                if scan_screen(ui, target, &task.progress, motion) {
                    action = Some(Action::Back);
                } else if let Some(result) = task.poll() {
                    let denied = task.progress.denied.load(Relaxed);
                    let result = result
                        .unwrap_or_else(|| Err(io::Error::other("The scan stopped because of an internal error.")));
                    let place = match &target.source {
                        Source::Local(path) => path.to_string_lossy().into_owned(),
                        Source::Remote(host, path) => format!("{}:{}", host.as_str(), path.display()),
                    };
                    match &result {
                        Ok(_) => ronus::log::event("scan", &place, "ok", &format!("{denied} items denied")),
                        Err(error) => ronus::log::event("scan", &place, "error", &error.to_string()),
                    }
                    match result {
                        Ok(tree) => {
                            let results = Results::new(&self.engine, target.clone(), tree, denied, *view);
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
            Screen::Results(results) => action = results.show(ui, motion),
        }
        if let Some(action) = action {
            self.act(ui.ctx(), action);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, HOSTS, &self.start.hosts);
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
        io::ErrorKind::PermissionDenied => t("macOS does not permit access."),
        _ => return text::safe(t(&error.to_string())),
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

/// Divides the window into the black display and the chrome: left and right, or top and bottom if it is narrow.
fn panes(ui: &mut Ui) -> (Rect, Ui) {
    let all = ui.max_rect();
    let (display, side) = if all.width() >= 840.0 {
        all.split_left_right_at_x(all.left() + (all.width() * 0.54).round())
    } else {
        all.split_top_bottom_at_y(all.top() + (all.height() * 0.38).round())
    };
    ui.painter().rect_filled(display, 0, pixels::BLACK);
    ui.painter().rect_filled(side, 0, theme::palette(ui).back);
    let margin = vec2(24.0, if side.top() > all.top() { 12.0 } else { 24.0 });
    let mut chrome = ui.new_child(UiBuilder::new().id_salt("chrome").max_rect(side.shrink2(margin)));
    chrome.set_clip_rect(side);
    (display, chrome)
}

/// The place of the spiral in the display, above the caption.
fn ribbon_rect(display: Rect) -> Rect {
    let mut rect = display.shrink(20.0);
    rect.min.y += 12.0;
    rect.max.y -= 64.0;
    rect
}

/// True if the user cancels.
fn scan_screen(ui: &mut Ui, target: &Target, progress: &Progress, motion: Motion) -> bool {
    let all = ui.max_rect();
    ui.painter().rect_filled(all, 0, pixels::BLACK);
    let mut space = all;
    space.max.y -= 110.0;
    display::comet(ui, space, motion);

    let bytes = progress.bytes.load(Relaxed);
    let files = text::count(progress.files.load(Relaxed));
    let (number, unit) = text::size_parts(bytes);
    let detail = t("{n} files in {place}").replace("{n}", &files).replace("{place}", &target.name);
    let corner = all.left_bottom() + vec2(32.0, -30.0);
    display::caption(ui, corner, all.width() - 200.0, &number, unit, &detail);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));

    let mut corner = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(all.right() - 160.0, all.bottom() - 62.0), all.max - vec2(32.0, 26.0)))
            .layout(Layout::right_to_left(Align::Max)),
    );
    corner.set_style(ui.ctx().style_of(Theme::Dark));
    corner.ctx().accesskit_node_builder(corner.scope_id(), |node| {
        node.set_label(format!("{} {unit}, {detail}", number));
        node.set_live(egui::accesskit::Live::Polite);
    });
    theme::button(&mut corner, t("Stop")).clicked() || ui.input(|i| i.key_pressed(Key::Escape))
}
