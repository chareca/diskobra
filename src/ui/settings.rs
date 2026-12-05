//! The gear, and the settings that it opens.

use super::display::{self, Canvas, Motion};
use super::light::Light;
use super::pixels::BLACK;
use super::results::{open, show_in_finder};
use super::skin::{self, Preset, Skin};
use super::sprites::{self, Sprite};
use super::start::Start;
use super::{text, theme};
use eframe::egui::*;
use engine::i18n::t;
use std::path::Path;

#[derive(Clone, Copy, Default, PartialEq)]
enum Section {
    #[default]
    Appearance,
    Scan,
    Computers,
    Privacy,
    About,
}

const SECTIONS: [Section; 5] =
    [Section::Appearance, Section::Scan, Section::Computers, Section::Privacy, Section::About];

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Appearance => t("Appearance"),
            Self::Scan => t("Scan"),
            Self::Computers => t("Computers"),
            Self::Privacy => t("Privacy"),
            Self::About => t("About"),
        }
    }

    fn icon(self) -> Sprite {
        match self {
            Self::Appearance => sprites::HAT_ICON,
            Self::Scan => sprites::LENS_ICON,
            Self::Computers => sprites::SCREEN_ICON,
            Self::Privacy => sprites::LOCK_ICON,
            Self::About => sprites::INFO_ICON,
        }
    }
}

#[derive(Default)]
pub struct Settings {
    open: bool,
    /// The section gets the focus, because the user opened the settings with the keyboard.
    focus: bool,
    section: Section,
    light: Light,
}

/// Opens the settings from the menu of macOS.
pub fn request(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("open settings"), true));
    ctx.request_repaint();
}

/// The place of the gear, the same on all the screens. Other things keep it free.
pub fn gear_place(window: Rect) -> Rect {
    Rect::from_min_size(pos2(window.right() - 46.0, window.top() + 10.0), Vec2::splat(34.0))
}

/// The gear. When the user points to it, it turns one step and its cells go on. `black`: it is on the display.
pub fn gear(ui: &Ui, black: bool, motion: Motion) -> bool {
    let rect = gear_place(ui.max_rect());
    let response = ui.interact(rect, Id::unique("gear"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, t("Settings")));
    let p = theme::palette(ui);
    let dark = black || ui.visuals().dark_mode;
    let on = response.hovered() || response.has_focus();
    let color = match (on, dark) {
        (true, true) => motion.skin.cobra,
        (true, false) => p.accent,
        (false, true) => theme::ON_BLACK_WEAK,
        (false, false) => p.weak,
    };
    if on && dark {
        let light = epaint::Shadow { offset: [0, 0], blur: 16, spread: 0, color: color.gamma_multiply(0.4) };
        ui.painter().add(light.as_shape(rect.shrink(8.0), 8));
    }
    let gear = if on { sprites::GEAR_TURNED } else { sprites::GEAR };
    let size = if response.is_pointer_button_down_on() { 1.25 } else { 1.5 };
    sprites::icon(ui, gear, rect.center(), size, |_| color);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 3, Stroke::new(2.0, color), StrokeKind::Inside);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

