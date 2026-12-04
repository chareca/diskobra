//! The removal of the selected items: confirmation, work and result.

use super::theme;
use super::{Engine, Task, failure, text};
use eframe::egui::*;
use ronus::i18n::t;
use ronus::remove::Removal;
use ronus::{NodeId, Source, Tree};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

pub struct Item {
    pub node: NodeId,
    path: PathBuf,
    bytes: u64,
    kind: Removal,
}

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
        done: Vec<f64>,
    },
    Finish {
        items: Arc<Vec<Item>>,
        results: Vec<io::Result<()>>,
        done: Vec<f64>,
    },
    Report {
        removed: usize,
        bytes: u64,
        trashed: u64,
        stopped: usize,
        errors: Vec<(PathBuf, String)>,
    },
}

pub enum Answer {
    Nothing,
    Remove,
    Close,
    Rescan,
}

impl State {
    pub fn check(ctx: &Context, engine: &Engine, source: &Source, tree: &Tree, nodes: &[NodeId]) -> Self {
        let items: Vec<_> = nodes.iter().map(|&n| (n, tree.path(n), tree.size(n))).collect();
        let (removal, source) = (engine.removal, source.clone());
        Self::Check(Task::start(ctx, move |_| {
            items
                .into_iter()
                .map(|(node, path, bytes)| Item { node, kind: removal(&source, &path), path, bytes })
                .collect()
        }))
    }

    /// Removes the items in sequence. `Progress::files` is the number of completed items.
    pub fn work(ctx: &Context, engine: &Engine, source: &Source, items: Vec<Item>) -> Self {
        let items = Arc::new(items);
        let (remove, source, list) = (engine.remove, source.clone(), items.clone());
        let task = Task::start(ctx, move |progress| {
            let mut results = Vec::new();
            for item in list.iter() {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                results.push(remove(&source, &item.path, item.kind));
                progress.files.fetch_add(1, Relaxed);
            }
            results
        });
        Self::Work { task, items, done: Vec::new() }
    }

    /// The results after a panic: nobody knows which items are complete.
    pub fn unknown(items: &[Item]) -> Vec<io::Result<()>> {
        let error = || Err(io::Error::other("The removal stopped because of an internal error. Scan again."));
        items.iter().map(|_| error()).collect()
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    /// The items of which the cells cool down, and the time of their removal.
    pub fn cooling(&self) -> impl Iterator<Item = (NodeId, f64)> {
        let (items, done) = match self {
            Self::Work { items, done, .. } | Self::Finish { items, done, .. } => (&items[..], &done[..]),
            _ => (&[][..], &[][..]),
        };
        items.iter().map(|i| i.node).zip(done.iter().copied())
    }

    pub fn report(items: &[Item], results: Vec<io::Result<()>>) -> Self {
        let (mut removed, mut bytes, mut trashed, mut errors) = (0, 0, 0, Vec::new());
        let stopped = items.len() - results.len();
        for (item, result) in items.iter().zip(results) {
            match result {
                Ok(()) => {
                    removed += 1;
                    bytes += item.bytes;
                    trashed += if item.kind == Removal::Trash { item.bytes } else { 0 };
                }
                Err(error) => errors.push((item.path.clone(), failure(&error))),
            }
        }
        Self::Report { removed, bytes, trashed, stopped, errors }
    }
}

fn items_text(n: usize, bytes: u64) -> String {
    let text = if n == 1 { t("1 item, {size}") } else { t("{n} items, {size}") };
    text.replace("{n}", &text::count(n as u64)).replace("{size}", &text::size(bytes))
}

/// The items of one type of removal. The result is their number.
fn part(ui: &mut Ui, items: &[Item], kind: Removal, title: &str, note: &str) -> usize {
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
        let height = ui.text_style_height(&TextStyle::Small);
        let area = ScrollArea::vertical().id_salt(title).max_height(128.0).auto_shrink([false, true]);
        area.show_rows(ui, height, part.len(), |ui, range| {
            for item in &part[range] {
                let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let path = text::safe(&item.path);
                row.widget_info(|| {
                    WidgetInfo::labeled(Role::Label, true, format!("{path}, {}", text::size(item.bytes)))
                });
                let size = theme::line(ui, &text::size(item.bytes), TextStyle::Small, p.weak, 90.0);
                // The name is first, because the end of a long path is not visible.
                let width = rect.width() - size.size().x - 12.0;
                let name = text::safe(item.path.file_name().unwrap_or(item.path.as_os_str()));
                let name = theme::line(ui, &name, TextStyle::Small, p.text, width);
                let rest = width - name.size().x - 8.0;
                ui.painter().galley(pos2(rect.right() - size.size().x, rect.top()), size, p.weak);
                if let Some(parent) = item.path.parent().filter(|_| rest > 40.0) {
                    let parent = theme::line(ui, &text::safe(parent), TextStyle::Small, p.weak, rest);
                    ui.painter().galley(pos2(rect.left() + name.size().x + 8.0, rect.top()), parent, p.weak);
                }
                ui.painter().galley(rect.min, name, p.text);
                row.on_hover_text(path);
            }
        });
    });
    part.len()
}

