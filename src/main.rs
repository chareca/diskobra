mod ui;

use eframe::egui::{IconData, ViewportBuilder};
use std::path::PathBuf;

/// `ronus-disk [PATH]` scans the path immediately.
fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from).and_then(|p| std::path::absolute(p).ok());
    let viewport = ViewportBuilder::default()
        .with_app_id("RonusDisk")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([480.0, 560.0])
        // The black display goes up to the top of the window, below the buttons of macOS.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false)
        // The app bundle has the icon.
        .with_icon(IconData::default());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "RonusDisk",
        options,
        Box::new(|cc| {
            let mut app = ui::App::new(cc, ui::Engine::default(), path);
            app.still = reduce_motion();
            Ok(Box::new(app))
        }),
    )
}

/// `NSWorkspace.shared.accessibilityDisplayShouldReduceMotion`
fn reduce_motion() -> bool {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    // SAFETY: the name is a valid C string, and the function copies it.
    let selector = |name: &CStr| unsafe { sel_registerName(name.as_ptr()) };
    // SAFETY: the types are those of the two methods, which have no arguments. Both exist since macOS 10.12.
    unsafe {
        let object: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let boolean: unsafe extern "C" fn(*mut c_void, *mut c_void) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        let workspace = object(objc_getClass(c"NSWorkspace".as_ptr()), selector(c"sharedWorkspace"));
        boolean(workspace, selector(c"accessibilityDisplayShouldReduceMotion"))
    }
}
