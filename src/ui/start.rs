//! The first screen: the user selects what to scan.

use super::display::{Motion, caption};
use super::task::Lazy;
use super::wave::Wave;
use super::{Action, DIGITS, Engine, Target, Task, View, failure, root, text, theme, used};
use eframe::egui::*;
use engine::Source;
use engine::i18n::t;
use engine::remote::Host;
use engine::volumes::{Kind, Volume};
use std::io;
use std::path::{Path, PathBuf};

type Connection = (Host, Task<io::Result<Vec<Volume>>>);

pub struct Start {
    local: Lazy<Vec<Volume>>,
    /// The last volumes, also while the app reads them again.
    known: Vec<Volume>,
    remote: Vec<(Host, Vec<Volume>)>,
    /// The connection that the user started.
    connecting: Option<Connection>,
    /// Reads the free space of an SSH host again. It changes only the volumes.
    refreshing: Option<Connection>,
    selected: Option<Source>,
    folder: String,
    folder_error: Option<String>,
    address: String,
    host_error: Option<String>,
    pub hosts: Vec<String>,
    home: Option<PathBuf>,
    /// The height of the controls in the last frame.
    height: f32,
    pub error: Option<String>,
}

impl Start {
    pub fn new(ctx: &Context, engine: &Engine, hosts: Vec<String>) -> Self {
        let mut start = Self {
            local: Lazy::Idle,
            known: Vec::new(),
            remote: Vec::new(),
            connecting: None,
            refreshing: None,
            selected: None,
            folder: String::new(),
            folder_error: None,
            address: String::new(),
            host_error: None,
            hosts,
            home: engine.home.clone(),
            height: 0.0,
            error: None,
        };
        start.refresh(ctx, engine);
        start
    }

    /// Reads the volumes on a thread, because a network share can be slow.
    pub fn refresh(&mut self, ctx: &Context, engine: &Engine) {
        let volumes = engine.volumes;
        self.local = Lazy::Loading(Task::start(ctx, move |_| volumes()));
    }

    fn disks(&self) -> Vec<(Target, Volume)> {
        let local = self
            .known
            .iter()
            .map(|v| (Target { name: text::safe(&v.name), source: Source::Local(v.path.clone()) }, v.clone()));
        let remote = self.remote.iter().flat_map(|(host, volumes)| {
            volumes.iter().map(move |v| {
                let name = t("{disk} on {host}")
                    .replace("{host}", &text::safe(host.as_str()))
                    .replace("{disk}", &text::safe(&v.name));
                (Target { name, source: Source::Remote(host.clone(), v.path.clone()) }, v.clone())
            })
        });
        local.chain(remote).collect()
    }

    pub fn poll(&mut self) {
        if self.local.poll()
            && let Some(volumes) = self.local.ready()
        {
            self.known = volumes.clone();
        }
        self.poll_connection();
        if let Some((host, result)) = finished(&mut self.refreshing)
            && let Some(Ok(volumes)) = result
            && let Some(known) = self.remote.iter_mut().find(|(h, _)| *h == host)
        {
            known.1 = volumes;
        }
    }

    /// The place of the selected disk. The startup disk is the first one.
    fn selected(&self, disks: &[(Target, Volume)]) -> usize {
        disks.iter().position(|(target, _)| Some(&target.source) == self.selected.as_ref()).unwrap_or(0)
    }

    pub fn selected_disk(&self) -> Option<Volume> {
        let mut disks = self.disks();
        let selected = self.selected(&disks);
        (selected < disks.len()).then(|| disks.swap_remove(selected).1)
    }

    /// The disk that contains the source.
    pub fn disk_of(&self, source: &Source) -> Option<Volume> {
        let volumes = match source {
            Source::Local(_) => &self.known,
            Source::Remote(host, _) => &self.remote.iter().find(|(h, _)| h == host)?.1,
        };
        let around = volumes.iter().filter(|v| root(source).starts_with(&v.path));
        around.max_by_key(|v| v.path.as_os_str().len()).cloned()
    }

