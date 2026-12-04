//! The views of a scan. All of them have the same structure: a ribbon, and a list with the same items.

use super::display::{Look, Motion, Ribbon, Snake, caption};
use super::removal::{self, Answer, State};
use super::selection::Selection;
use super::task::Lazy;
use super::theme::{self, Check};
use super::wave::Wave;
use super::{Action, Engine, InstalledApp, Target, Task, pixels, text};
use eframe::egui::{self, *};
use ronus::i18n::t;
use ronus::{Group, NodeId, Source, Tree};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Map,
    CleanUp,
    Large,
    Duplicates,
    Apps,
    Leftovers,
}

impl View {
    fn title(self) -> &'static str {
        match self {
            Self::Map => t("Map"),
            Self::CleanUp => t("Clean up"),
            Self::Large => t("Large files"),
            Self::Duplicates => t("Duplicates"),
            Self::Apps => t("Apps"),
            Self::Leftovers => t("Leftovers"),
        }
    }
}

/// Items with one title. A block without a title is a plain list.
#[derive(Default)]
struct Block {
    title: String,
    note: String,
    certain: bool,
    nodes: Vec<NodeId>,
    bytes: u64,
    /// The block of the app that these files belong to.
    parent: Option<usize>,
    /// The place in the ribbon.
    part: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    /// The start of the items that the user must examine.
    Doubtful,
    Title(usize),
    Item(usize, NodeId),
}

enum Event {
    Select(Vec<NodeId>, bool, Row),
    /// Selects all the rows from the last selected row to this row.
    Range(Row),
    Enter(NodeId),
    Fold(usize),
    Finder(NodeId),
}

/// What the visible rows tell to the list.
#[derive(Default)]
struct Output {
    events: Vec<Event>,
    hot: Option<usize>,
    /// The row with the keyboard focus.
    focus: Option<Row>,
}

pub struct Results {
    engine: Engine,
    pub target: Target,
    tree: Arc<Tree>,
    denied: u64,
    view: View,
    dir: NodeId,
    pub selection: Selection,
    cleanup: Lazy<Vec<Group>>,
    large: Lazy<Vec<NodeId>>,
    /// The index of the age filter.
    age: usize,
    duplicates: Lazy<Vec<Vec<NodeId>>>,
    apps: Lazy<Vec<InstalledApp>>,
    leftovers: Lazy<Vec<Group>>,
    removal: State,
    notice: Option<String>,

    // `rebuild` makes these values from the values above.
    blocks: Vec<Block>,
    rows: Vec<Row>,
    /// The blocks that the user opened or closed.
    folded: HashSet<(View, String)>,
    ribbon: Ribbon,
    /// For each part of the ribbon: the block, and the node if the block is a plain list.
    parts: Vec<(usize, Option<NodeId>)>,
    selected: Vec<bool>,
    /// The part below the pointer, in the list or on the ribbon.
    hot: Option<usize>,
    over: Option<usize>,
    reset_scroll: bool,
    /// The last row that the user selected, for a range.
    anchor: Option<Row>,
    /// The row with the keyboard focus.
    focus: Option<Row>,
    /// The removed bytes that the display shows.
    counter: f64,
    /// The snake of the scan, until it is in its place.
    intro: Option<(Snake, Option<f64>)>,
}

const AGES: [(&str, i64); 4] = [("Any age", 0), ("Over 6 months", 182), ("Over 1 year", 365), ("Over 2 years", 730)];
const LARGE_FILES: usize = 500;
/// The time to read the free space and to show the new level, before the report.
const LEVEL_SECONDS: f64 = 1.0;
/// The steps of the first picture: the snake leaves, the chrome comes in, and the snake coils.
const LEAVE: f32 = 0.32;
const PANEL: f32 = 0.5;
const COIL: f32 = 0.76;

impl Results {
    pub fn new(engine: &Engine, target: Target, tree: Tree, denied: u64, view: View, snake: Snake) -> Self {
        let mut results = Self {
            engine: engine.clone(),
            target,
            tree: Arc::new(tree),
            denied,
            view,
            dir: Tree::ROOT,
            selection: Selection::default(),
            cleanup: Lazy::Idle,
            large: Lazy::Idle,
            age: 0,
            duplicates: Lazy::Idle,
            apps: Lazy::Idle,
            leftovers: Lazy::Idle,
            removal: State::Idle,
            notice: None,
            blocks: Vec::new(),
            rows: Vec::new(),
            folded: HashSet::new(),
            ribbon: Ribbon::default(),
            parts: Vec::new(),
            selected: Vec::new(),
            hot: None,
            over: None,
            reset_scroll: false,
            anchor: None,
            focus: None,
            counter: 0.0,
            intro: Some((snake, None)),
        };
        results.rebuild(true);
        results
    }

    fn is_local(&self) -> bool {
        matches!(self.target.source, Source::Local(_))
    }

    fn name(&self, node: NodeId) -> String {
        if node == Tree::ROOT { self.target.name.clone() } else { text::safe(self.tree.name(node)) }
    }

