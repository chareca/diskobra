//! The removal of the selected items: confirmation, work and result.

use super::results::show_in_finder;
use super::theme;
use super::{Engine, Task, complete_log, failure, text};
use eframe::egui::*;
use engine::i18n::t;
use engine::remove::Removal;
use engine::{NodeId, Source, Tree};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

pub struct Item {
    pub node: NodeId,
    found: engine::Item,
    pub bytes: u64,
    kind: Removal,
    /// For each duplicate file in this item: the copies that stay.
    copies: Vec<Copies>,
    /// Why the user can need this item, or an item in it.
    risks: Vec<String>,
    status: AtomicU8,
}

const WAITING: u8 = 0;
const REMOVED: u8 = 1;
const FAILED: u8 = 2;
/// The removal did not start, because no unchanged copy of a duplicate file stays.
const KEPT: u8 = 3;

pub type Copies = Arc<[engine::Item]>;

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    /// A network share can be slow to tell the type of removal.
    Check(Task<Vec<Item>>),
    Confirm {
        items: Vec<Item>,
        last_copies: usize,
        accepted: bool,
        shown: bool,
    },
    Work {
        task: Task<Vec<io::Result<()>>>,
        items: Arc<Vec<Item>>,
    },
    /// The cells go out, and the app reads the free space. `since` is the start of this state.
    Finish {
        items: Arc<Vec<Item>>,
        results: Vec<io::Result<()>>,
        since: f64,
    },
    Report {
        removed: usize,
        bytes: u64,
        trashed: u64,
        stopped: usize,
        /// An item with an error is possibly removed, or a part of it.
        uncertain: bool,
        errors: Vec<(PathBuf, String)>,
    },
}

pub enum Answer {
    Nothing,
    Remove,
    Close,
    Rescan,
}

impl Item {
    pub fn is_removed(&self) -> bool {
        self.status.load(Relaxed) == REMOVED
    }

    pub fn is_waiting(&self) -> bool {
        self.status.load(Relaxed) == WAITING
    }
}

/// The text next to the number of removed bytes. Items in the Trash still use their space.
pub fn unit_text(items: &[Item]) -> &'static str {
    let trash = items.iter().filter(|i| i.kind == Removal::Trash).count();
    match trash {
        0 => t("{unit} deleted"),
        n if n == items.len() => t("{unit} moved to the Trash"),
        _ => t("{unit} removed"),
    }
}

/// How many items the app removed, and how many errors there are.
pub fn status_text(items: &[Item]) -> String {
    // The worker can change a status at any time, so this function reads each one only one time.
    let (mut removed, mut errors) = (0, 0);
    for item in items {
        match item.status.load(Relaxed) {
            REMOVED => removed += 1,
            FAILED | KEPT => errors += 1,
            _ => {}
        }
    }
    let text = match errors {
        0 => t("Removing: {done} of {all}"),
        1 => t("Removing: {done} of {all}. 1 error."),
        _ => t("Removing: {done} of {all}. {errors} errors."),
    };
    text.replace("{done}", &text::count(removed as u64))
        .replace("{all}", &text::count(items.len() as u64))
        .replace("{errors}", &text::count(errors as u64))
}

/// The connection to a host stopped, so nobody knows if the host removed the item.
fn is_lost(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::TimedOut | io::ErrorKind::InvalidData)
}

pub const SYNCED: &str = "It is in the cloud. The removal also deletes it on your other devices.";

impl State {
    pub fn check(
        ctx: &Context,
        engine: &Engine,
        source: &Source,
        tree: &Tree,
        nodes: &[NodeId],
        copies: &HashMap<NodeId, Vec<Copies>>,
        risks: &HashMap<NodeId, BTreeSet<&str>>,
    ) -> Self {
        let risks = |n| risks.get(&n).into_iter().flatten().map(text::safe).collect::<Vec<_>>();
        let items: Vec<_> = nodes
            .iter()
            .map(|&n| (n, tree.item(n), tree.size(n), copies.get(&n).cloned().unwrap_or_default(), risks(n)))
            .collect();
        let (removal, source) = (engine.removal, source.clone());
        Self::Check(Task::start(ctx, move |_| {
            items
                .into_iter()
                .map(|(node, found, bytes, copies, mut risks)| {
                    let synced = text::safe(t(SYNCED));
                    // This can read the disk.
                    let is_local = matches!(source, Source::Local(_));
                    if is_local && !risks.contains(&synced) && engine::is_synced(&found.path) {
                        risks.push(synced);
                    }
                    let kind = removal(&source, &found.path);
                    Item { node, kind, found, bytes, copies, risks, status: AtomicU8::new(WAITING) }
                })
                .collect()
        }))
    }