    /// Reads the free space again.
    pub fn refresh_disk(&mut self, ctx: &Context, engine: &Engine, source: &Source) {
        match source {
            Source::Local(_) => self.refresh(ctx, engine),
            Source::Remote(host, _) => self.refreshing = Some(connection(ctx, engine, host.clone())),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, motion: Motion, wave: &mut Wave) -> Option<Action> {
        let disks = self.disks();
        let selected = self.selected(&disks);
        let (display, side) = super::panes(ui.max_rect());
        wave.start(ui, display);
        let mut texts = Vec::new();
        if let Some((target, disk)) = disks.get(selected) {
            let (number, unit) = text::size_parts(disk.free);
            let unit = t("{unit} free").replace("{unit}", unit);
            let detail = t("{used} of {total} used on {disk}")
                .replace("{used}", &text::size(used(disk)))
                .replace("{total}", &text::size(disk.total))
                .replace("{disk}", &target.name);
            let pitch = (display.width().min(display.height()) / 70.0).round().clamp(5.0, 18.0);
            texts.push(caption(ui, display, pitch, DIGITS, &number, &unit, &detail).into());
        }
        wave.paint(ui, display, texts, 1.0, motion);
        let beside = side.top() == display.top();
        super::chrome(ui, side, 0.0, |ui| {
            if beside {
                // The list scrolls below the gear, not behind it.
                ui.add_space(24.0);
            }
            let height = ui.available_height() - if beside { 24.0 } else { 0.0 };
            let area = ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                // The content is in the middle of a large window.
                let space = ((height - self.height) / 2.0).max(0.0).round();
                ui.add_space(space);
                let top = ui.cursor().top();
                let action = self.disk_list(ui, &disks);
                ui.add_space(22.0);
                let action = self.places(ui, engine).or(action);
                let used = ui.cursor().top() - top;
                if (used - self.height).abs() > 1.0 {
                    self.height = used;
                    ui.ctx().request_repaint();
                }
                action
            });
            area.inner
        })
    }

    /// The disks, and the button that scans the selected one.
    fn disk_list(&mut self, ui: &mut Ui, disks: &[(Target, Volume)]) -> Option<Action> {
        let mut action = None;
        theme::wordmark(ui);
        ui.add_space(14.0);
        if let Some(error) = &self.error {
            ui.add(Label::new(RichText::new(error).color(theme::palette(ui).accent)).wrap());
            ui.add_space(6.0);
        }
        match &self.local {
            Lazy::Loading(_) if disks.is_empty() => {
                theme::weak(ui, t("Looking for disks…"));
            }
            Lazy::Failed | Lazy::Ready(_) if disks.is_empty() => {
                theme::weak(ui, t("No disks found. Enter the path of a folder below."));
            }
            _ => {}
        }
        let selected = self.selected(disks);
        for (i, (target, disk)) in disks.iter().enumerate() {
            if disk_row(ui, i == selected, target, disk) {
                self.selected = Some(target.source.clone());
            }
        }
        if let Some((target, _)) = disks.get(selected) {
            ui.add_space(6.0);
            if theme::primary(ui, true, &t("Scan {disk}").replace("{disk}", &target.name)).clicked() {
                action = Some(Action::Scan(target.clone(), View::Map));
            }
        }

        action
    }

    /// A folder, or a disk over SSH.
    fn places(&mut self, ui: &mut Ui, engine: &Engine) -> Option<Action> {
        let mut action = None;
        let go = field(ui, t("Folder"), t("Drop it here, or enter a path"), &mut self.folder, t("Scan folder"), true);
        if go {
            let path = match (self.folder.strip_prefix("~"), &engine.home) {
                (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
                    home.join(rest.trim_start_matches('/'))
                }
                _ => PathBuf::from(&self.folder),
            };
            if path.is_absolute() {
                self.folder_error = None;
                action = Some(Action::Scan(Target::folder(path), View::Map));
            } else {
                self.folder_error = Some(t("Enter a full path that starts with / or ~").into());
            }
        }
        problem(ui, &self.folder_error);

        ui.add_space(16.0);
        let idle = self.connecting.is_none();
        let label = if idle { t("Connect") } else { t("Connecting…") };
        let go = field(ui, t("Computer with SSH"), t("user@host or SSH alias"), &mut self.address, label, idle);
        let mut address = go.then(|| self.address.trim().to_owned());
        problem(ui, &self.host_error);
        if !self.hosts.is_empty() {
            let mut forget = None;
            for (i, host) in self.hosts.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(idle, |ui| {
                        if theme::link(ui, &text::safe(host)).clicked() {
                            address = Some(host.clone());
                        }
                    });
                    let name = t("Forget {host}").replace("{host}", &text::safe(host));
                    let button = theme::link(ui, "×");
                    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                    if button.on_hover_text(&name).clicked() {
                        forget = Some(i);
                    }
                });
            }
            if let Some(i) = forget {
                self.forget(i);
            }
        }
        theme::weak(ui, t("Diskobra uses your SSH keys. It does not ask for passwords."));
        if let Some(address) = address {
            self.connect(ui.ctx(), engine, &address);
        }
        action
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Removes a saved computer, with its disks and its connections.
    pub fn forget(&mut self, host: usize) {
        let name = self.hosts.remove(host);
        self.remote.retain(|(host, _)| host.as_str() != name);
        for task in [&mut self.connecting, &mut self.refreshing] {
            task.take_if(|(host, _)| host.as_str() == name);
        }
    }

    fn connect(&mut self, ctx: &Context, engine: &Engine, address: &str) {
        match Host::parse(address) {
            Ok(host) => {
                self.host_error = None;
                self.connecting = Some(connection(ctx, engine, host));
            }
            Err(error) => self.host_error = Some(text::safe(t(&error))),
        }
    }

    fn poll_connection(&mut self) {
        let Some((host, result)) = finished(&mut self.connecting) else { return };
        // This result is newer.
        self.refreshing.take_if(|(old, _)| *old == host);
        match result {
            Some(Ok(volumes)) if !volumes.is_empty() => {
                if !self.hosts.iter().any(|h| h == host.as_str()) {
                    self.hosts.push(host.as_str().into());
                }
                self.remote.retain(|(h, _)| *h != host);
                self.selected = Some(Source::Remote(host.clone(), volumes[0].path.clone()));
                self.remote.push((host, volumes));
                self.address.clear();
            }
            Some(Ok(_)) => self.host_error = Some(t("The computer has no disk that Diskobra can scan.").into()),
            Some(Err(error)) => self.host_error = Some(failure(&error)),
            None => self.host_error = Some(t("The connection stopped because of an internal error.").into()),
        }
    }
}