    /// Starts the search of the current view, if it is necessary.
    fn load(&mut self, ctx: &Context) {
        let engine = &self.engine;
        let tree = || self.tree.clone();
        let home = engine.home.clone().filter(|_| matches!(self.target.source, Source::Local(_)));
        match self.view {
            View::CleanUp if matches!(self.cleanup, Lazy::Idle) => {
                let (find, tree) = (engine.cleanup, tree());
                self.cleanup = Lazy::Loading(Task::start(ctx, move |_| find(&tree, home.as_deref())));
            }
            View::Large if matches!(self.large, Lazy::Idle) => {
                let (find, tree) = (engine.largest, tree());
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                let before = if self.age == 0 { i64::MAX } else { now - AGES[self.age].1 * 86_400 };
                self.large = Lazy::Loading(Task::start(ctx, move |_| find(&tree, before, LARGE_FILES)));
            }
            View::Apps if matches!(self.apps, Lazy::Idle) => {
                let (find, tree) = (engine.apps, tree());
                self.apps = Lazy::Loading(Task::start(ctx, move |_| home.map_or_else(Vec::new, |h| find(&tree, &h))));
            }
            View::Leftovers if matches!(self.leftovers, Lazy::Idle) => {
                let (find, tree) = (engine.leftovers, tree());
                self.leftovers =
                    Lazy::Loading(Task::start(ctx, move |_| home.map_or_else(Vec::new, |h| find(&tree, &h))));
            }
            _ => {}
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let found = self.duplicates.poll();
        if found {
            // The user can have selected all the copies before the search.
            self.select(&[], true);
            // The dialog must show the new selection.
            if matches!(self.removal, State::Check(_) | State::Confirm { .. }) {
                self.check_removal(ctx);
            }
        }
        let others = [self.cleanup.poll(), self.large.poll(), self.apps.poll(), self.leftovers.poll()];
        if found || others.contains(&true) {
            self.rebuild(true);
        }
    }

    /// Makes the blocks, the rows and the ribbon of the current view. `grow`: the view shows different items.
    fn rebuild(&mut self, grow: bool) {
        let tree = &self.tree;
        let mut blocks = Vec::new();
        let mut add = |title: &str, note: &str, certain, parent, nodes: &mut dyn Iterator<Item = NodeId>| {
            let nodes: Vec<_> = nodes.filter(|&n| !tree.is_removed(n)).collect();
            let bytes = nodes.iter().map(|&n| tree.size(n)).sum();
            if !nodes.is_empty() {
                blocks.push(Block {
                    title: title.into(),
                    note: note.into(),
                    certain,
                    nodes,
                    bytes,
                    parent,
                    part: None,
                });
            }
            blocks.len().saturating_sub(1)
        };
        match self.view {
            View::Map => _ = add("", "", true, None, &mut tree.children(self.dir)),
            View::Large => _ = add("", "", true, None, &mut self.large.ready().into_iter().flatten().copied()),
            View::CleanUp | View::Leftovers => {
                let groups = if self.view == View::CleanUp { &self.cleanup } else { &self.leftovers };
                for group in groups.ready().into_iter().flatten() {
                    add(
                        &text::safe(t(&group.title)),
                        &text::safe(t(&group.note)),
                        group.certain,
                        None,
                        &mut group.nodes.iter().copied(),
                    );
                }
            }
            View::Duplicates => {
                for set in self.duplicates.ready().into_iter().flatten() {
                    let mut left: Vec<_> = set.iter().copied().filter(|&n| !tree.is_removed(n)).collect();
                    if left.len() > 1 {
                        let name = text::safe(tree.name(left[0]));
                        add(&name, "", true, None, &mut left.drain(..));
                    }
                }
            }
            View::Apps => {
                for app in self.apps.ready().into_iter().flatten().filter(|a| !tree.is_removed(a.node)) {
                    let parent = add(&text::safe(&app.name), "", true, None, &mut std::iter::once(app.node));
                    for group in &app.files {
                        let (title, note) = (text::safe(t(&group.title)), text::safe(t(&group.note)));
                        add(&title, &note, group.certain, Some(parent), &mut group.nodes.iter().copied());
                    }
                }
            }
        }
        match self.view {
            // One copy stays.
            View::Duplicates => blocks.iter_mut().for_each(|b| b.bytes -= b.bytes / b.nodes.len() as u64),
            View::Apps => {
                for i in 0..blocks.len() {
                    if let Some(parent) = blocks[i].parent.filter(|_| blocks[i].certain) {
                        blocks[parent].bytes += blocks[i].bytes;
                    }
                }
            }
            _ => {}
        }

        let plain = blocks.first().is_some_and(|b| b.title.is_empty());
        if plain {
            // A removal can change the order of a search result.
            blocks[0].nodes.sort_by_key(|&n| std::cmp::Reverse(tree.size(n)));
        }
        self.parts = if plain {
            blocks[0].nodes.iter().map(|&n| (0, Some(n))).collect()
        } else {
            let mut order: Vec<_> = (0..blocks.len()).filter(|&i| blocks[i].parent.is_none()).collect();
            order.sort_by_key(|&i| std::cmp::Reverse(blocks[i].bytes));
            for (part, &block) in order.iter().enumerate() {
                blocks[block].part = Some(part);
            }
            order.into_iter().map(|b| (b, None)).collect()
        };
        let weights: Vec<_> = self.parts.iter().map(|&(b, n)| n.map_or(blocks[b].bytes, |n| tree.size(n))).collect();
        self.blocks = blocks;
        self.ribbon.set(weights, grow);
        (self.hot, self.anchor, self.focus) = (None, None, None);
        self.reset_scroll |= grow;
        self.layout();
        self.mark();
    }

    fn is_open(&self, block: usize) -> bool {
        let b = &self.blocks[block];
        // The user must see the doubtful items, because only single items can be selected.
        let open = !b.certain && b.parent.is_none();
        b.title.is_empty() || (open != self.folded.contains(&(self.view, self.key(block))))
    }

    /// A name for the block that does not change when other blocks go away.
    fn key(&self, block: usize) -> String {
        let b = &self.blocks[block];
        format!(
            "{}/{}/{}",
            b.parent.map_or(0, |p| self.blocks[p].nodes[0]),
            b.title,
            if b.certain { b.nodes[0] } else { 0 }
        )
    }

    fn layout(&mut self) {
        let mut rows = Vec::new();
        for certain in [true, false] {
            let start = rows.len();
            for i in
                (0..self.blocks.len()).filter(|&i| self.blocks[i].parent.is_none() && self.blocks[i].certain == certain)
            {
                if !certain && rows.len() == start {
                    rows.push(Row::Doubtful);
                }
                self.add_rows(&mut rows, i);
                if self.is_open(i) {
                    let children = (i + 1..self.blocks.len()).take_while(|&c| self.blocks[c].parent == Some(i));
                    children.for_each(|c| self.add_rows(&mut rows, c));
                }
            }
        }
        self.rows = rows;
    }

    fn add_rows(&self, rows: &mut Vec<Row>, block: usize) {
        if !self.blocks[block].title.is_empty() {
            rows.push(Row::Title(block));
        }
        if self.is_open(block) {
            rows.extend(self.blocks[block].nodes.iter().map(|&n| Row::Item(block, n)));
        }
    }

    /// Finds the parts of the ribbon that are fully selected.
    fn mark(&mut self) {
        // The ribbon cannot show more parts.
        let parts = self.parts.iter().take(4000);
        let covers = |n: &NodeId| self.selection.covers(&self.tree, *n);
        self.selected = parts
            .map(|&(block, node)| match node {
                Some(node) => covers(&node),
                None if self.view == View::Duplicates => {
                    let nodes = &self.blocks[block].nodes;
                    nodes.iter().filter(|n| covers(n)).count() + 1 >= nodes.len()
                }
                None => self.blocks[block].nodes.iter().all(covers),
            })
            .collect();
    }

    fn select(&mut self, nodes: &[NodeId], on: bool) {
        let sets = self.duplicates.ready().map_or(&[][..], |s| s);
        self.notice = self.selection.set(&self.tree, sets, nodes, on).map(|kept| {
            t("RonusDisk keeps the last copy of {name}. It is not selected.").replace("{name}", &self.name(kept))
        });
        self.mark();
    }

    fn enter(&mut self, dir: NodeId) {
        (self.view, self.dir) = (View::Map, dir);
        self.rebuild(true);
    }

    pub fn show(&mut self, ui: &mut Ui, motion: Motion, wave: &mut Wave) -> Option<Action> {
        self.poll(ui.ctx());
        // A search keeps the tree, and the end of a removal must change it.
        if !self.removal.is_removing() {
            self.load(ui.ctx());
        }
        let mut action = self.remove(ui.ctx(), motion);

        let all = ui.max_rect();
        let (display, side) = super::panes(all);
        let time = self.intro_time(ui, motion);
        let rest = |start: f32, length: f32| time.map_or(0.0, |time| (1.0 - (time - start) / length).clamp(0.0, 1.0));
        let panel = rest(LEAVE * 0.6, PANEL).powi(3);
        // The snake starts slowly, so that it stays behind the chrome.
        let coil = rest(LEAVE, COIL);
        let coil = if coil > 0.5 { 1.0 - 2.0 * (1.0 - coil).powi(2) } else { 2.0 * coil * coil };
        ui.painter().rect_filled(all, 0, pixels::BLACK);
        let slot = ui.painter().add(Shape::Noop);
        let text = self.show_display(ui, display, motion, coil);
        // While the chrome comes in, the display is as large as during the scan.
        let back = display.union(side.with_min_x(side.right() - side.width() * panel.signum()));
        let back = if panel > 0.0 { back } else { display };
        wave.paint(ui, slot, back, &[text], super::BEHIND, motion);
        if let (Some(time), Some((snake, _))) = (time.filter(|&t| t < LEAVE), &self.intro) {
            snake.show(ui, super::snake_rect(all), motion, time);
        }
        let shift = -panel * (side.right() - all.left());
        action = super::chrome(ui, side, shift, |ui| self.chrome(ui)).or(action);

        let up = ui.input(|i| i.key_pressed(Key::Backspace) || (i.modifiers.command && i.key_pressed(Key::ArrowUp)));
        if let Some(parent) =
            self.tree.parent(self.dir).filter(|_| up && self.view == View::Map && !self.removal.is_busy())
        {
            self.enter(parent);
        }
        action
    }

    /// The time since the end of the scan, while the first picture moves. Each click and each key ends it.
    fn intro_time(&mut self, ui: &Ui, motion: Motion) -> Option<f32> {
        let (_, start) = self.intro.as_mut()?;
        let time = (motion.now - *start.get_or_insert(motion.now)) as f32;
        let skip = ui.input(|i| {
            let act = |e: &egui::Event| {
                matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::PointerButton { pressed: true, .. })
            };
            i.events.iter().any(act)
        });
        if skip || motion.still || time >= LEAVE + COIL {
            self.intro = None;
            return None;
        }
        ui.ctx().request_repaint();
        Some(time)
    }

