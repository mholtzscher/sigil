//! Timing: read only in `.init`, inside `applicationDidFinishLaunching:`,
//! while `currentAppleEvent` is still the event that launched us.

use rune_objc::{AnyObject, autoreleasepool, class, msg_send};
use std::{ffi::OsString, ptr};

const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_APPLICATION: u32 = u32::from_be_bytes(*b"oapp");
const PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
const LOGIN_LAUNCH: u32 = u32::from_be_bytes(*b"lgit");

/// Update-relaunch marker passed with `open ... --args`. No leading
/// dashes, so it stays an ordinary argument to Sigil and to Rune.
pub(crate) const UPDATE_RELAUNCH_ARG: &str = "sigil-update-relaunch";

/// True for a manual cold launch (Finder/Spotlight/`open`). Login-item
/// launches, update relaunches, and launches with no open-application
/// event (bare/dev binary) are false and stay quiet.
pub(crate) fn manual_launch() -> bool {
    autoreleasepool(|| unsafe {
        let manager: *mut AnyObject =
            msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let event: *mut AnyObject = match manager.as_ref() {
            Some(manager) => msg_send![manager, currentAppleEvent],
            None => ptr::null_mut(),
        };
        // SAFETY: `currentAppleEvent` is nil or a borrowed
        // NSAppleEventDescriptor valid for this call.
        manual_launch_with(std::env::args_os(), event.as_ref())
    })
}

/// The combined cold-start predicate: `args` is the process argv and
/// `event` the launch Apple event (changed to None when there is none).
///
/// # Safety
/// `event`, when present, must be a borrowed `NSAppleEventDescriptor`
/// valid for the duration of the call.
pub(crate) unsafe fn manual_launch_with(
    args: impl IntoIterator<Item = OsString>,
    event: Option<&AnyObject>,
) -> bool {
    if args.into_iter().any(|arg| arg == UPDATE_RELAUNCH_ARG) {
        return false;
    }
    let Some(event) = event else {
        return false;
    };
    // SAFETY: Per the caller contract, `event` is an NSAppleEventDescriptor;
    // these are standard Foundation selectors, and only the u32 codes are read.
    unsafe {
        let class_code: u32 = msg_send![event, eventClass];
        let id_code: u32 = msg_send![event, eventID];
        if class_code != CORE_EVENT_CLASS || id_code != OPEN_APPLICATION {
            return false;
        }
        let desc: *mut AnyObject = msg_send![event, paramDescriptorForKeyword: PROP_DATA];
        let Some(desc) = desc.as_ref() else {
            return true;
        };
        let mut code: u32 = msg_send![desc, enumCodeValue];
        if code == 0 {
            code = msg_send![desc, typeCodeValue];
        }
        code != LOGIN_LAUNCH
    }
}