impl Settings {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn show(&mut self, ctx: &Context, skin: &mut Skin, start: &mut Start, motion: Motion) {
        let menu = ctx.data_mut(|data| data.remove_temp::<bool>(Id::unique("open settings"))).is_some();
        if menu || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            (self.open, self.focus) = (true, !self.open);
        }
        if !self.open {
            return;
        }
        let old = *skin;
        let window = ctx.content_rect().size();
        let size = (window - vec2(24.0, 24.0)).min(vec2(820.0, 660.0));
        let frame = Frame::popup(&ctx.global_style()).inner_margin(0);
        let modal = Modal::new(Id::unique("settings")).frame(frame).backdrop_color(Color32::from_black_alpha(110));
        let modal = modal.show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            self.panel(ui, rect, skin, start, motion)
        });
        if modal.inner || modal.should_close() {
            self.open = false;
        }
        if *skin != old {
            *skin = skin.legible();
            if skin.theme != old.theme {
                ctx.set_theme(skin.theme);
            }
        }
    }

    /// True if the user closes the settings.
    fn panel(&mut self, ui: &mut Ui, rect: Rect, skin: &mut Skin, start: &mut Start, motion: Motion) -> bool {
        let p = theme::palette(ui);
        let line = Stroke::new(1.0, p.line);
        let (bar, rest) = rect.split_top_bottom_at_y(rect.top() + 48.0);
        let wide = rect.width() >= 600.0;
        // A narrow window shows only the icons of the sections.
        let title = if wide { t("Settings").into() } else { format!("{} · {}", t("Settings"), self.section.title()) };
        let title = theme::line(ui, &title, TextStyle::Body, p.text, bar.width() - 80.0);
        ui.painter().galley(pos2(bar.left() + 20.0, bar.center().y - title.size().y / 2.0), title, p.text);
        ui.painter().hline(bar.x_range(), bar.bottom(), line);

        let (side, content) = if wide {
            rest.split_left_right_at_x(rest.left() + 190.0)
        } else {
            rest.split_top_bottom_at_y(rest.top() + 46.0)
        };
        if wide {
            ui.painter().vline(side.right(), side.y_range(), line);
        } else {
            ui.painter().hline(side.x_range(), side.bottom(), line);
        }
        self.sections(ui, side, wide, skin.cobra);

        let inner = content.shrink2(vec2(if wide { 26.0 } else { 18.0 }, 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.set_clip_rect(content.intersect(ui.clip_rect()));
            let area = ScrollArea::vertical().id_salt(("settings", self.section as u8)).auto_shrink(false);
            area.content_margin(Margin::symmetric(4, 18)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                match self.section {
                    Section::Appearance => self.appearance(ui, skin, motion),
                    Section::Scan => scan(ui, skin),
                    Section::Computers => computers(ui, start),
                    Section::Privacy => privacy(ui, start.home()),
                    Section::About => about(ui),
                }
            });
        });

        // The last widget, so that the Tab key comes to it after the content.
        let close = Rect::from_center_size(pos2(bar.right() - 26.0, bar.center().y), Vec2::splat(32.0));
        let response = ui.interact(close, Id::unique("close settings"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, t("Close")));
        if response.hovered() {
            ui.painter().rect_filled(close, 3, p.hover);
        }
        sprites::icon(ui, sprites::CROSS, close.center(), 1.5, |_| p.text);
        theme::focus_ring(ui, &response);
        response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }

    /// The list of the sections. Only the active one is in the Tab order, and the arrow keys go to the others.
    fn sections(&mut self, ui: &Ui, rect: Rect, wide: bool, cobra: Color32) {
        let p = theme::palette(ui);
        let mut place = rect.min + if wide { vec2(12.0, 16.0) } else { vec2(12.0, 6.0) };
        let size = if wide { vec2(rect.width() - 24.0, 34.0) } else { vec2((rect.width() - 24.0) / 5.0, 34.0) };
        let mut next = self.section;
        for (i, section) in SECTIONS.into_iter().enumerate() {
            let active = section == self.section;
            if wide && (i == 2 || i == 4) {
                ui.painter().hline(rect.x_range().shrink(24.0), place.y + 9.0, Stroke::new(1.0, p.line));
                place.y += 19.0;
            }
            let row = Rect::from_min_size(place, size);
            place += if wide { vec2(0.0, size.y + 2.0) } else { vec2(size.x, 0.0) };
            let id = Id::unique(("settings section", i));
            let response = ui.interact(row, id, if active { Sense::click() } else { Sense::CLICK });
            response.widget_info(|| WidgetInfo::selected(Role::Tab, true, active, section.title()));
            if active || response.hovered() {
                ui.painter().rect_filled(row, 3, if active { p.hover } else { p.hover.gamma_multiply(0.5) });
            }
            if active {
                // Three cells in the color of the cobra.
                for i in 0..3 {
                    let min = if wide {
                        row.left_center() + vec2(0.0, i as f32 * 5.0 - 7.0)
                    } else {
                        row.center_bottom() + vec2(i as f32 * 5.0 - 7.0, -4.0)
                    };
                    ui.painter().rect_filled(Rect::from_min_size(min, Vec2::splat(4.0)), 0, cobra);
                }
            }
            let color = if active || response.hovered() { p.text } else { p.weak };
            let icon = if wide { row.left_center() + vec2(24.0, 0.0) } else { row.center() - vec2(0.0, 1.0) };
            sprites::icon(ui, section.icon(), icon, 1.5, |_| color);
            if wide {
                let name = theme::line(ui, section.title(), TextStyle::Body, color, row.width() - 52.0);
                ui.painter().galley(pos2(row.left() + 46.0, row.center().y - name.size().y / 2.0), name, color);
            }
            if active && std::mem::take(&mut self.focus) {
                response.request_focus();
            }
            if response.has_focus() {
                let arrows = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..EventFilter::default() };
                ui.ctx().memory_mut(|m| m.set_focus_lock_filter(id, arrows));
                let step = ui.input(|i| {
                    let key = |a, b| (i.key_pressed(a) || i.key_pressed(b)) as usize;
                    key(Key::ArrowDown, Key::ArrowRight) + 4 * key(Key::ArrowUp, Key::ArrowLeft)
                });
                if step > 0 {
                    next = SECTIONS[(i + step) % 5];
                    self.focus = true;
                }
            }
            theme::focus_ring(ui, &response);
            if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(section.title()).clicked() {
                next = section;
            }
        }
        if next != self.section {
            self.section = next;
            ui.ctx().request_repaint();
        }
    }

    fn appearance(&mut self, ui: &mut Ui, skin: &mut Skin, motion: Motion) {
        let (rect, preview) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
        preview.widget_info(|| WidgetInfo::labeled(Role::Image, true, t("Preview")));
        ui.painter().rect_filled(rect, 2, BLACK);
        let slot = ui.painter().add(Shape::Noop);
        self.light.clear(rect);
        let motion = Motion { skin: *skin, ..motion };
        let mut canvas = ui.new_child(UiBuilder::new().max_rect(rect));
        canvas.set_clip_rect(rect.intersect(ui.clip_rect()));
        display::preview(&mut Canvas { ui: &canvas, motion, light: &mut self.light }, rect);
        self.light.spread();
        self.light.paint(&canvas, slot);
        ui.add_space(8.0);

        row(ui, t("Cobra"), t("In the scan, and for the largest item"), false, |ui| {
            swatches(ui, t("Cobra color"), &skin::COBRAS, &mut skin.cobra);
        });
        row(ui, t("Hat"), "", false, |ui| {
            swatches(ui, t("Hat color"), &skin::HATS, &mut skin.hat);
        });
        row(ui, t("Eye"), t("Also the rays and the bubbles"), false, |ui| {
            swatches(ui, t("Eye color"), &skin::EYES, &mut skin.eye);
        });
        row(ui, t("Background"), t("Automatic: blue for an empty disk, red for a full disk"), false, |ui| {
            if theme::tab(ui, skin.background.is_none(), t("Automatic")).clicked() {
                skin.background = None;
            }
            let mut color = skin.background.unwrap_or(Color32::from_rgb(112, 112, 124));
            if swatches(ui, t("Background color"), &skin::BACKGROUNDS, &mut color) {
                skin.background = Some(color);
            }
        });
        row(ui, t("Theme"), "", false, |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let themes = [
                (ThemePreference::System, t("System")),
                (ThemePreference::Light, t("Light")),
                (ThemePreference::Dark, t("Dark")),
            ];
            for (theme, text) in themes {
                if theme::tab(ui, skin.theme == theme, text).clicked() {
                    skin.theme = theme;
                }
            }
        });
        row(ui, t("Defaults"), t("Colors, theme and the switches of the scan"), true, |ui| {
            if theme::button(ui, t("Reset to defaults")).clicked() {
                *skin = Skin::default();
            }
        });
    }
}