    /// The state of a part of the ribbon. Each node is in the list of removed items, or a folder around it is.
    fn look(&self, part: usize, items: &HashMap<NodeId, &removal::Item>, now: Option<NodeId>) -> Look {
        if !self.selected.get(part).copied().unwrap_or(false) && items.is_empty() {
            return Look::Lit;
        }
        let (block, node) = self.parts[part];
        let nodes = node.as_ref().map_or(&self.blocks[block].nodes[..], std::slice::from_ref);
        let item = |n: NodeId| std::iter::successors(Some(n), |&n| self.tree.parent(n)).find_map(|n| items.get(&n));
        let found: Vec<_> = nodes.iter().filter_map(|&n| item(n).map(|item| (n, item))).collect();
        if found.is_empty() {
            return if self.selected.get(part) == Some(&true) { Look::Selected } else { Look::Lit };
        }
        let bytes = |removed: bool| -> u64 {
            found.iter().filter(|(_, i)| !removed || i.is_removed()).map(|&(n, _)| self.tree.size(n)).sum()
        };
        let all = nodes.iter().map(|&n| self.tree.size(n)).sum::<u64>().max(1);
        Look::Removing {
            done: (bytes(true) as f64 / all as f64) as f32,
            now: found.iter().any(|(_, i)| Some(i.node) == now),
        }
    }

    /// Draws the ribbon and its text. The result is the place of the text.
    fn show_display(&mut self, ui: &Ui, display: Rect, motion: Motion, coil: f32) -> Rect {
        let items: HashMap<_, _> = self.removal.items().iter().map(|i| (i.node, i)).collect();
        let now = self.removal.items().iter().find(|i| i.is_waiting()).map(|i| i.node);
        let removed: u64 = items.values().filter(|i| i.is_removed()).map(|i| i.bytes).sum();
        let mut ribbon = std::mem::take(&mut self.ribbon);
        ribbon.removing = !items.is_empty();
        let rect = Rect::from_min_max(display.min + vec2(0.0, 32.0), display.max - vec2(0.0, 84.0));
        let hot = self.hot.map(|hot| hot.min(ribbon.parts()));
        let hover = ribbon.show(ui, rect, motion, hot, coil, |part| self.look(part, &items, now));
        self.ribbon = ribbon;
        self.over = hover;

        let hit = ui.interact(rect, Id::unique("ribbon"), Sense::CLICK);
        let part = hover.or(self.hot);
        let total: u64 = self.parts.iter().map(|&p| self.part_bytes(p)).sum();
        let (bytes, label) = match part.and_then(|p| self.parts.get(p).filter(|_| p < self.ribbon.parts())) {
            Some(&(_, Some(node))) => (self.tree.size(node), self.name(node)),
            Some(&(block, None)) => (self.blocks[block].bytes, self.blocks[block].title.clone()),
            None if part.is_some() => {
                let small = &self.parts[self.ribbon.parts()..];
                let label = if small.len() == 1 { t("1 smaller item") } else { t("{n} smaller items") };
                (
                    small.iter().map(|&p| self.part_bytes(p)).sum(),
                    label.replace("{n}", &text::count(small.len() as u64)),
                )
            }
            None => (total, if self.view == View::Map { self.name(self.dir) } else { self.view.title().into() }),
        };
        let text = if self.removal.is_removing() {
            // The number runs up to the real number.
            let speed = if motion.still { 1.0 } else { 1.0 - (-motion.dt as f64 * 7.0).exp() };
            self.counter += (removed as f64 - self.counter) * speed;
            if removed as f64 - self.counter < 1e6 {
                self.counter = removed as f64;
            }
            let (number, unit) = text::size_parts(self.counter as u64);
            let unit = removal::unit_text(self.removal.items()).replace("{unit}", unit);
            let status = removal::status_text(self.removal.items());
            caption(ui, display, 6.0, super::DIGITS, &number, &unit, &status)
        } else {
            self.counter = 0.0;
            let (number, unit) = text::size_parts(bytes);
            hit.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{label}, {number} {unit}")));
            let color = part.map_or(super::DIGITS, |part| self.ribbon.color(part));
            caption(ui, display, 4.0, color, &number, unit, &label)
        };
        self.click_ribbon(ui, hover, hit.clicked());
        text
    }

