//! Settings > Appearance.

use super::display::{self, Canvas, Motion};
use super::light::Light;
use super::skin::{self, Preset, Skin};
use super::theme;
use eframe::egui::*;
use engine::i18n::t;

#[derive(Default)]
pub struct Settings {
    pub open: bool,
    light: Light,
}

/// Opens the settings from the menu of macOS.
pub fn request(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("open settings"), true));
    ctx.request_repaint();
}

impl Settings {
    pub fn show(&mut self, ctx: &Context, skin: &mut Skin, motion: Motion) {
        let menu = ctx.data_mut(|data| data.remove_temp::<bool>(Id::unique("open settings"))).is_some();
        if menu || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.open = true;
        }
        if !self.open {
            return;
        }
        let old = *skin;
        let frame = Frame::popup(&ctx.global_style()).inner_margin(22);
        let modal = Modal::new(Id::unique("settings")).frame(frame).backdrop_color(Color32::from_black_alpha(90));
        let modal = modal.show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 70.0).min(480.0));
            ui.set_max_height(size.y - 80.0);
            let area = ScrollArea::vertical().id_salt("settings").max_height(size.y - 80.0);
            area.content_margin(4).show(ui, |ui| self.content(ui, skin, motion)).inner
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

    /// True if the user is ready.
    fn content(&mut self, ui: &mut Ui, skin: &mut Skin, motion: Motion) -> bool {
        ui.heading(t("Appearance"));
        let (rect, preview) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), Sense::hover());
        preview.widget_info(|| WidgetInfo::labeled(Role::Image, true, t("Preview")));
        ui.painter().rect_filled(rect, 2, Color32::BLACK);
        let slot = ui.painter().add(Shape::Noop);
        self.light.clear(rect);
        let motion = Motion { skin: *skin, ..motion };
        display::preview(&mut Canvas { ui, motion, light: &mut self.light }, rect);
        self.light.spread();
        self.light.paint(ui, slot);
        ui.add_space(4.0);

        colors(ui, t("Cobra color"), &skin::COBRAS, &mut skin.cobra);
        colors(ui, t("Hat color"), &skin::HATS, &mut skin.hat);
        colors(ui, t("Eye color"), &skin::EYES, &mut skin.eye);
        ui.label(t("Background color"));
        ui.horizontal_wrapped(|ui| {
            if theme::tab(ui, skin.background.is_none(), t("Automatic (disk level)")).clicked() {
                skin.background = None;
            }
            let mut color = skin.background.unwrap_or(Color32::TRANSPARENT);
            if swatches(ui, t("Background color"), &skin::BACKGROUNDS, &mut color) {
                skin.background = Some(color);
            }
        });
        ui.add_space(6.0);
        ui.checkbox(&mut skin.files, t("Show files during a scan"));
        ui.checkbox(&mut skin.snake, t("Show the cobra during a scan"));
        ui.checkbox(&mut skin.animations, t("Animations"));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Theme"));
            ui.spacing_mut().item_spacing.x = 16.0;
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
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let done = theme::safe(ui, t("Done")).clicked();
            if theme::link(ui, t("Reset to defaults")).clicked() {
                *skin = Skin::default();
            }
            done
        })
        .inner
    }
}

fn colors(ui: &mut Ui, label: &str, presets: &[Preset], color: &mut Color32) {
    ui.label(label);
    ui.horizontal_wrapped(|ui| swatches(ui, label, presets, color));
}

/// The presets and a free color. True if the user changed the color.
fn swatches(ui: &mut Ui, label: &str, presets: &[Preset], color: &mut Color32) -> bool {
    let mut changed = false;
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
    ui.spacing_mut().interact_size = vec2(44.0, 26.0);
    let button = ui.color_edit_button_srgb(&mut free);
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label}: {}", t("Other color"))));
    if button.on_hover_text(t("Other color")).changed() {
        (*color, changed) = (Color32::from_rgb(free[0], free[1], free[2]), true);
    }
    changed
}