/// A name and a short explanation at the left, and the control at the right or below them. `end`: the control is at the
/// right side.
fn row(ui: &mut Ui, name: &str, note: &str, end: bool, control: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let width = ui.available_width();
    let texts = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add(Label::new(RichText::new(name).color(p.text)).wrap());
        if !note.is_empty() {
            theme::weak(ui, note);
        }
    };
    ui.add_space(8.0);
    if width < 400.0 && !end {
        texts(ui);
        ui.horizontal_wrapped(control);
    } else {
        // The two sides start at the same height. One line of text is in the middle of the control.
        let place = ui.available_rect_before_wrap();
        let left = (width * if end { 0.62 } else { 0.36 }).round();
        let side = |min: f32, max: f32, layout| {
            let rect = Rect::from_x_y_ranges(min..=max, place.top()..=place.top() + 30.0);
            UiBuilder::new().max_rect(rect).layout(layout)
        };
        let middle = place.left() + left;
        ui.scope_builder(side(place.left(), middle, Layout::top_down(Align::Min)), |ui| {
            ui.add_space(if note.is_empty() { 6.0 } else { 0.0 });
            texts(ui);
        });
        let used = ui.cursor().top();
        let layout = if end {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center).with_main_wrap(true)
        };
        let control = ui.scope_builder(side(middle + 14.0, place.right(), layout), control).response.rect;
        let bottom = used.max(control.bottom()).max(place.top() + 30.0);
        ui.advance_cursor_after_rect(Rect::from_min_max(place.min, pos2(place.right(), bottom)));
    }
    ui.add_space(8.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, p.line));
}

fn scan(ui: &mut Ui, skin: &mut Skin) {
    let cobra = skin.cobra;
    let switches = [
        (t("Files"), t("Pictures of files that move past during a scan"), &mut skin.files),
        (t("Cobra"), t("The detective that looks for your files"), &mut skin.snake),
        (t("Animations"), t("Without them, the app shows only still pictures"), &mut skin.animations),
    ];
    for (name, note, on) in switches {
        row(ui, name, note, true, |ui| switch(ui, name, on, cobra));
    }
}