    fn click_ribbon(&mut self, ui: &Ui, hover: Option<usize>, clicked: bool) {
        let Some(&(block, node)) = hover.filter(|&p| p < self.ribbon.parts()).and_then(|p| self.parts.get(p)) else {
            return;
        };
        let opens = node.is_none_or(|n| self.tree.is_dir(n));
        if opens {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if clicked && opens && !self.removal.is_busy() {
            match node {
                Some(node) => self.enter(node),
                None => self.fold(block),
            }
        }
    }

    fn part_bytes(&self, (block, node): (usize, Option<NodeId>)) -> u64 {
        node.map_or(self.blocks[block].bytes, |n| self.tree.size(n))
    }

    fn fold(&mut self, block: usize) {
        let key = (self.view, self.key(block));
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
        self.layout();
    }

    fn chrome(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        let busy = self.removal.is_busy();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::link(ui, t("‹ Disks")).clicked() {
                    action = Some(Action::Back);
                }
                if theme::link(ui, t("Scan again")).clicked() {
                    action = Some(Action::Scan(self.target.clone(), self.view));
                }
            });
            if self.denied > 0 && self.is_local() && !self.tree.path(Tree::ROOT).starts_with("/Volumes") {
                self.access_notice(ui);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(18.0, 2.0);
                let all = [View::Map, View::CleanUp, View::Large, View::Duplicates, View::Apps, View::Leftovers];
                for view in all.into_iter().take(if self.is_local() { 6 } else { 3 }) {
                    if theme::tab(ui, self.view == view, view.title()).clicked() && self.view != view {
                        self.view = view;
                        self.notice = None;
                        self.rebuild(true);
                    }
                }
            });
            ui.add_space(4.0);
            self.heading(ui);
        });
        ui.add_space(2.0);
        let bar = if self.selection.top().is_empty() && self.notice.is_none() { 0.0 } else { 64.0 };
        let mut list = ui.available_rect_before_wrap();
        list.max.y -= bar;
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ui.set_clip_rect(list.expand2(vec2(6.0, 0.0)).intersect(ui.clip_rect()));
            self.list(ui, busy);
        });
        if bar > 0.0 {
            let rect = Rect::from_min_max(pos2(list.left(), list.max.y), list.max + vec2(0.0, bar));
            ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| self.selection_bar(ui));
        }
        action
    }

    fn access_notice(&mut self, ui: &mut Ui) {
        let text = if self.denied == 1 {
            t(
                "macOS did not let RonusDisk read 1 item. To include it, permit Full Disk Access and open RonusDisk again.",
            )
        } else {
            t(
                "macOS did not let RonusDisk read {n} items. To include them, permit Full Disk Access and open RonusDisk again.",
            )
        };
        theme::weak(ui, &text.replace("{n}", &text::count(self.denied)));
        ui.horizontal_wrapped(|ui| {
            if theme::link(ui, t("Open settings")).clicked() {
                open(&["x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles".as_ref()]);
            }
            if theme::link(ui, t("Hide")).clicked() {
                self.denied = 0;
            }
        });
    }

    /// The part between the tabs and the list: where the user is, and what the items are.
    fn heading(&mut self, ui: &mut Ui) {
        match self.view {
            View::Map => self.breadcrumb(ui),
            View::CleanUp => {
                let bytes = self.blocks.iter().filter(|b| b.certain).map(|b| b.bytes).sum();
                theme::weak(ui, &t("{size} is usually safe to remove.").replace("{size}", &text::size(bytes)));
            }
            View::Large => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(18.0, 2.0);
                    for (i, (label, _)) in AGES.iter().enumerate() {
                        if theme::tab(ui, self.age == i, t(label)).clicked() {
                            self.age = i;
                            self.large = Lazy::Idle;
                            self.rebuild(true);
                        }
                    }
                });
            }
            View::Duplicates => {
                theme::weak(ui, t("RonusDisk always keeps one copy. Copies that Finder made can share their space."));
            }
            View::Apps => {
                theme::weak(ui, t("The size of an app includes its own data. Quit an app before you remove it."));
            }
            View::Leftovers => {
                theme::weak(ui, t("Files that removed apps possibly left behind."));
            }
        }
    }

    fn breadcrumb(&mut self, ui: &mut Ui) {
        let mut way: Vec<_> = std::iter::successors(Some(self.dir), |&d| self.tree.parent(d)).collect();
        way.reverse();
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(7.0, 0.0);
            if way.len() > 1 && theme::link(ui, t("‹ Back")).clicked() {
                go = Some(way[way.len() - 2]);
            }
            ui.add_space(if way.len() > 1 { 8.0 } else { 0.0 });
            for (i, &dir) in way.iter().enumerate() {
                let full = self.name(dir);
                let short: String = if full.chars().count() > 26 {
                    full.chars().take(25).chain(['…']).collect()
                } else {
                    full.clone()
                };
                if i + 1 == way.len() {
                    ui.label(RichText::new(short).color(theme::palette(ui).text))
                        .on_hover_text(text::safe(self.tree.path(dir)));
                    ui.add_space(8.0);
                } else if theme::link(ui, &short).on_hover_text(full).clicked() {
                    go = Some(dir);
                } else {
                    ui.label("›");
                }
            }
            if self.is_local() && theme::link(ui, t("Show in Finder")).clicked() {
                self.reveal(self.dir);
            }
        });
        if let Some(dir) = go {
            self.enter(dir);
        }
    }

    fn reveal(&self, node: NodeId) {
        open(&["-R".as_ref(), "--".as_ref(), &self.tree.path(node)]);
    }

    /// The text for a list without items, and the action that can help.
    fn empty(&mut self, ui: &mut Ui) {
        let (loading, failed) = match self.view {
            View::Map => (false, false),
            View::CleanUp => state(&self.cleanup),
            View::Large => state(&self.large),
            View::Duplicates => state(&self.duplicates),
            View::Apps => state(&self.apps),
            View::Leftovers => state(&self.leftovers),
        };
        ui.add_space(14.0);
        if failed {
            ui.label(t("The search stopped because of an internal error."));
            if theme::button(ui, t("Try again")).clicked() {
                match self.view {
                    View::Map => {}
                    View::CleanUp => self.cleanup = Lazy::Idle,
                    View::Large => self.large = Lazy::Idle,
                    View::Duplicates => self.duplicates = Lazy::Idle,
                    View::Apps => self.apps = Lazy::Idle,
                    View::Leftovers => self.leftovers = Lazy::Idle,
                }
            }
            return;
        }
        if let (View::Duplicates, Lazy::Loading(task)) = (self.view, &self.duplicates) {
            let text = t("Compared {n} files, {size}")
                .replace("{n}", &text::count(task.progress.files.load(Relaxed)))
                .replace("{size}", &text::size(task.progress.bytes.load(Relaxed)));
            ui.label(text);
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            if theme::button(ui, t("Stop")).clicked() {
                self.duplicates.stop();
            }
            return;
        }
        if matches!((self.view, &self.duplicates), (View::Duplicates, Lazy::Idle)) {
            ui.add(
                Label::new(t(
                    "To find files with the same content, RonusDisk must read them. This can take some minutes.",
                ))
                .wrap(),
            );
            if theme::primary(ui, true, t("Find duplicates")).clicked() {
                let (find, tree) = (self.engine.duplicates, self.tree.clone());
                self.duplicates = Lazy::Loading(Task::start(ui.ctx(), move |progress| find(&tree, progress)));
            }
            return;
        }
        ui.label(match self.view {
            _ if loading => t("Searching…"),
            View::Map => t("This folder is empty."),
            View::CleanUp => t("There is nothing to clean up."),
            View::Large => t("No large files match this filter."),
            View::Duplicates => t("There are no duplicate files."),
            View::Apps => t("There are no apps in this scan."),
            View::Leftovers
                if [Some(Path::new("/Applications")), self.engine.home.as_deref()]
                    .into_iter()
                    .any(|path| path.is_none_or(|p| self.tree.find(p).is_none())) =>
            {
                t("Scan the startup disk to find the files of removed apps.")
            }
            View::Leftovers => t("There are no files of removed apps."),
        });
    }

    fn row_height(&self, ui: &Ui, row: Row, width: f32) -> f32 {
        match row {
            Row::Item(..) if self.view == View::Map => 31.0,
            Row::Item(..) => 46.0,
            Row::Title(b) if self.blocks[b].note.is_empty() => 40.0,
            Row::Title(b) => 38.0 + note(ui, &self.blocks[b].note, width).size().y,
            Row::Doubtful => 46.0 + note(ui, t(DOUBTFUL), width).size().y,
        }
    }

    fn list(&mut self, ui: &mut Ui, busy: bool) {
        if self.rows.is_empty() {
            ui.add_enabled_ui(!busy, |ui| self.empty(ui));
            return;
        }
        let mut area = ScrollArea::vertical().id_salt(self.view as u8).auto_shrink(false);
        if std::mem::take(&mut self.reset_scroll) {
            area = area.vertical_scroll_offset(0.0);
        }
        self.extend(ui);
        let mut out = Output::default();
        area.show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width() - 8.0;
            let origin = ui.max_rect().min;
            let mut top = 0.0;
            for (i, &row) in self.rows.iter().enumerate() {
                let height = self.row_height(ui, row, width);
                // More rows than the visible ones, so that the Tab key can go to the next row.
                if top + height > viewport.top() - 100.0 && top < viewport.bottom() + 100.0 {
                    let rect = Rect::from_min_size(origin + vec2(0.0, top), vec2(width, height));
                    ui.push_id(i, |ui| self.row(ui, rect, row, busy, &mut out));
                }
                top += height;
            }
            ui.set_height(top);
        });
        self.focus = out.focus;
        if out.hot != self.hot {
            self.hot = out.hot;
            ui.ctx().request_repaint();
        }
        for event in out.events {
            match event {
                Event::Select(nodes, on, row) => {
                    self.anchor = Some(row);
                    self.select(&nodes, on);
                }
                Event::Range(row) => self.select_range(row),
                Event::Enter(dir) => self.enter(dir),
                Event::Fold(block) => self.fold(block),
                Event::Finder(node) => self.reveal(node),
            }
        }
    }

    /// Selects the rows between the last selected row and this row. A range stays in its block, or between blocks that
    /// have a checkbox. If it cannot, only this row becomes selected.
    fn select_range(&mut self, row: Row) {
        let same = |other: Row| match (row, other) {
            (Row::Item(a, _), Row::Item(b, _)) => a == b,
            (Row::Title(a), Row::Title(b)) => {
                let (a, b) = (&self.blocks[a], &self.blocks[b]);
                a.certain && b.certain && a.parent == b.parent
            }
            _ => false,
        };
        let place = |row: Row| self.rows.iter().position(|&r| r == row);
        let anchor = self.anchor.filter(|&a| same(a) && place(a).is_some()).unwrap_or(row);
        let (Some(from), Some(to)) = (place(anchor), place(row)) else { return };
        let rows = self.rows[from.min(to)..=from.max(to)].iter().copied().filter(|&r| same(r));
        let nodes: Vec<_> = rows
            .flat_map(|row| match row {
                Row::Item(_, node) => vec![node],
                Row::Title(block) => self.members(block),
                Row::Doubtful => Vec::new(),
            })
            .filter(|&n| !self.selection.inherits(&self.tree, n))
            .collect();
        self.anchor = Some(anchor);
        self.select(&nodes, true);
    }

    /// Shift and an arrow key: the next row of the same type becomes selected, and gets the focus.
    fn extend(&mut self, ui: &Ui) {
        let step = ui.input(|i| {
            let key = |key| i.modifiers.shift && i.key_pressed(key);
            key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize
        });
        let Some(row) = self.focus.filter(|_| step != 0) else { return };
        let Some(mut i) = self.rows.iter().position(|&r| r == row) else { return };
        self.anchor = self.anchor.or(Some(row));
        while let Some(&next) = i.checked_add_signed(step).and_then(|i| self.rows.get(i)) {
            i = i.saturating_add_signed(step);
            let fits = match (row, next) {
                (Row::Item(a, _), Row::Item(b, _)) => a == b,
                (Row::Title(_), Row::Title(b)) => self.blocks[b].certain,
                _ => false,
            };
            if fits {
                self.select_range(next);
                ui.ctx().memory_mut(|m| m.request_focus(check_id(next)));
                self.focus = Some(next);
                return;
            }
        }
    }

    /// The nodes that the checkbox of a title selects.
    fn members(&self, block: usize) -> Vec<NodeId> {
        let b = &self.blocks[block];
        if self.view == View::Duplicates {
            // A copy that the user kept before stays. If there is none, the oldest copy stays.
            let keep = b.nodes.iter().position(|&n| !self.selection.covers(&self.tree, n)).unwrap_or(0);
            return b.nodes.iter().enumerate().filter(|&(i, _)| i != keep).map(|(_, &n)| n).collect();
        }
        let own = (block + 1..self.blocks.len()).take_while(|&c| self.blocks[c].parent == Some(block));
        b.nodes
            .iter()
            .copied()
            .chain(own.filter(|&c| self.blocks[c].certain).flat_map(|c| self.blocks[c].nodes.clone()))
            .collect()
    }

    fn row(&self, ui: &mut Ui, rect: Rect, row: Row, busy: bool, out: &mut Output) {
        let p = theme::palette(ui);
        match row {
            Row::Doubtful => {
                let top = rect.min + vec2(0.0, 14.0);
                ui.painter().hline(rect.x_range(), top.y - 4.0, Stroke::new(1.0, p.line));
                let title = theme::line(ui, t("Examine these items"), TextStyle::Body, p.accent, rect.width());
                ui.painter().galley(top + vec2(0.0, 4.0), title, p.accent);
                ui.painter().galley(top + vec2(0.0, 26.0), note(ui, t(DOUBTFUL), rect.width()), p.weak);
                let label = format!("{}. {}", t("Examine these items"), t(DOUBTFUL));
                ui.interact(rect, ui.scope_id(), Sense::hover())
                    .widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
            }
            Row::Title(block) => self.title_row(ui, rect, block, busy, out),
            Row::Item(block, node) => self.item_row(ui, rect, (block, node), busy, out),
        }
    }

    fn title_row(&self, ui: &mut Ui, rect: Rect, block: usize, busy: bool, out: &mut Output) {
        let p = theme::palette(ui);
        let b = &self.blocks[block];
        let indent = if b.parent.is_some() { 28.0 } else { 0.0 };
        if !b.certain {
            rail(ui, rect, indent);
        }
        let rect = rect.with_min_x(rect.left() + indent);
        let response = ui.interact(rect.with_min_x(rect.left() + 30.0), ui.scope_id().with("fold"), Sense::click());
        let size = text::size(b.bytes);
        let open = self.is_open(block);
        let count = if self.view == View::Duplicates {
            t("{n} copies").replace("{n}", &text::count(b.nodes.len() as u64))
        } else {
            String::new()
        };
        response.widget_info(|| {
            let label = format!("{}, {size}. {count}{}", b.title, b.note);
            let mut info = WidgetInfo::labeled(Role::DisclosureTriangle, true, label);
            info.selected = Some(open);
            info
        });
        let active = response.hovered() || response.has_focus();
        if active || b.part.is_some_and(|part| self.over == Some(part)) {
            ui.painter().rect_filled(rect, 2, p.hover);
        }
        if active {
            out.hot = b.part;
        }
        let shift = ui.input(|i| i.modifiers.shift);
        if response.clicked() {
            out.events.push(if shift && b.certain { Event::Range(Row::Title(block)) } else { Event::Fold(block) });
        }
        if response.has_focus() {
            out.focus = Some(Row::Title(block));
        }
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        // The user must select doubtful items one by one.
        if b.certain {
            let members = self.members(block);
            let on = members.iter().filter(|&&n| self.selection.covers(&self.tree, n)).count();
            let state = match on {
                0 => Check::Off,
                n if n == members.len() => Check::On,
                _ => Check::Some,
            };
            let label = t("Select {name}, {size}").replace("{size}", &size).replace("{name}", &b.title);
            let square = Rect::from_min_size(rect.min + vec2(0.0, 4.0), vec2(28.0, 28.0));
            let check = theme::check(ui, check_id(Row::Title(block)), !busy, state, &label, square);
            if check.has_focus() {
                out.focus = Some(Row::Title(block));
            }
            if check.clicked() && shift {
                out.events.push(Event::Range(Row::Title(block)));
            } else if check.clicked() {
                let nodes = if state == Check::On { b.nodes.iter().copied().chain(members).collect() } else { members };
                out.events.push(Event::Select(nodes, state != Check::On, Row::Title(block)));
            }
        }
        let x = rect.left() + 36.0;
        if let Some(part) = b.part {
            self.swatch(ui, pos2(x, rect.top() + 6.0), rect.height() - 12.0, part);
        }
        let x = if b.part.is_some() { x + SWATCH + 12.0 } else { x };
        let right = numbers(ui, rect.right_top() + vec2(0.0, 10.0), &size);
        let count = theme::line(ui, &count, TextStyle::Small, p.weak, 120.0);
        let count_x = right - count.size().x - 12.0;
        ui.painter().galley(pos2(count_x, rect.top() + 11.0), count, p.weak);
        // A triangle shows if the block is open.
        let c = pos2(x + 4.0, rect.top() + 18.0);
        let shape = if open {
            vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
        } else {
            vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
        };
        ui.painter().add(Shape::convex_polygon(shape, p.weak, Stroke::NONE));
        let title = theme::line(ui, &b.title, TextStyle::Body, p.text, count_x - x - 26.0);
        ui.painter().galley(pos2(x + 14.0, rect.top() + 9.0), title, p.text);
        if !b.note.is_empty() {
            let text = note(ui, &b.note, rect.width() + indent);
            ui.painter().galley(pos2(x, rect.top() + 31.0), text, p.weak);
        }
        theme::focus_ring(ui, &response);
        response.on_hover_cursor(CursorIcon::PointingHand);
    }

    fn item_row(&self, ui: &mut Ui, rect: Rect, (block, node): (usize, NodeId), busy: bool, out: &mut Output) {
        let p = theme::palette(ui);
        let b = &self.blocks[block];
        let plain = b.title.is_empty();
        let indent = if plain {
            0.0
        } else if b.parent.is_some() {
            56.0
        } else {
            28.0
        };
        if !b.certain {
            rail(ui, rect, if b.parent.is_some() { 28.0 } else { 0.0 });
        }
        let rect = rect.with_min_x(rect.left() + indent);
        let name = self.name(node);
        let size = text::size(self.tree.size(node));
        let is_dir = self.tree.is_dir(node);

        let part = if plain { self.parts.iter().position(|&(_, n)| n == Some(node)) } else { b.part };
        let row = Row::Item(block, node);
        let target = rect.with_min_x(rect.left() + 30.0);
        let acts = !busy && (is_dir || self.is_local());
        let response =
            ui.interact(target, ui.scope_id().with("open"), if busy { Sense::hover() } else { Sense::click() });
        response.widget_info(|| WidgetInfo::labeled(Role::Button, acts, format!("{name}, {size}")));
        let active = response.hovered() || response.has_focus();
        let over = plain && self.over.is_some_and(|over| part.is_some_and(|p| p.min(self.ribbon.parts()) == over));
        if active || over {
            ui.painter().rect_filled(rect, 2, p.hover);
        }
        if active {
            out.hot = part;
        }
        let shift = ui.input(|i| i.modifiers.shift);
        if response.clicked() {
            match () {
                _ if shift => out.events.push(Event::Range(row)),
                _ if is_dir => out.events.push(Event::Enter(node)),
                _ if acts => out.events.push(Event::Finder(node)),
                _ => {}
            }
        }
        if response.gained_focus() {
            response.scroll_to_me(None);
        }

        let covered = self.selection.covers(&self.tree, node);
        let inherited = self.selection.inherits(&self.tree, node);
        let last = self.view == View::Duplicates
            && !covered
            && b.nodes.iter().all(|&n| n == node || self.selection.covers(&self.tree, n));
        let square = Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(28.0, 28.0));
        let label = t("Select {name}, {size}").replace("{size}", &size).replace("{name}", &name);
        let state = if covered { Check::On } else { Check::Off };
        let check = theme::check(ui, check_id(row), !busy && !inherited && !last, state, &label, square);
        if check.clicked() {
            out.events.push(if shift { Event::Range(row) } else { Event::Select(vec![node], !covered, row) });
        }
        if response.has_focus() || check.has_focus() {
            out.focus = Some(row);
        }

        let mut x = rect.left() + 36.0;
        if let Some(part) = part.filter(|_| plain) {
            self.swatch(ui, pos2(x, rect.top() + 3.0), rect.height() - 6.0, part);
            x += SWATCH + 12.0;
        }
        let places = self.view != View::Map;
        let y = if places { rect.top() + 5.0 } else { rect.top() + 6.0 };
        let right = numbers(ui, pos2(rect.right(), y + 1.0), &size);
        let shown = if is_dir { format!("{name}/") } else { name };
        let shown = theme::line(ui, &shown, TextStyle::Body, p.text, right - x - 12.0);
        ui.painter().galley(pos2(x, y), shown, p.text);
        let path = self.tree.path(node);
        if places {
            let parent = text::safe(path.parent().unwrap_or(Path::new("")));
            let hint = if last { t("The last copy stays") } else { &parent };
            let parent = theme::line(ui, hint, TextStyle::Small, p.weak, right - x - 12.0);
            ui.painter().galley(pos2(x, y + 19.0), parent, p.weak);
        }
        theme::focus_ring(ui, &response);
        let action = match is_dir {
            true => t("Click to open it in the map"),
            false => t("Click to show it in Finder"),
        };
        if response.hovered() {
            let response =
                response.on_hover_text(format!("{}\n{}", text::safe(path), if acts { action } else { "" }).trim_end());
            response.on_hover_cursor(CursorIcon::PointingHand);
        }
    }

    /// The color of a part, in the list.
    fn swatch(&self, ui: &Ui, min: Pos2, height: f32, part: usize) {
        let mut color = self.ribbon.color(part);
        let part = part.min(self.ribbon.parts());
        if self.over.or(self.hot).is_some_and(|hot| hot.min(self.ribbon.parts()) != part) {
            color = color.lerp_to_gamma(pixels::BLACK, 0.45);
        }
        let selected = self.selected.get(part) == Some(&true);
        theme::swatch(ui, Rect::from_min_size(min, vec2(SWATCH, height)), selected, color);
    }

    fn selection_bar(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top() + 4.0, Stroke::new(1.0, p.line));
        ui.add_space(14.0);
        if let State::Work { task, items } = &self.removal {
            ui.horizontal_wrapped(|ui| {
                ui.label(removal::status_text(items));
                if !self.is_local() {
                    theme::weak(ui, t("The current removal continues on the other computer if you close RonusDisk."));
                    return;
                }
                let stop = !task.progress.cancel.load(Relaxed);
                if ui.add_enabled_ui(stop, |ui| theme::button(ui, t("Stop")).clicked()).inner {
                    task.progress.cancel.store(true, Relaxed);
                }
            });
            return;
        }
        if self.removal.is_removing() {
            ui.label(t("Updating the list…"));
            return;
        }
        if let Some(notice) = &self.notice {
            ui.add(Label::new(RichText::new(notice).color(p.accent).small()).wrap());
            if self.selection.top().is_empty() {
                return;
            }
        }
        let n = self.selection.top().len();
        ui.horizontal(|ui| {
            let text = if n == 1 { t("1 item · {size}") } else { t("{n} items · {size}") };
            let text =
                text.replace("{n}", &text::count(n as u64)).replace("{size}", &text::size(self.selection.bytes()));
            ui.label(RichText::new(text).color(p.text));
            let busy = self.removal.is_busy();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::primary(ui, !busy, t("Remove…")).clicked() {
                    self.check_removal(ui.ctx());
                }
                if !busy && theme::link(ui, t("Clear")).clicked() {
                    self.selection.clear();
                    self.notice = None;
                    self.mark();
                }
            });
        });
    }

    fn check_removal(&mut self, ctx: &Context) {
        let nodes: HashSet<_> = self.selection.top().iter().copied().collect();
        if nodes.is_empty() {
            self.removal = State::Idle;
            return;
        }
        let mut copies = HashMap::new();
        for set in self.duplicates.ready().into_iter().flatten().filter(|s| s.iter().any(|n| nodes.contains(n))) {
            let stays = |n: &&NodeId| !self.tree.is_removed(**n) && !self.selection.covers(&self.tree, **n);
            let stay = Arc::new(set.iter().filter(stays).map(|&n| self.tree.item(n)).collect::<Vec<_>>());
            copies.extend(set.iter().filter(|n| nodes.contains(n)).map(|&n| (n, stay.clone())));
        }
        let (source, top) = (&self.target.source, self.selection.top());
        self.removal = State::check(ctx, &self.engine, source, &self.tree, top, &copies);
    }

    /// The steps of the removal.
    fn remove(&mut self, ctx: &Context, motion: Motion) -> Option<Action> {
        let mut action = None;
        self.removal = match std::mem::take(&mut self.removal) {
            State::Check(task) => match task.poll() {
                None => State::Check(task),
                Some(None) => State::Idle,
                Some(Some(items)) => {
                    let sets = self.duplicates.ready().into_iter().flatten();
                    let gone = |set: &&Vec<NodeId>| {
                        let mut left = set.iter().filter(|&&n| !self.tree.is_removed(n)).peekable();
                        left.peek().is_some() && left.all(|&n| self.selection.covers(&self.tree, n))
                    };
                    State::Confirm { items, last_copies: sets.filter(gone).count(), accepted: false, shown: false }
                }
            },
            State::Confirm { items, last_copies, mut accepted, mut shown } => {
                match removal::confirm(ctx, &items, last_copies, &mut accepted, &mut shown) {
                    Answer::Remove => State::work(ctx, &self.engine, &self.target.source, items),
                    Answer::Close => State::Idle,
                    _ => State::Confirm { items, last_copies, accepted, shown },
                }
            }
            State::Work { task, items } => {
                ctx.request_repaint_after(Duration::from_millis(50));
                match task.poll() {
                    None => State::Work { task, items },
                    Some(results) => {
                        action = Some(Action::Refresh);
                        let results = results.unwrap_or_else(|| State::unknown(&items));
                        State::Finish { results, items, since: motion.now }
                    }
                }
            }
            State::Finish { items, results, since } => {
                // The other searches use the tree. They start again when the user opens their view.
                self.duplicates.stop();
                self.cleanup.stop();
                self.large.stop();
                self.apps.stop();
                self.leftovers.stop();
                let cold = motion.still || (!self.ribbon.eating && motion.now - since > LEVEL_SECONDS);
                match Arc::get_mut(&mut self.tree).filter(|_| cold) {
                    None => {
                        ctx.request_repaint_after(Duration::from_millis(30));
                        State::Finish { items, results, since }
                    }
                    Some(tree) => {
                        for (item, _) in items.iter().zip(&results).filter(|(_, r)| r.is_ok()) {
                            tree.remove(item.node);
                        }
                        self.selection.refresh(tree);
                        while let Some(parent) = self.tree.parent(self.dir).filter(|_| self.tree.is_removed(self.dir)) {
                            self.dir = parent;
                        }
                        self.rebuild(false);
                        self.ribbon.grow();
                        State::report(&items, results)
                    }
                }
            }
            state @ State::Report { .. } => match removal::report(ctx, &state) {
                Answer::Close => State::Idle,
                Answer::Rescan => {
                    let trash = matches!(state, State::Report { trashed: 1.., .. });
                    let view = if trash { View::CleanUp } else { self.view };
                    action = Some(Action::Scan(self.target.clone(), view));
                    State::Idle
                }
                _ => state,
            },
            State::Idle => State::Idle,
        };
        action
    }
}

