//! The chrome around the display: colors, type and small widgets.

use super::pixels::{self, Leds};
use super::wave;
use eframe::egui::*;
use engine::i18n::t;

pub struct Palette {
    pub back: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub line: Color32,
    pub field: Color32,
    /// Outlines of controls: 3:1 on the background.
    pub edge: Color32,
    pub accent: Color32,
    pub primary: Color32,
    pub hover: Color32,
}

const DARK: Palette = Palette {
    back: Color32::from_rgb(0x17, 0x14, 0x13),
    text: Color32::from_rgb(0xF2, 0xEC, 0xE9),
    weak: Color32::from_rgb(0xAD, 0xA3, 0x9E),
    line: Color32::from_rgb(0x33, 0x2D, 0x2A),
    field: Color32::from_rgb(0x0E, 0x0C, 0x0B),
    edge: Color32::from_rgb(0x7C, 0x72, 0x6D),
    accent: Color32::from_rgb(0xFF, 0x80, 0x55),
    primary: Color32::from_rgb(0xC6, 0x2F, 0x1B),
    hover: Color32::from_rgb(0x28, 0x23, 0x21),
};

const LIGHT: Palette = Palette {
    back: Color32::from_rgb(0xF6, 0xF5, 0xF5),
    text: Color32::from_rgb(0x1A, 0x16, 0x15),
    weak: Color32::from_rgb(0x5F, 0x56, 0x52),
    line: Color32::from_rgb(0xDB, 0xD7, 0xD5),
    field: Color32::WHITE,
    edge: Color32::from_rgb(0x87, 0x7D, 0x78),
    accent: Color32::from_rgb(0xB0, 0x26, 0x18),
    primary: Color32::from_rgb(0xB8, 0x29, 0x1A),
    hover: Color32::from_rgb(0xE9, 0xE6, 0xE4),
};

/// Text on the black display, the same in the two themes.
pub const ON_BLACK: Color32 = Color32::from_rgb(0xF2, 0xEC, 0xE9);
pub const ON_BLACK_WEAK: Color32 = Color32::from_rgb(0xA3, 0x98, 0x93);

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn install(ctx: &Context) {
    for (theme, p) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.panel_fill = p.back;
            v.window_fill = p.back;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.window_corner_radius = CornerRadius::same(4);
            v.menu_corner_radius = CornerRadius::same(4);
            v.override_text_color = None;
            v.weak_text_color = Some(p.weak);
            v.hyperlink_color = p.accent;
            v.warn_fg_color = p.accent;
            v.error_fg_color = p.accent;
            v.extreme_bg_color = p.field;
            v.text_edit_bg_color = Some(p.field);
            v.selection.bg_fill = p.primary;
            v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
            let w = &mut v.widgets;
            for (look, fill, edge, expansion) in [
                (&mut w.noninteractive, p.back, p.line, 0.0),
                (&mut w.inactive, p.back, p.edge, 0.0),
                (&mut w.hovered, p.hover, p.text, 0.0),
                (&mut w.active, p.hover, p.text, -1.0),
                (&mut w.open, p.hover, p.text, 0.0),
            ] {
                look.bg_fill = fill;
                look.weak_bg_fill = fill;
                look.bg_stroke = Stroke::new(1.0, edge);
                look.fg_stroke = Stroke::new(1.0, p.text);
                look.corner_radius = CornerRadius::same(2);
                look.expansion = expansion;
            }
            let s = &mut style.spacing;
            s.item_spacing = vec2(8.0, 8.0);
            s.button_padding = vec2(12.0, 6.0);
            s.interact_size = vec2(30.0, 30.0);
            s.window_margin = Margin::same(20);
            s.scroll = style::ScrollStyle { foreground_color: true, ..style::ScrollStyle::thin() };
            style.animation_time = 0.1;
            style.interaction.selectable_labels = false;
            for (text, font) in [
                (TextStyle::Body, FontId::proportional(14.5)),
                (TextStyle::Button, FontId::proportional(14.5)),
                (TextStyle::Small, FontId::proportional(13.0)),
                (TextStyle::Heading, FontId::proportional(22.0)),
                (TextStyle::Monospace, FontId::monospace(12.5)),
            ] {
                style.text_styles.insert(text, font);
            }
        });
    }
}