/// A switch of cells. The light is at the right when it is on.
fn switch(ui: &mut Ui, label: &str, on: &mut bool, cobra: Color32) {
    let p = theme::palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(50.0, 28.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    let body = Rect::from_center_size(rect.center(), vec2(44.0, 22.0));
    let edge = if response.hovered() { p.text } else { p.edge };
    ui.painter().rect(body, 3, BLACK, Stroke::new(1.0, edge), StrokeKind::Inside);
    for x in 0..8 {
        for y in 0..3 {
            let light = if *on { x >= 4 } else { x < 4 };
            let color = match (light, *on) {
                (true, true) => cobra,
                (true, false) => theme::ON_BLACK_WEAK,
                (false, true) => cobra.lerp_to_gamma(BLACK, 0.72),
                (false, false) => Color32::from_gray(38),
            };
            let min = body.min + vec2(2.5 + x as f32 * 5.0, 4.0 + y as f32 * 5.0);
            ui.painter().rect_filled(Rect::from_min_size(min, Vec2::splat(4.0)), 0, color);
        }
    }
    theme::focus_ring(ui, &response);
    response.on_hover_cursor(CursorIcon::PointingHand);
}

fn computers(ui: &mut Ui, start: &mut Start) {
    if start.hosts.is_empty() {
        ui.label(t("No saved computers"));
        theme::weak(ui, t("Connect to a computer with SSH on the first screen. Diskobra then keeps its address here."));
        return;
    }
    let mut forget = None;
    for (i, host) in start.hosts.iter().enumerate() {
        let host = text::safe(host);
        row(ui, &host, "", true, |ui| {
            let button = theme::button(ui, t("Forget"));
            let name = t("Forget {host}").replace("{host}", &host);
            button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
            if button.clicked() {
                forget = Some(i);
            }
        });
    }
    if let Some(i) = forget {
        start.forget(i);
    }
    ui.add_space(8.0);
    theme::weak(ui, t("Diskobra saves only the address. It uses your SSH keys."));
}

fn privacy(ui: &mut Ui, home: Option<&Path>) {
    row(ui, t("Full Disk Access"), t("With it, a scan includes the files that macOS protects."), true, |ui| {
        if theme::button(ui, t("Open settings")).clicked() {
            open(&["x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles".as_ref()]);
        }
    });
    if let Some(home) = home {
        let log = home.join("Library/Logs/Diskobra/diskobra.jsonl");
        let note =
            t("A record of scans and removals. It stays on this Mac: {path}").replace("{path}", &text::safe(&log));
        row(ui, t("Log"), &note, true, |ui| {
            ui.add_enabled_ui(log.is_file(), |ui| {
                if theme::button(ui, t("Show in Finder")).clicked() {
                    show_in_finder(&log);
                }
            });
        });
    }
}

fn about(ui: &mut Ui) {
    theme::wordmark(ui);
    ui.add_space(8.0);
    row(ui, t("Version"), "", true, |ui| _ = ui.label(env!("CARGO_PKG_VERSION")));
    row(ui, t("License"), t("Free software: you can use, examine, share and change it."), true, |ui| {
        ui.label("GPL-3.0");
    });
    row(ui, t("Source code"), "github.com/chareca/diskobra", true, |ui| {
        if theme::button(ui, t("Open")).clicked() {
            open(&["https://github.com/chareca/diskobra".as_ref()]);
        }
    });
}

/// The presets and a free color. True if the user changed the color.
fn swatches(ui: &mut Ui, label: &str, presets: &[Preset], color: &mut Color32) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
    for (name, preset) in presets {
        let selected = preset == color;
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
        response
            .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, format!("{label}: {}", t(name))));
        theme::swatch(ui, rect.shrink(2.5), false, &[*preset], false);
        if selected {
            let stroke = Stroke::new(2.0, theme::palette(ui).text);
            ui.painter().rect_stroke(rect.expand(0.5), 2, stroke, StrokeKind::Inside);
        }
        theme::focus_ring(ui, &response);
        if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(t(name)).clicked() {
            (*color, changed) = (*preset, true);
        }
    }
    let mut free = [color.r(), color.g(), color.b()];
    ui.spacing_mut().interact_size = vec2(40.0, 26.0);
    let button = ui.color_edit_button_srgb(&mut free);
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label}: {}", t("Other color"))));
    if button.on_hover_text(t("Other color")).changed() {
        (*color, changed) = (Color32::from_rgb(free[0], free[1], free[2]), true);
    }
    changed
}
