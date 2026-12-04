mod ui;

use eframe::egui::{Context, IconData, ViewportBuilder};
use engine::i18n::t;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenuItem, NSWorkspace};
use objc2_foundation::{NSString, ns_string};
use std::path::PathBuf;

/// `diskobra [PATH]` scans the path immediately.
fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from).and_then(|p| std::path::absolute(p).ok());
    let viewport = ViewportBuilder::default()
        .with_app_id("Diskobra")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([480.0, 430.0])
        // The black display goes up to the top of the window, below the buttons of macOS.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false)
        // The app bundle has the icon.
        .with_icon(IconData::default());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "Diskobra",
        options,
        Box::new(|cc| {
            let mut app = ui::App::new(cc, ui::Engine::default(), path);
            app.still = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
            app.zoom = Some(1.0);
            add_settings_menu(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this class has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Context]
    struct SettingsMenu;

    impl SettingsMenu {
        // SAFETY: an action of a menu item has the sender as its only argument, and no result.
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            ui::open_settings(self.ivars());
        }
    }
);

/// Adds "Settings…" to the app menu that winit made, after "About".
fn add_settings_menu(ctx: &Context) {
    let Some(main) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main);
    let Some(menu) = app.mainMenu().and_then(|bar| bar.itemAtIndex(0)).and_then(|item| item.submenu()) else { return };
    let target = SettingsMenu::alloc(main).set_ivars(ctx.clone());
    // SAFETY: `init` of `NSObject` has this type.
    let target: Retained<SettingsMenu> = unsafe { msg_send![super(target), init] };
    let title = NSString::from_str(t("Settings…"));
    // SAFETY: `SettingsMenu` has this method.
    let item = unsafe {
        menu.insertItemWithTitle_action_keyEquivalent_atIndex(&title, Some(sel!(openSettings:)), ns_string!(","), 1)
    };
    menu.insertItem_atIndex(&NSMenuItem::separatorItem(main), 1);
    // SAFETY: the target is an object with the method. The item does not own it, so it must live as long as the app.
    unsafe { item.setTarget(Some(&*Retained::into_raw(target).cast::<AnyObject>())) };
}
