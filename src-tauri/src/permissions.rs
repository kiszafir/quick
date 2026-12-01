//! macOS Accessibility permission (needed to synthesise ⌘C for selection
//! capture). Windows needs no permission, so everything reports "granted".

use crate::error::{AppError, AppResult};

/// Whether quick may send synthetic keystrokes to other apps.
pub fn accessibility_granted() -> bool {
    platform::is_trusted()
}

/// Show the system "allow accessibility" prompt (which also adds quick to
/// the list in System Settings) and open that settings pane.
pub fn request_accessibility() -> AppResult<()> {
    platform::request()
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::process::Command;

    use super::{AppError, AppResult};

    type CFTypeRef = *const c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
        static kAXTrustedCheckOptionPrompt: CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFBooleanTrue: CFTypeRef;
        // Only their addresses are used, so the declared type doesn't matter.
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(
            allocator: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFTypeRef;
        fn CFRelease(cf: CFTypeRef);
    }

    const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

    pub fn is_trusted() -> bool {
        // SAFETY: argument-less query of the current process's trust state.
        unsafe { AXIsProcessTrusted() }
    }

    pub fn request() -> AppResult<()> {
        // SAFETY: builds a one-entry CFDictionary { prompt: true } from
        // framework-owned constants, passes it, then releases it.
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let options = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
            );
            if !options.is_null() {
                AXIsProcessTrustedWithOptions(options);
                CFRelease(options);
            }
        }
        Command::new("open")
            .arg(SETTINGS_URL)
            .spawn()
            .map(|_| ())
            .map_err(|e| AppError::internal(format!("Nem sikerült megnyitni a Rendszerbeállításokat: {e}")))
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::AppResult;

    pub fn is_trusted() -> bool {
        true
    }

    pub fn request() -> AppResult<()> {
        Ok(())
    }
}