/// The one important action of a screen.
pub fn primary(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    filled(ui, enabled, text, palette(ui).primary, Color32::WHITE)
}

/// The safe answer in a dialog.
pub fn safe(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui);
    filled(ui, true, text, p.text, p.back)
}

fn filled(ui: &mut Ui, enabled: bool, text: &str, fill: Color32, color: Color32) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (look, fill) in [
            (&mut w.inactive, fill),
            (&mut w.hovered, fill.lerp_to_gamma(Color32::GRAY, 0.15)),
            (&mut w.active, fill.lerp_to_gamma(Color32::GRAY, 0.3)),
        ] {
            look.weak_bg_fill = fill;
            look.bg_stroke = Stroke::new(1.0, fill);
            look.fg_stroke = Stroke::new(1.0, color);
        }
        let button = ui.add_enabled(enabled, Button::new(text).wrap());
        focus_ring(ui, &button);
        button
    })
    .inner
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    let response = ui.add(Button::new(text).wrap());
    focus_ring(ui, &response);
    response
}

/// A quiet action without a frame.
pub fn link(ui: &mut Ui, text: &str) -> Response {
    let color = palette(ui).accent;
    let response = ui.add(Button::new(RichText::new(text).color(color)).frame(false).wrap());
    if response.hovered() {
        let r = response.rect.shrink2(vec2(0.0, 5.0));
        ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, color));
    }
    focus_ring(ui, &response);
    response
}

pub fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, palette(ui).accent);
        ui.painter().rect_stroke(response.rect.expand(1.0), 3, stroke, StrokeKind::Outside);
    }
}

pub fn weak(ui: &mut Ui, text: &str) -> Response {
    let color = palette(ui).weak;
    ui.add(Label::new(RichText::new(text).color(color).small()).wrap())
}

/// One choice in a row of choices. The selected one has three hot cells below it.
pub fn tab(ui: &mut Ui, selected: bool, text: &str) -> Response {
    let p = palette(ui);
    let galley = ui.painter().layout_no_wrap(text.into(), TextStyle::Body.resolve(ui.style()), Color32::PLACEHOLDER);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, ui.is_enabled(), selected, text));
    let color = if selected || response.hovered() { p.text } else { p.weak };
    ui.painter().galley(rect.min + vec2(0.0, 5.0), galley, color);
    if selected {
        for (i, heat) in [0.55, 0.7, 0.8].into_iter().enumerate() {
            let min = rect.left_bottom() + vec2(i as f32 * 5.0, -5.0);
            let color = if ui.visuals().dark_mode { pixels::heat_color(heat) } else { p.primary };
            ui.painter().rect_filled(Rect::from_min_size(min, vec2(4.0, 4.0)), 0, color);
        }
    }
    focus_ring(ui, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Check {
    Off,
    Some,
    On,
}

/// A checkbox in a 28 pt target. `label` is for screen readers: the row shows the text.
pub fn check(ui: &mut Ui, id: Id, enabled: bool, state: Check, label: &str, rect: Rect) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| match state {
        // Without a value, the state is mixed.
        Check::Some => WidgetInfo::labeled(Role::CheckBox, enabled, label),
        _ => WidgetInfo::selected(Role::CheckBox, enabled, state == Check::On, label),
    });
    let p = palette(ui);
    let side = if response.is_pointer_button_down_on() { 13.0 } else { 15.0 };
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    let painter = ui.painter();
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    if state == Check::Off {
        let edge = if response.hovered() && enabled { p.text } else { p.edge };
        painter.rect(square, 1, p.field, Stroke::new(1.0, dim(edge)), StrokeKind::Inside);
    } else {
        painter.rect_filled(square, 1, dim(p.primary));
        let c = square.center();
        let points = if state == Check::On {
            vec![c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.0), c + vec2(4.0, -3.0)]
        } else {
            vec![c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)]
        };
        painter.line(points, Stroke::new(1.8, Color32::WHITE));
    }
    focus_ring(ui, &response);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response
}

