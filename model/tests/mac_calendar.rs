#![cfg(target_os = "macos")]

// `sigil_calendar_events` must emit JSON booleans (Blood rejects numbers
// for bool fields); `@(status == EKEventStatusCanceled)` boxes an int.

use std::{fs, path::PathBuf, process::Command};
use tear_pbt::prelude::*;

const SRC: &str = r#"
#import <EventKit/EventKit.h>
#import <Foundation/Foundation.h>
#include <stdio.h>
#include <stdlib.h>
@interface FakeParticipant : NSObject
@property BOOL isCurrentUser;
@property EKParticipantStatus participantStatus;
@end @implementation FakeParticipant @end
@interface FakeEvent : NSObject
@property NSString *eventIdentifier, *title, *location, *notes;
@property NSDate *startDate, *endDate;
@property NSURL *URL;
@property BOOL isAllDay;
@property EKEventStatus status;
@property NSArray *attendees;
@end @implementation FakeEvent @end
static NSArray<FakeEvent *> *fake_events;
@interface FakeStore : NSObject @end
@implementation FakeStore
+ (EKAuthorizationStatus)authorizationStatusForEntityType:(EKEntityType)t { return EKAuthorizationStatusFullAccess; }
- (NSPredicate *)predicateForEventsWithStartDate:(NSDate *)s endDate:(NSDate *)e calendars:(id)c { return [NSPredicate predicateWithValue:YES]; }
- (NSArray *)eventsMatchingPredicate:(NSPredicate *)p { return (NSArray *)(id)fake_events; }
- (void)requestFullAccessToEventsWithCompletion:(void (^)(BOOL, NSError *))c {}
@end
#define EKEventStore FakeStore
#include "calendar.m"
#undef EKEventStore
int main(int argc, char **argv) {
    if (argc != 4) return 2;
    @autoreleasepool {
        int mode = atoi(argv[3]);
        FakeEvent *ev = [FakeEvent new];
        ev.eventIdentifier = @"e";
        ev.startDate = [NSDate dateWithTimeIntervalSince1970:1700000000]; ev.endDate = [NSDate dateWithTimeIntervalSince1970:1700003600];
        ev.isAllDay = atoi(argv[2]); ev.status = (EKEventStatus)atol(argv[1]);
        FakeParticipant *p = [FakeParticipant new];
        p.isCurrentUser = mode == 1 || mode == 2;
        p.participantStatus = mode == 1 || mode == 3 ? EKParticipantStatusDeclined : EKParticipantStatusAccepted;
        ev.attendees = mode ? @[p] : @[];
        fake_events = @[ev]; uint8_t buf[8192];
        int64_t n = sigil_calendar_events(0, 2000000000, buf, sizeof(buf));
        if (n < 0) return 1;
        fwrite(buf, 1, (size_t)n, stdout);
    }
    return 0;
}
"#;

#[tear_pbt::test]
fn mac_calendar_events_blood_driver_bool_fields() {
    let dir = tempfile::tempdir().unwrap();
    let (src, harness) = (dir.path().join("main.m"), dir.path().join("harness"));
    fs::write(&src, SRC).unwrap();
    let cal_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../native/host/mac");
    let clang = Command::new("clang")
        .args(["-x", "objective-c", "-fobjc-arc", "-I"])
        .arg(&cal_dir)
        .arg(&src)
        .args(["-framework", "Foundation", "-o"])
        .arg(&harness)
        .output()
        .unwrap();
    assert!(
        clang.status.success(),
        "clang: {}",
        String::from_utf8_lossy(&clang.stderr)
    );
    // status 0..=3 (EKEventStatusNone..Canceled); mode: 0 none, 1 current+declined,
    // 2 current+accepted, 3 other+declined.
    let cases = (
        gens::usize_range(0..=3usize),
        gens::bool(),
        gens::usize_range(0..=3usize),
    );
    property(cases, move |_, (status, all_day, mode)| {
        let out = Command::new(&harness)
            .args([
                status.to_string(),
                u8::from(all_day).to_string(),
                mode.to_string(),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "harness {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows[0]["cancelled"], status == 3);
        assert_eq!(rows[0]["all_day"], all_day);
        assert_eq!(rows[0]["declined"], mode == 1);
    })
    .example((3usize, true, 1usize))
    .example((0usize, false, 0usize))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