fn connection(ctx: &Context, engine: &Engine, host: Host) -> Connection {
    let (connect, target) = (engine.connect, host.clone());
    (host, Task::start(ctx, move |_| connect(&target)))
}

/// The result of a connection, when it is ready. `None` as the result: the thread had a panic.
fn finished(task: &mut Option<Connection>) -> Option<(Host, Option<io::Result<Vec<Volume>>>)> {
    let result = task.as_ref()?.1.poll()?;
    Some((task.take()?.0, result))
}

fn problem(ui: &mut Ui, error: &Option<String>) {
    if let Some(error) = error {
        let color = theme::palette(ui).accent;
        ui.add(Label::new(RichText::new(error).color(color).small()).wrap());
    }
}

/// A text field with its label above it and its button below it or next to it.
fn field(ui: &mut Ui, label: &str, hint: &str, value: &mut String, button: &str, enabled: bool) -> bool {
    let label = ui.label(label);
    let width = ui.available_width();
    // In a narrow window, the button is below the field.
    let narrow = width < 350.0;
    let layout = if narrow { Layout::top_down(Align::Min) } else { Layout::left_to_right(Align::Center) };
    let height = if narrow { 0.0 } else { 34.0 };
    ui.allocate_ui_with_layout(vec2(width, height), layout, |ui| {
        let width = if narrow { width - 18.0 } else { width - 130.0 };
        let edit = TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(Margin::symmetric(8, 6));
        let edit = ui.add(edit).labelled_by(label.id);
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let click = ui.add_enabled_ui(enabled, |ui| theme::button(ui, button).clicked()).inner;
        (click || enter) && enabled && !value.trim().is_empty()
    })
    .inner
}

fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Startup => t("Startup disk"),
        Kind::Internal => t("Internal disk"),
        Kind::External => t("External disk"),
        Kind::Network => t("Network disk"),
        Kind::Remote => t("Disk over SSH"),
    }
}

/// True if the user selects the disk.
fn disk_row(ui: &mut Ui, selected: bool, target: &Target, disk: &Volume) -> bool {
    let p = theme::palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    let free = t("{size} free").replace("{size}", &text::size(disk.free));
    let label = format!("{}, {}, {free}", target.name, kind(disk.kind));
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, &label));
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, 2, p.hover);
    }
    if selected {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), 0, p.primary);
    }
    let inner = rect.shrink2(vec2(16.0, 10.0));
    let free = theme::line(ui, &free, TextStyle::Small, p.weak, inner.width() / 2.0);
    let name = theme::line(ui, &target.name, TextStyle::Body, p.text, inner.width() - free.size().x - 12.0);
    let right = pos2(inner.right() - free.size().x, inner.top() + 1.0);
    ui.painter().galley(inner.min, name, p.text);
    ui.painter().galley(right, free, p.weak);
    let used = used(disk) as f32 / disk.total.max(1) as f32;
    theme::gauge(ui, Rect::from_min_max(pos2(inner.left(), inner.bottom() - 13.0), inner.max), used);
    theme::focus_ring(ui, &response);
    response.on_hover_text(format!("{} · {}", kind(disk.kind), text::safe(&disk.path))).clicked()
}
