use super::launch::{UPDATE_RELAUNCH_ARG, manual_launch_with};
use rune_objc::{AnyObject, autoreleasepool, class, msg_send};
use std::{ffi::OsString, ptr};
use tear_pbt::prelude::*;

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

#[derive(Clone, Copy, Debug)]
enum Reason {
    Enum(u32),
    Type(u32),
}

fn shown(class: u32, id: u32, reason: Option<Reason>, args: &[OsString]) -> bool {
    // SAFETY: The event and its parameters are Foundation descriptors borrowed
    // only inside this pool. AEReturnID is i16 and AETransactionID is i32.
    autoreleasepool(|| unsafe {
        let cls = class!(NSAppleEventDescriptor);
        let event: *mut AnyObject = msg_send![
            cls,
            appleEventWithEventClass: class,
            eventID: id,
            targetDescriptor: ptr::null_mut::<AnyObject>(),
            returnID: -1_i16,
            transactionID: 0_i32
        ];
        let event = event.as_ref().unwrap();
        if let Some(reason) = reason {
            let desc: *mut AnyObject = match reason {
                Reason::Enum(code) => msg_send![cls, descriptorWithEnumCode: code],
                Reason::Type(code) => msg_send![cls, descriptorWithTypeCode: code],
            };
            let _: () = msg_send![event, setDescriptor: desc, forKeyword: code(b"prdt")];
        }
        manual_launch_with(args.iter().cloned(), Some(event))
    })
}

#[tear_pbt::test]
fn manual_launch_invariants_over_events_and_argv() {
    let app = code(b"aevt");
    let open = code(b"oapp");
    let login = code(b"lgit");
    let events = gens::constant_from([
        (app, open, None, true),
        (app, open, Some(Reason::Enum(code(b"user"))), true),
        (app, open, Some(Reason::Enum(login)), false),
        (app, open, Some(Reason::Type(login)), false),
        (app, code(b"quit"), None, false),
        (code(b"xxxx"), open, None, false),
    ]);
    let extra = gens::vec(gens::constant_from(["-psn_0_12345", "other"]), 0..=2);
    property(
        (events, extra),
        |_cx, ((class, id, reason, manual), extra)| {
            let mut args = vec![OsString::from("sigil")];
            args.extend(extra.into_iter().map(OsString::from));
            assert_eq!(shown(class, id, reason, &args), manual, "launch event");
            args.insert(1, UPDATE_RELAUNCH_ARG.into());
            assert!(!shown(class, id, reason, &args), "update restart");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn no_event_stays_quiet() {
    // SAFETY: No descriptor is passed.
    assert!(!unsafe { manual_launch_with([], None) });
}
