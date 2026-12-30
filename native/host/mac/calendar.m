// macOS 15+ EventKit read-only adapter. Stock Blood has no
// EventKit API, so this is the scoped native binding. Access
// codes to Blood: 0 Unknown, 1 Restricted, 2 Denied, 3 Readable
// (full), 4 WriteOnly, 5 Unsupported. request_begin returns an
// access code when access is already decided (no prompt), -2
// with a fresh token while a prompt is pending, -1 unavailable.
// request_poll returns -2 pending, an access code once the
// async completion has landed (access re-read there, never the
// callback flags), -1 for a stale/cancelled token. events
// returns the JSON byte length, -2 when the caller buffer is
// too small, -1 on any failure. Errors are sanitized to codes;
// nothing is logged and no event data leaves the JSON buffer.
#import <EventKit/EventKit.h>
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#include <stdint.h>
#include <string.h>

#define SIGIL_CAL_MAX_EVENTS 1000u
#define SIGIL_CAL_MAX_JSON_BYTES 4194304u
#define SIGIL_CAL_MAX_ID_BYTES 1024u
#define SIGIL_CAL_MAX_TITLE_BYTES 4096u
#define SIGIL_CAL_MAX_TEXT_BYTES 8192u

static NSRecursiveLock *sigil_cal_lock;
static EKEventStore *sigil_cal_store;
static uint64_t sigil_cal_pending_token;
static BOOL sigil_cal_pending_done;
static uint64_t sigil_cal_next_token = 1;

static NSRecursiveLock *sigil_cal_lock_object(void) {
    static dispatch_once_t sigil_cal_once = 0;
    dispatch_once(&sigil_cal_once, ^{
        sigil_cal_lock = [[NSRecursiveLock alloc] init];
    });
    return sigil_cal_lock;
}

static int64_t sigil_cal_access_code(void) {
    // Status only: this class method never prompts.
    switch ([EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]) {
        case EKAuthorizationStatusNotDetermined: return 0;
        case EKAuthorizationStatusRestricted: return 1;
        case EKAuthorizationStatusDenied: return 2;
        case EKAuthorizationStatusFullAccess: return 3;
        case EKAuthorizationStatusWriteOnly: return 4;
        default: return 5;
    }
}

static EKEventStore *sigil_cal_event_store(void) {
    if (!sigil_cal_store) sigil_cal_store = [[EKEventStore alloc] init];
    return sigil_cal_store;
}

int64_t sigil_calendar_access(void) {
    // Deliberately lock-free: reading authorization status must
    // not wait behind a slow serialized store read. This class
    // method touches no store instance and never prompts.
    return sigil_cal_access_code();
}

int64_t sigil_calendar_request_begin(uint64_t *token_out) {
    @autoreleasepool {
        if (!token_out) return -1;
        *token_out = 0;
        NSRecursiveLock *lock = sigil_cal_lock_object();
        if (!lock) return -1;
        [lock lock];
        int64_t code = -1;
        @try {
            int64_t current = sigil_cal_access_code();
            if (current != 0 && current != 4) {
                code = current;
            } else if (sigil_cal_pending_token != 0) {
                *token_out = sigil_cal_pending_token;
                code = -2;
            } else {
                uint64_t token = sigil_cal_next_token++;
                if (sigil_cal_next_token == 0) sigil_cal_next_token = 1;
                EKEventStore *store = sigil_cal_event_store();
                if (!store) {
                    code = -1;
                } else if (@available(macOS 14.0, *)) {
                    sigil_cal_pending_token = token;
                    sigil_cal_pending_done = NO;
                    *token_out = token;
                    [store requestFullAccessToEventsWithCompletion:^(BOOL granted, NSError *error) {
                        (void)granted;
                        (void)error;
                        NSRecursiveLock *block_lock = sigil_cal_lock_object();
                        [block_lock lock];
                        if (sigil_cal_pending_token == token) sigil_cal_pending_done = YES;
                        [block_lock unlock];
                    }];
                    code = -2;
                } else {
                    *token_out = 0;
                    code = 5;
                }
            }
        } @catch (NSException *exception) {
            (void)exception;
            // A throwing prompt attempt must not strand pending
            // state that poll/cancel would wait on forever.
            sigil_cal_pending_token = 0;
            sigil_cal_pending_done = NO;
            *token_out = 0;
            code = -1;
        } @finally {
            [lock unlock];
        }
        return code;
    }
}

int64_t sigil_calendar_request_poll(uint64_t token) {
    @autoreleasepool {
        if (token == 0) return -1;
        NSRecursiveLock *lock = sigil_cal_lock_object();
        if (!lock) return -1;
        [lock lock];
        int64_t code = -1;
        @try {
            if (sigil_cal_pending_token == token && sigil_cal_pending_done) {
                sigil_cal_pending_token = 0;
                sigil_cal_pending_done = NO;
                code = sigil_cal_access_code();
            } else if (sigil_cal_pending_token == token) {
                code = -2;
            }
        } @catch (NSException *exception) {
            (void)exception;
            code = -1;
        } @finally {
            [lock unlock];
        }
        return code;
    }
}

