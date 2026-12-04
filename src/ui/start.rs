//! The first screen: the user selects what to scan.

use super::display::{Look, Motion, Ribbon, caption};
use super::task::Lazy;
use super::{Action, Engine, Target, Task, View, failure, text, theme};
use eframe::egui::*;
use ronus::Source;
use ronus::i18n::t;
use ronus::remote::Host;
use ronus::volumes::{Kind, Volume};
use std::path::PathBuf;

pub struct Start {
    local: Lazy<Vec<Volume>>,
    remote: Vec<(Host, Vec<Volume>)>,
    connecting: Option<(Host, Task<std::io::Result<Vec<Volume>>>)>,
    selected: usize,
    folder: String,
    folder_error: Option<String>,
    address: String,
    host_error: Option<String>,
    pub hosts: Vec<String>,
    pub error: Option<String>,
    ribbon: Ribbon,
    shown: Option<(u64, u64)>,
}

impl Start {
    pub fn new(ctx: &Context, engine: &Engine, hosts: Vec<String>) -> Self {
        let mut start = Self {
            local: Lazy::Idle,
            remote: Vec::new(),
            connecting: None,
            selected: 0,
            folder: String::new(),
            folder_error: None,
            address: String::new(),
            host_error: None,
            hosts,
            error: None,
            ribbon: Ribbon::default(),
            shown: None,
        };
        start.refresh(ctx, engine);
        start
    }

    /// Reads the volumes on a thread, because a network share can be slow.
    pub fn refresh(&mut self, ctx: &Context, engine: &Engine) {
        let volumes = engine.volumes;
        self.local = Lazy::Loading(Task::start(ctx, move |_| volumes()));
        self.shown = None;
    }

    fn disks(&self) -> Vec<(Target, Volume)> {
        let local = self
            .local
            .ready()
            .into_iter()
            .flatten()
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

    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, motion: Motion) -> Option<Action> {
        self.local.poll();
        self.poll_connection();
        let disks = self.disks();
        self.selected = self.selected.min(disks.len().saturating_sub(1));
        let (display, mut side) = super::panes(ui);
        if let Some((target, disk)) = disks.get(self.selected) {
            let used = disk.total.saturating_sub(disk.free);
            if self.shown != Some((used, disk.free)) {
                self.shown = Some((used, disk.free));
                self.ribbon.set(vec![used, disk.free], true);
            }
            let look = |part| if part == 0 { Look::Lit } else { Look::Off };
            self.ribbon.show(ui, super::ribbon_rect(display), motion, None, look);
            let (number, unit) = text::size_parts(disk.free);
            let unit = t("{unit} free").replace("{unit}", unit);
            let detail = t("{used} of {total} used on {disk}")
                .replace("{used}", &text::size(used))
                .replace("{total}", &text::size(disk.total))
                .replace("{disk}", &target.name);
            caption(ui, display.left_bottom() + vec2(28.0, -24.0), display.width() - 56.0, &number, &unit, &detail);
        }
        ScrollArea::vertical().auto_shrink(false).show(&mut side, |ui| self.chrome(ui, engine, &disks)).inner
    }

    fn chrome(&mut self, ui: &mut Ui, engine: &Engine, disks: &[(Target, Volume)]) -> Option<Action> {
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
        for (i, (target, disk)) in disks.iter().enumerate() {
            if disk_row(ui, i == self.selected, target, disk) {
                self.selected = i;
            }
        }
        if let Some((target, _)) = disks.get(self.selected) {
            ui.add_space(6.0);
            if theme::primary(ui, true, &t("Scan {disk}").replace("{disk}", &target.name)).clicked() {
                action = Some(Action::Scan(target.clone(), View::Map));
            }
        }

        ui.add_space(22.0);
        let go = field(
            ui,
            t("Folder"),
            t("Drop a folder here, or enter its path"),
            &mut self.folder,
            t("Scan folder"),
            true,
        );
        if go {
            let path = match (self.folder.trim().strip_prefix("~"), &engine.home) {
                (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
                    home.join(rest.trim_start_matches('/'))
                }
                _ => PathBuf::from(self.folder.trim()),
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
        let go = field(
            ui,
            t("Computer with SSH"),
            t("user@host, or an alias of your SSH configuration"),
            &mut self.address,
            label,
            idle,
        );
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
                    if theme::link(ui, "×").on_hover_text(name).clicked() {
                        forget = Some(i);
                    }
                });
            }
            if let Some(i) = forget {
                self.hosts.remove(i);
            }
        }
        theme::weak(ui, t("RonusDisk uses your SSH keys. It does not ask for passwords."));
        if let Some(address) = address {
            self.connect(ui.ctx(), engine, &address);
        }
        action
    }

    fn connect(&mut self, ctx: &Context, engine: &Engine, address: &str) {
        match Host::parse(address) {
            Ok(host) => {
                self.host_error = None;
                let (connect, target) = (engine.connect, host.clone());
                self.connecting = Some((host, Task::start(ctx, move |_| connect(&target))));
            }
            Err(error) => self.host_error = Some(text::safe(t(&error))),
        }
    }

    fn poll_connection(&mut self) {
        let Some(result) = self.connecting.as_ref().and_then(|(_, task)| task.poll()) else { return };
        let Some((host, _)) = self.connecting.take() else { return };
        match result {
            Some(Ok(volumes)) if !volumes.is_empty() => {
                if !self.hosts.iter().any(|h| h == host.as_str()) {
                    self.hosts.push(host.as_str().into());
                }
                self.remote.retain(|(h, _)| *h != host);
                self.selected = self.disks().len();
                self.remote.push((host, volumes));
                self.address.clear();
            }
            Some(Ok(_)) => self.host_error = Some(t("The computer has no disk that RonusDisk can scan.").into()),
            Some(Err(error)) => self.host_error = Some(failure(&error)),
            None => self.host_error = Some(t("The connection stopped because of an internal error.").into()),
        }
    }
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
    ui.horizontal_wrapped(|ui| {
        let width = (ui.available_width() - 130.0).max(160.0);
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
    let used = disk.total.saturating_sub(disk.free) as f32 / disk.total.max(1) as f32;
    theme::gauge(ui, Rect::from_min_max(pos2(inner.left(), inner.bottom() - 13.0), inner.max), used);
    theme::focus_ring(ui, &response);
    response.on_hover_text(format!("{} · {}", kind(disk.kind), text::safe(&disk.path))).clicked()
}