    /// Removes the items in sequence.
    pub fn work(ctx: &Context, engine: &Engine, source: &Source, items: Vec<Item>) -> Self {
        let items = Arc::new(items);
        let (remove, is_unchanged) = (engine.remove, engine.is_unchanged);
        let (source, list) = (source.clone(), items.clone());
        let task = Task::start(ctx, move |progress| {
            // The events of this removal come after the event of its scan.
            complete_log();
            let mut results = Vec::new();
            for item in list.iter() {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                // The search for duplicates can be old.
                let safe = item.copies.iter().all(|c| c.iter().any(|copy| is_unchanged(&source, copy)));
                let result = if safe {
                    remove(&source, &item.found, item.kind)
                } else {
                    let reason = "Diskobra did not find an unchanged copy of a duplicate file. Thus it kept this item.";
                    engine::log::event("remove_duplicate", &item.found.path.to_string_lossy(), "refused", reason);
                    Err(io::Error::other(reason))
                };
                let status = match result {
                    Ok(()) => REMOVED,
                    Err(_) if safe => FAILED,
                    Err(_) => KEPT,
                };
                item.status.store(status, Relaxed);
                // If the connection stopped, the host can still remove this item. Do not start the next one.
                let lost = matches!(&result, Err(e) if is_lost(e) || e.kind() == io::ErrorKind::NotConnected);
                results.push(result);
                if lost && matches!(source, Source::Remote(..)) {
                    break;
                }
            }
            results
        });
        Self::Work { task, items }
    }

    /// The results after a panic. The app knows only which items are gone.
    pub fn unknown(items: &[Item]) -> Vec<io::Result<()>> {
        let error = || io::Error::other("The removal stopped because of an internal error. Scan again.");
        items.iter().map(|item| if item.is_removed() { Ok(()) } else { Err(error()) }).collect()
    }

    /// The tree does not agree with the disk.
    pub fn is_removing(&self) -> bool {
        matches!(self, Self::Work { .. } | Self::Finish { .. })
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    /// The items of a removal in progress.
    pub fn items(&self) -> &[Item] {
        match self {
            Self::Work { items, .. } | Self::Finish { items, .. } => items,
            _ => &[],
        }
    }

    pub fn report(items: &[Item], results: Vec<io::Result<()>>) -> Self {
        let (mut removed, mut bytes, mut trashed, mut errors) = (0, 0, 0, Vec::new());
        let mut uncertain = false;
        let stopped = items.len() - results.len();
        for (item, result) in items.iter().zip(results) {
            match result {
                Ok(()) => {
                    removed += 1;
                    bytes += item.bytes;
                    trashed += if item.kind == Removal::Trash { item.bytes } else { 0 };
                }
                Err(error) => {
                    let mut text = failure(&error);
                    // An error for a directory can come after the engine removed a part. The app does not know the result
                    // of a lost connection, or of an item without a status after a panic.
                    let (is_dir, status) = (item.found.is_dir, item.status.load(Relaxed));
                    let part = is_dir && item.kind == Removal::Permanent && status != KEPT;
                    if part || is_lost(&error) || status == WAITING {
                        uncertain = true;
                        let note = if is_dir {
                            t("A part of this item is possibly removed.")
                        } else {
                            t("This item is possibly removed.")
                        };
                        text = format!("{text}\n{note}");
                    }
                    errors.push((item.found.path.clone(), text));
                }
            }
        }
        Self::Report { removed, bytes, trashed, stopped, uncertain, errors }
    }
}

fn items_text(n: usize, bytes: u64) -> String {
    let text = if n == 1 { t("1 item, {size}") } else { t("{n} items, {size}") };
    text.replace("{n}", &text::count(n as u64)).replace("{size}", &text::size(bytes))
}

/// Draws the icon of an app. The result is false if the item is not an app.
type Paint<'a> = &'a dyn Fn(&Ui, NodeId, Pos2, f32) -> bool;

/// The items of one type of removal. The result is their number.
fn part(ui: &mut Ui, items: &[Item], kind: Removal, title: &str, note: &str, icon: Paint) -> usize {
    let part: Vec<_> = items.iter().filter(|i| i.kind == kind).collect();
    if part.is_empty() {
        return 0;
    }
    let p = theme::palette(ui);
    ui.add_space(6.0);
    let total = items_text(part.len(), part.iter().map(|i| i.bytes).sum());
    ui.label(RichText::new(format!("{title}: {total}")).color(p.text));
    theme::weak(ui, note);
    Frame::new().stroke(Stroke::new(1.0, p.line)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let height = ui.text_style_height(&TextStyle::Small).max(18.0);
        let area = ScrollArea::vertical().id_salt(title).max_height(128.0).auto_shrink([false, true]);
        area.show_rows(ui, height, part.len(), |ui, range| {
            for item in &part[range] {
                let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let path = text::safe(&item.found.path);
                row.widget_info(|| {
                    let mark = if item.risks.is_empty() { "" } else { t("Risky") };
                    WidgetInfo::labeled(Role::Label, true, format!("{path}, {} {mark}", text::size(item.bytes)))
                });
                let size = theme::line(ui, &text::size(item.bytes), TextStyle::Small, p.weak, 90.0);
                // The name is first, because the end of a long path is not visible.
                let left = if icon(ui, item.node, rect.left_center() + vec2(9.0, 0.0), 18.0) { 24.0 } else { 0.0 };
                let mut end = rect.right() - size.size().x - 12.0;
                if !item.risks.is_empty() {
                    end = theme::risky(ui, pos2(end, rect.top())) - 8.0;
                }
                let width = end - rect.left() - left;
                let name = text::safe(item.found.path.file_name().unwrap_or(item.found.path.as_os_str()));
                let name = theme::line(ui, &name, TextStyle::Small, p.text, width);
                let rest = width - name.size().x - 8.0;
                ui.painter().galley(pos2(rect.right() - size.size().x, rect.top()), size, p.weak);
                if let Some(parent) = item.found.path.parent().filter(|_| rest > 40.0) {
                    let parent = theme::line(ui, &text::safe(parent), TextStyle::Small, p.weak, rest);
                    ui.painter().galley(pos2(rect.left() + left + name.size().x + 8.0, rect.top()), parent, p.weak);
                }
                ui.painter().galley(rect.min + vec2(left, 0.0), name, p.text);
                row.on_hover_text([path].iter().chain(&item.risks).cloned().collect::<Vec<_>>().join("\n"));
            }
        });
    });
    part.len()
}

