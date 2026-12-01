//! macOS: turn the overlay window into a **non-activating panel**.
//!
//! A normal window activates its app when clicked. The overlay can't become
//! the key window, so on activation macOS gives key status to quick's *next*
//! window — the Settings window — and brings it to the front. A
//! non-activating `NSPanel` (the kind Spotlight uses) receives clicks
//! without activating the app, so hovering, clicking the copy/× buttons or
//! dragging the overlay never surfaces Settings or steals focus from the
//! app you are working in.
//!
//! Tauri/tao create the window as `TaoWindow` (an `NSWindow` subclass). We
//! swap its class at runtime to a small `NSPanel` subclass. That is only
//! memory-safe if `NSPanel` adds no instance variables on top of
//! `NSWindow`, so it is checked first; if the check fails (some future
//! macOS), the overlay is left as a regular window and a log line explains.

#[cfg(target_os = "macos")]
pub fn make_non_activating(window: &tauri::WebviewWindow) {
    use objc2::ffi::object_setClass;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{msg_send, sel};
    use std::sync::OnceLock;

    use crate::ai::log;

    // NSWindowStyleMaskNonactivatingPanel
    const NONACTIVATING_PANEL: usize = 1 << 7;
    // NSWindowCollectionBehaviorCanJoinAllSpaces | FullScreenAuxiliary
    const ALL_SPACES_AND_FULLSCREEN: usize = (1 << 0) | (1 << 8);

    extern "C-unwind" fn no(_this: &AnyObject, _cmd: Sel) -> Bool {
        Bool::NO
    }

    /// Our NSPanel subclass, registered once. It never becomes key or main
    /// window, so a click can't move keyboard focus away from your app.
    fn panel_class() -> Option<&'static AnyClass> {
        static CLASS: OnceLock<Option<usize>> = OnceLock::new();
        let ptr = CLASS.get_or_init(|| {
            let ns_panel = AnyClass::get(c"NSPanel")?;
            let mut builder = ClassBuilder::new(c"QuickOverlayPanel", ns_panel)?;
            // SAFETY: both selectors take no arguments and return BOOL.
            unsafe {
                builder.add_method(sel!(canBecomeKeyWindow), no as extern "C-unwind" fn(_, _) -> _);
                builder.add_method(sel!(canBecomeMainWindow), no as extern "C-unwind" fn(_, _) -> _);
            }
            Some(builder.register() as *const AnyClass as usize)
        });
        // SAFETY: registered classes live for the whole process.
        ptr.map(|p| unsafe { &*(p as *const AnyClass) })
    }

    let (Some(ns_window_class), Some(ns_panel_class)) = (AnyClass::get(c"NSWindow"), AnyClass::get(c"NSPanel")) else {
        log!("overlay: AppKit classes not found; keeping a regular window");
        return;
    };
    if ns_panel_class.instance_size() != ns_window_class.instance_size() {
        log!(
            "overlay: NSPanel layout differs from NSWindow ({} vs {} bytes); keeping a regular window",
            ns_panel_class.instance_size(),
            ns_window_class.instance_size()
        );
        return;
    }
    let Some(class) = panel_class() else {
        log!("overlay: could not create the panel class; keeping a regular window");
        return;
    };
    let Ok(ptr) = window.ns_window() else {
        log!("overlay: no native window handle; keeping a regular window");
        return;
    };
    let ns_window = ptr as *mut AnyObject;

    // SAFETY: `ns_window` is the overlay's live NSWindow, used on the main
    // thread (Tauri's setup hook). NSPanel has the same instance layout as
    // NSWindow (checked above), so tao's extra ivars stay where they were.
    unsafe {
        object_setClass(ns_window, class);
        let obj = &*ns_window;
        let mask: usize = msg_send![obj, styleMask];
        let _: () = msg_send![obj, setStyleMask: mask | NONACTIVATING_PANEL];
        // Panels hide when their app deactivates by default — quick is
        // never the active app, so that would hide the overlay instantly.
        let _: () = msg_send![obj, setHidesOnDeactivate: false];
        let _: () = msg_send![obj, setFloatingPanel: true];
        let _: () = msg_send![obj, setBecomesKeyOnlyIfNeeded: true];
        let behavior: usize = msg_send![obj, collectionBehavior];
        let _: () = msg_send![obj, setCollectionBehavior: behavior | ALL_SPACES_AND_FULLSCREEN];
    }
    log!("overlay: running as a non-activating panel (clicks never surface Settings)");
}

#[cfg(not(target_os = "macos"))]
pub fn make_non_activating(_window: &tauri::WebviewWindow) {
    // Windows: `focusable: false` already gives the overlay WS_EX_NOACTIVATE.
}