/// The width of the color of an item in the list.
const SWATCH: f32 = 22.0;

/// A checkbox keeps its ID while the list scrolls.
fn check_id(row: Row) -> Id {
    Id::unique(match row {
        Row::Doubtful => ("check", 0, 0),
        Row::Title(block) => ("check", block, NodeId::MAX),
        Row::Item(block, node) => ("check", block, node),
    })
}

const DOUBTFUL: &str = "Open and examine each item before you select it. RonusDisk cannot know if you need it.";

/// If the search is in progress, and if it failed.
fn state<T>(lazy: &Lazy<T>) -> (bool, bool) {
    (matches!(lazy, Lazy::Idle | Lazy::Loading(_)), matches!(lazy, Lazy::Failed))
}

fn note(ui: &Ui, text: &str, width: f32) -> Arc<Galley> {
    let font = TextStyle::Small.resolve(ui.style());
    ui.painter().layout(text.into(), font, Color32::PLACEHOLDER, (width - 76.0).max(120.0))
}

/// The dotted line next to items that the user must examine.
fn rail(ui: &Ui, rect: Rect, indent: f32) {
    let color = theme::palette(ui).accent;
    for i in 0..(rect.height() / 6.0) as usize {
        let min = rect.min + vec2(indent, i as f32 * 6.0 + 1.0);
        ui.painter().rect_filled(Rect::from_min_size(min, vec2(2.0, 2.0)), 0, color);
    }
}

/// A size at the right side. The result is its left side.
fn numbers(ui: &Ui, right: Pos2, text: &str) -> f32 {
    let p = theme::palette(ui);
    let galley = theme::line(ui, text, TextStyle::Monospace, p.text, 120.0);
    let x = right.x - galley.size().x;
    ui.painter().galley(pos2(x, right.y), galley, p.text);
    x
}

fn open(args: &[&Path]) {
    // `open` shows its own error to the user.
    if let Ok(mut child) = Command::new("/usr/bin/open").args(args).spawn() {
        std::thread::spawn(move || child.wait());
    }
}
