//! AppKit is queried only on the event thread. Synthetic input is delayed until
//! the panel closes and the clipboard write has been acknowledged.
use rune_objc::{
    AnyObject,
    cf::{CFDictionary, CFDictionaryRef, CFRelease, kCFBooleanTrue},
    class, msg_send,
};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr,
    sync::Once,
    time::Duration,
};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    static kAXTrustedCheckOptionPrompt: *const c_void;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

/// Read the frontmost NSRunningApplication's bundle identifier in the change callback.
pub(crate) fn frontmost_bundle() -> Option<String> {
    // SAFETY: Called on the AppKit thread. These selectors return borrowed
    // objects, and the UTF-8 bytes are copied before the autorelease pool drains.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let id: *mut AnyObject = msg_send![app, bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let bytes: *const c_char = msg_send![id, UTF8String];
        if bytes.is_null() {
            return None;
        }
        CStr::from_ptr(bytes).to_str().ok().map(str::to_owned)
    }
}

pub(crate) fn application_path(bundle: &str) -> Option<std::path::PathBuf> {
    let id = rune_objc::cf::NSString::from(bundle);
    // SAFETY: Called on the AppKit thread with a live NSString. Copy the
    // borrowed file URL's bytes before the autorelease pool drains.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let url: *mut AnyObject =
            msg_send![workspace, URLForApplicationWithBundleIdentifier: id.as_objc_ptr()];
        if url.is_null() {
            return None;
        }
        let bytes: *const c_char = msg_send![url, fileSystemRepresentation];
        if bytes.is_null() {
            return None;
        }
        Some(CStr::from_ptr(bytes).to_str().ok()?.into())
    }
}

/// Prompt only once, while checking again on each request in case access changed.
pub(crate) fn paste_fallback() -> Option<&'static str> {
    static PROMPT: Once = Once::new();
    // SAFETY: The trust query has no preconditions. The options dictionary
    // retains the two system CF constants for the duration of the call.
    unsafe {
        if AXIsProcessTrusted() {
            return None;
        }
        PROMPT.call_once(|| {
            let options =
                CFDictionary::from_pairs(&[kAXTrustedCheckOptionPrompt], &[kCFBooleanTrue.cast()]);
            AXIsProcessTrustedWithOptions(options.as_ptr());
        });
    }
    Some("Copied — grant Accessibility to paste")
}

/// Avoid pasting another application's content if the pasteboard changes during the delay.
pub(crate) fn paste_frontmost(revision: Option<u64>) {
    if let Err(err) = rune::task::spawn_after("paste", Duration::from_millis(60), move || {
        if revision != rune::clipboard::revision() {
            return;
        }
        const ANSI_V: u16 = 9;
        const COMMAND: u64 = 1 << 20;
        const HID: u32 = 0;
        // SAFETY: A null source requests the default event source. Both events
        // must exist before posting either; release each Create result once.
        unsafe {
            let down = CGEventCreateKeyboardEvent(ptr::null(), ANSI_V, true);
            let up = CGEventCreateKeyboardEvent(ptr::null(), ANSI_V, false);
            let ready = !down.is_null() && !up.is_null();
            for event in [down, up] {
                if ready {
                    CGEventSetFlags(event, COMMAND);
                    CGEventPost(HID, event);
                }
                if !event.is_null() {
                    CFRelease(event.cast());
                }
            }
        }
    }) {
        eprintln!("Cannot schedule paste: {err}")
    }
}