fn dialog<R>(ctx: &Context, content: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(22);
    let modal =
        Modal::new(Id::unique("removal")).frame(frame).backdrop_color(Color32::from_black_alpha(150)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 90.0).min(520.0));
            let area = ScrollArea::vertical().id_salt("dialog").max_height(ctx.content_rect().height() - 90.0);
            // The margin is for the focus rings.
            area.content_margin(4).show(ui, content).inner
        });
    let close = modal.should_close();
    (modal.inner, close)
}

pub fn confirm(ctx: &Context, items: &[Item], last_copies: usize, accepted: &mut bool, shown: &mut bool) -> Answer {
    let (answer, close) = dialog(ctx, |ui| {
        let bytes = items.iter().map(|i| i.bytes).sum();
        let title = if items.len() == 1 { t("Remove 1 item, {size}?") } else { t("Remove {n} items, {size}?") };
        ui.heading(title.replace("{n}", &text::count(items.len() as u64)).replace("{size}", &text::size(bytes)));
        let trash = part(
            ui,
            items,
            Removal::Trash,
            t("Move to Trash"),
            t("The items use the same space until you empty the Trash."),
        );
        let permanent =
            part(ui, items, Removal::Permanent, t("Delete permanently"), t("These items do not go to the Trash."));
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

pub fn report(ctx: &Context, state: &State) -> Answer {
    let State::Report { removed, bytes, trashed, stopped, errors } = state else { return Answer::Nothing };
    let (answer, close) = dialog(ctx, |ui| {
        let p = theme::palette(ui);
        let title = match removed {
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
            let text = if *stopped == 1 { t("You stopped before 1 item.") } else { t("You stopped before {n} items.") };
            ui.label(text.replace("{n}", &text::count(*stopped as u64)));
        }
        if !errors.is_empty() {
            let text = if errors.len() == 1 {
                t("1 item was not removed, or not completely:")
            } else {
                t("{n} items were not removed, or not completely:")
            };
            ui.label(RichText::new(text.replace("{n}", &text::count(errors.len() as u64))).color(p.accent));
            ScrollArea::vertical().id_salt("errors").max_height(180.0).show(ui, |ui| {
                // The first errors are sufficient to find the cause. The log has all of them.
                for (path, error) in errors.iter().take(200) {
                    ui.add(Label::new(text::safe(path)).wrap());
                    theme::weak(ui, error);
                }
            });
        }
        ui.add_space(10.0);
        let mut answer = Answer::Nothing;
        ui.horizontal_wrapped(|ui| {
            if theme::safe(ui, t("Done")).clicked() {
                answer = Answer::Close;
            }
            let rescan = if *trashed > 0 { t("Scan again and show the Trash") } else { t("Scan again") };
            if (*trashed > 0 || !errors.is_empty()) && theme::button(ui, rescan).clicked() {
                answer = Answer::Rescan;
            }
        });
        answer
    });
    if close { Answer::Close } else { answer }
}