fn dialog<R>(ctx: &Context, dark: u8, content: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(22);
    let modal = Modal::new(Id::unique("removal")).frame(frame).backdrop_color(Color32::from_black_alpha(dark)).show(
        ctx,
        |ui| {
            ui.set_width((ctx.content_rect().width() - 90.0).min(520.0));
            ui.set_max_height(ctx.content_rect().height() - 90.0);
            let area = ScrollArea::vertical().id_salt("dialog").max_height(ctx.content_rect().height() - 90.0);
            // The margin is for the focus rings.
            area.content_margin(4).show(ui, content).inner
        },
    );
    let close = modal.should_close();
    (modal.inner, close)
}

pub fn confirm(
    ctx: &Context,
    items: &[Item],
    last_copies: usize,
    accepted: &mut bool,
    shown: &mut bool,
    icon: Paint,
) -> Answer {
    let (answer, close) = dialog(ctx, 150, |ui| {
        let bytes = items.iter().map(|i| i.bytes).sum();
        let title = if items.len() == 1 { t("Remove 1 item, {size}?") } else { t("Remove {n} items, {size}?") };
        ui.heading(title.replace("{n}", &text::count(items.len() as u64)).replace("{size}", &text::size(bytes)));
        let trash = part(
            ui,
            items,
            Removal::Trash,
            t("Move to Trash"),
            t("The items use the same space until you empty the Trash."),
            icon,
        );
        let folders = items.iter().any(|item| item.kind == Removal::Permanent && item.found.is_dir);
        let note = if folders {
            t("The removal is immediate, without the Trash. New files in these folders are also deleted.")
        } else {
            t("The removal is immediate, without the Trash.")
        };
        let permanent = part(ui, items, Removal::Permanent, t("Delete permanently"), note, icon);
        let mut risks: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
        for item in items {
            item.risks.iter().for_each(|reason| risks.entry(reason).or_default().push(item));
        }
        for (reason, items) in risks {
            // The reason is visible, not only below the pointer.
            let name = text::safe(items[0].found.path.file_name().unwrap_or_default());
            let text = match items.len() {
                1 => t("Risky: {name}. {reason}"),
                2 => t("Risky: {name} and 1 more. {reason}"),
                _ => t("Risky: {name} and {n} more. {reason}"),
            };
            let text = text.replace("{n}", &text::count(items.len() as u64 - 1)).replace("{reason}", reason);
            ui.add(Label::new(RichText::new(text.replace("{name}", &name)).small()).wrap());
        }
        if last_copies > 0 {
            ui.add_space(4.0);
            let text = if last_copies == 1 {
                t("This also removes all the copies of 1 duplicate file, because you selected the folders around them.")
            } else {
                t(
                    "This also removes all the copies of {n} duplicate files, because you selected the folders around them.",
                )
            };
            let text = text.replace("{n}", &text::count(last_copies as u64));
            ui.add(Label::new(RichText::new(text).color(theme::palette(ui).accent)).wrap());
        }
        if permanent > 0 {
            ui.add_space(4.0);
            let text = if permanent == 1 {
                t("I understand that 1 item is deleted permanently and that I cannot get it back.")
            } else {
                t("I understand that {n} items are deleted permanently and that I cannot get them back.")
            };
            let text = text.replace("{n}", &text::count(permanent as u64));
            ui.add(Checkbox::new(accepted, text));
        }
        if engine::log::failed() {
            theme::weak(ui, t("Diskobra could not write its log. This removal is possibly not in it."));
        }
        ui.add_space(10.0);
        let mut answer = Answer::Nothing;
        ui.horizontal_wrapped(|ui| {
            let cancel = theme::safe(ui, t("Cancel"));
            if !*shown {
                cancel.request_focus();
                *shown = true;
            }
            if cancel.clicked() {
                answer = Answer::Close;
            }
            let action = match (trash, permanent) {
                (_, 0) => t("Move to Trash"),
                (0, _) => t("Delete permanently"),
                _ => t("Move to Trash and delete"),
            };
            let remove = ui.add_enabled_ui(permanent == 0 || *accepted, |ui| theme::button(ui, action)).inner;
            if remove.clicked() {
                answer = Answer::Remove;
            }
        });
        answer
    });
    if close { Answer::Close } else { answer }
}