/// One line of text that ends with "…" if it is too long.
pub fn line(ui: &Ui, text: &str, style: TextStyle, color: Color32, width: f32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple_singleline(text.into(), style.resolve(ui.style()), color);
    job.wrap = text::TextWrapping::truncate_at_width(width.max(10.0));
    ui.painter().layout_job(job)
}

/// The product name in cells.
pub fn wordmark(ui: &mut Ui) {
    let (cells, width) = pixels::lettering("DISKOBRA");
    let size = vec2(width as f32, 7.0) * 3.0;
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Diskobra"));
    let color = palette(ui).text;
    let px = 1.0 / ui.pixels_per_point();
    for (x, y) in cells {
        let min = rect.min + vec2(x as f32, y as f32) * 3.0;
        ui.painter().rect_filled(Rect::from_min_size(min, Vec2::splat(3.0 - px)), 0, color);
    }
}

/// A row of cells: the used part of a disk has the color of the wave.
pub fn gauge(ui: &Ui, rect: Rect, used: f32) {
    let leds = Leds::new(rect, 6.0, ui.pixels_per_point());
    let mut mesh = Mesh::default();
    let lit = (used * leds.cols as f32).round() as usize;
    let color = wave::color(used);
    for x in 0..leds.cols {
        for y in 0..leds.rows {
            let free = color.lerp_to_gamma(pixels::BLACK, 0.75);
            let (size, color) = if x < lit { (1.0, color) } else { (0.5, free) };
            leds.color_cell(&mut mesh, (x, y), size, color);
        }
    }
    ui.painter().rect_filled(rect, 0, pixels::BLACK);
    ui.painter().add(mesh);
}

/// The sign of an item in the list: cells with its color on the ribbon. An open folder has the colors of its content.
/// `socket`: the middle is dark, because an icon is on it.
pub fn swatch(ui: &Ui, rect: Rect, selected: bool, colors: &[Color32], socket: bool) {
    let leds = Leds::new(rect, 5.0, ui.pixels_per_point());
    let mut mesh = Mesh::default();
    for x in 0..leds.cols {
        for y in 0..leds.rows {
            let border = x == 0 || y == 0 || x + 1 == leds.cols || y + 1 == leds.rows;
            let color = colors[(y * leds.cols + x) % colors.len()];
            let color = match (socket, border) {
                (true, false) => color.lerp_to_gamma(pixels::BLACK, 0.62),
                (true, true) | (false, false) => pixels::neon(color, 3),
                (false, true) => color,
            };
            leds.color_cell(&mut mesh, (x, y), if selected { 0.5 } else { 1.0 }, color);
        }
    }
    if socket && !selected {
        // A small light of the color.
        let light = epaint::Shadow { offset: [0, 0], blur: 7, spread: 0, color: colors[0].gamma_multiply(0.5) };
        ui.painter().add(light.as_shape(rect, 1));
    }
    ui.painter().rect_filled(rect, 0, pixels::BLACK);
    ui.painter().add(mesh);
}

/// The mark of an item that another app can need, with its right side at `right`. The result is its left side.
pub fn risky(ui: &Ui, right: Pos2) -> f32 {
    const SIGN: [&str; 8] =
        ["....#....", "...###...", "...#.#...", "..##.##..", "..##.##..", ".#######.", ".###.###.", "#########"];
    let p = palette(ui);
    let px = 1.0 / ui.pixels_per_point();
    let side = (1.4 / px).round().max(1.0) * px;
    let text = line(ui, t("Risky"), TextStyle::Small, p.weak, 120.0);
    let x = right.x - text.size().x;
    let corner = pos2(x - 5.0 - 9.0 * side, right.y + (text.size().y - 8.0 * side) / 2.0);
    let corner = ((corner.to_vec2() / px).round() * px).to_pos2();
    ui.painter().galley(pos2(x, right.y), text, p.weak);
    for (y, row) in SIGN.iter().enumerate() {
        for (x, _) in row.bytes().enumerate().filter(|(_, key)| *key == b'#') {
            let min = corner + vec2(x as f32, y as f32) * side;
            ui.painter().rect_filled(Rect::from_min_size(min, Vec2::splat(side)), 0, p.accent);
        }
    }
    corner.x
}
