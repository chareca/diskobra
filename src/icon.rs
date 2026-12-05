//! The icon of an app, from macOS.

use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSWorkspace};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::path::Path;
use std::ptr;

/// The pixels of the icon: `side` × `side` (1 to 1024), RGBA with premultiplied alpha. It can be slow, so do not call it on the
/// thread of the interface.
pub fn load(app: &Path, side: usize) -> Option<Vec<u8>> {
    if !(1..=1024).contains(&side) {
        return None;
    }
    let path = NSString::from_str(app.to_str()?);
    let n = side as isize;
    autoreleasepool(|_| {
        // SAFETY: the planes pointer is null, so AppKit allocates the pixels. The other values are for RGBA with 8 bits.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), ptr::null_mut(), n, n, 8, 4, true, false, NSDeviceRGBColorSpace, n * 4, 32,
            )
        }?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        NSGraphicsContext::setCurrentContext(Some(&context));
        let size = NSSize::new(side as f64, side as f64);
        NSWorkspace::sharedWorkspace().iconForFile(&path).drawInRect(NSRect::new(NSPoint::ZERO, size));
        context.flushGraphics();
        NSGraphicsContext::setCurrentContext(None);
        let data = bitmap.bitmapData();
        // SAFETY: the call above asks for `side` rows of `side * 4` bytes, and `side` is too small for an overflow.
        // `bitmap` lives until the copy is complete.
        (!data.is_null()).then(|| unsafe { std::slice::from_raw_parts(data, side * side * 4) }.to_vec())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn refuses_a_size_that_is_not_an_icon() {
        for side in [0, 1025, usize::MAX] {
            assert!(super::load(&std::env::temp_dir(), side).is_none(), "{side}");
        }
    }

    #[test]
    fn draws_an_icon_on_a_background_thread() {
        let dir = std::env::temp_dir();
        let pixels = std::thread::spawn(move || super::load(&dir, 32)).join().unwrap().unwrap();
        assert_eq!(pixels.len(), 32 * 32 * 4);
        assert!(pixels.chunks(4).any(|p| p[3] == 255), "the icon is not empty");
        assert!(pixels.chunks(4).all(|p| p[..3].iter().all(|&c| c <= p[3])), "the alpha is premultiplied");
    }
}