pub fn report(ctx: &Context, state: &State, local: bool) -> Answer {
    let State::Report { removed, bytes, trashed, stopped, uncertain, errors } = state else { return Answer::Nothing };
    let (answer, close) = dialog(ctx, 70, |ui| {
        let p = theme::palette(ui);
        let title = match removed {
            0 if *uncertain => t("No removal is confirmed").into(),
            0 => t("Nothing was removed").into(),
            1 => t("Removed 1 item, {size}").replace("{size}", &text::size(*bytes)),
            n => t("Removed {n} items, {size}")
                .replace("{n}", &text::count(*n as u64))
                .replace("{size}", &text::size(*bytes)),
        };
        ui.heading(title);
        if *trashed > 0 {
            let text = t("The Trash still uses {size}. Scan again to see the Trash and to empty it.");
            ui.add(Label::new(text.replace("{size}", &text::size(*trashed))).wrap());
        }
        if *stopped > 0 {
            let text = if *stopped == 1 {
                t("The removal stopped before 1 item.")
            } else {
                t("The removal stopped before {n} items.")
            };
            ui.label(text.replace("{n}", &text::count(*stopped as u64)));
        }
        if *uncertain && !local {
            let text = t("The other computer can still be at work on this item. Wait a moment before you scan again.");
            ui.add(Label::new(text).wrap());
        }
        if !errors.is_empty() {
            let text = if errors.len() == 1 {
                t("1 item was not removed, or not completely:")
            } else {
                t("{n} items were not removed, or not completely:")
            };
            ui.label(RichText::new(text.replace("{n}", &text::count(errors.len() as u64))).color(p.accent));
            if local {
                let text = t(
                    "These items stay on this Mac. If an administrator must remove one, do it in Finder: it can ask for the password.",
                );
                ui.add(Label::new(text).wrap());
            }
            ScrollArea::vertical().id_salt("errors").max_height(180.0).show(ui, |ui| {
                // The first errors are sufficient to find the cause. The log has all of them.
                for (path, error) in errors.iter().take(200) {
                    ui.add(Label::new(text::safe(path)).wrap());
                    theme::weak(ui, error);
                    if local {
                        let name = text::safe(path.file_name().unwrap_or_default());
                        let label = t("Show {name} in Finder").replace("{name}", &name);
                        let button = theme::link(ui, t("Show in Finder"));
                        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                        if button.clicked() {
                            show_in_finder(path);
                        }
                    }
                }
                if errors.len() > 200 {
                    ui.label(t("The log has {n} more items.").replace("{n}", &text::count(errors.len() as u64 - 200)));
                }
            });
        }
        ui.add_space(10.0);
        let mut answer = Answer::Nothing;
        ui.horizontal_wrapped(|ui| {
            // After an uncertain removal, the list can show items that are gone. Only a new scan corrects it.
            if !uncertain && theme::safe(ui, t("Done")).clicked() {
                answer = Answer::Close;
            }
            let rescan = if *trashed > 0 { t("Scan again and show the Trash") } else { t("Scan again") };
            let button = if *uncertain { theme::safe } else { theme::button };
            if (*trashed > 0 || !errors.is_empty()) && button(ui, rescan).clicked() {
                answer = Answer::Rescan;
            }
        });
        answer
    });
    match close {
        true if *uncertain => Answer::Rescan,
        true => Answer::Close,
        false => answer,
    }
}