bool sigil_calendar_request_cancel(uint64_t token) {
    @autoreleasepool {
        if (token == 0) return false;
        NSRecursiveLock *lock = sigil_cal_lock_object();
        if (!lock) return false;
        [lock lock];
        BOOL cancelled = NO;
        @try {
            cancelled = sigil_cal_pending_token == token;
            if (cancelled) {
                sigil_cal_pending_token = 0;
                sigil_cal_pending_done = NO;
            }
        } @catch (NSException *exception) {
            (void)exception;
            cancelled = NO;
        } @finally {
            [lock unlock];
        }
        return cancelled;
    }
}

static NSString *sigil_cal_string_or_null(NSString *value) {
    return value != nil ? value : (NSString *)[NSNull null];
}

static BOOL sigil_cal_over_limit(NSString *value, NSUInteger limit) {
    return value != nil &&
           [value lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > limit;
}

int64_t sigil_calendar_events(int64_t from, int64_t until, uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        if (from >= until) return -1;
        NSRecursiveLock *lock = sigil_cal_lock_object();
        if (!lock) return -1;
        [lock lock];
        int64_t code = -1;
        @try {
            if (sigil_cal_access_code() == 3) {
                EKEventStore *store = sigil_cal_event_store();
                NSDate *start = [NSDate dateWithTimeIntervalSince1970:(NSTimeInterval)from];
                NSDate *end = [NSDate dateWithTimeIntervalSince1970:(NSTimeInterval)until];
                NSPredicate *predicate = [store predicateForEventsWithStartDate:start
                                                                        endDate:end
                                                                      calendars:nil];
                NSArray<EKEvent *> *events = predicate ? [store eventsMatchingPredicate:predicate] : nil;
                if (events != nil && events.count <= SIGIL_CAL_MAX_EVENTS) {
                    NSMutableArray<NSDictionary *> *rows = [NSMutableArray arrayWithCapacity:events.count];
                    BOOL failed = NO;
                    for (EKEvent *event in events) {
                        NSString *identifier = event.eventIdentifier;
                        if (identifier == nil || event.startDate == nil || event.endDate == nil) continue;
                        NSString *title = event.title;
                        NSString *url = [event.URL absoluteString];
                        NSString *location = event.location;
                        NSString *notes = event.notes;
                        // Field bounds are enforced before any
                        // row is built or serialized, so one huge
                        // note cannot force an unbounded JSON
                        // allocation; the whole read fails closed.
                        if ([identifier lengthOfBytesUsingEncoding:NSUTF8StringEncoding] == 0 ||
                            sigil_cal_over_limit(identifier, SIGIL_CAL_MAX_ID_BYTES) ||
                            sigil_cal_over_limit(title, SIGIL_CAL_MAX_TITLE_BYTES) ||
                            sigil_cal_over_limit(url, SIGIL_CAL_MAX_TEXT_BYTES) ||
                            sigil_cal_over_limit(location, SIGIL_CAL_MAX_TEXT_BYTES) ||
                            sigil_cal_over_limit(notes, SIGIL_CAL_MAX_TEXT_BYTES)) {
                            failed = YES;
                            break;
                        }
                        BOOL declined = NO;
                        for (EKParticipant *person in event.attendees) {
                            if (person.isCurrentUser && person.participantStatus == EKParticipantStatusDeclined) {
                                declined = YES;
                                break;
                            }
                        }
                        NSDictionary *row = @{
                            @"id": identifier,
                            @"start": @((int64_t)[event.startDate timeIntervalSince1970]),
                            @"end": @((int64_t)[event.endDate timeIntervalSince1970]),
                            @"title": title != nil ? title : @"",
                            @"all_day": @(event.isAllDay),
                            // Boxing a C comparison yields an integer, not a JSON boolean.
                            @"cancelled": event.status == EKEventStatusCanceled ? @YES : @NO,
                            @"declined": @(declined),
                            @"url": sigil_cal_string_or_null(url),
                            @"location": sigil_cal_string_or_null(location),
                            @"notes": sigil_cal_string_or_null(notes),
                        };
                        [rows addObject:row];
                    }
                    if (!failed) {
                        NSError *error = nil;
                        NSData *data = [NSJSONSerialization dataWithJSONObject:rows options:0 error:&error];
                        if (data != nil && error == nil && data.length <= SIGIL_CAL_MAX_JSON_BYTES) {
                            if (data.length > cap) {
                                code = -2;
                            } else if (out == NULL && data.length > 0) {
                                code = -1;
                            } else {
                                if (data.length > 0) memcpy(out, data.bytes, data.length);
                                code = (int64_t)data.length;
                            }
                        }
                    }
                }
            }
        } @catch (NSException *exception) {
            (void)exception;
            code = -1;
        } @finally {
            [lock unlock];
        }
        return code;
    }
}
