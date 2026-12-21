use std::sync::{Arc, mpsc};
use std::thread;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::Bool;
use objc2_event_kit::{
    EKAuthorizationStatus as Status, EKEntityType, EKEvent, EKEventStatus, EKEventStore,
    EKParticipantStatus,
};
use objc2_foundation::{NSArray, NSDate, NSError};
use sigil_calendar::{Access, Event, Failure, Provider};

type Completion = Box<dyn FnOnce(Result<Access, Failure>) + Send>;

enum Job {
    Request(Completion),
    Read(i64, i64, mpsc::Sender<Result<Vec<Event>, Failure>>),
}

struct Calendar(mpsc::Sender<Job>);

pub(super) fn provider() -> Arc<dyn Provider> {
    let (send, jobs) = mpsc::channel();
    // A failed spawn disconnects the channel, making both operations unavailable.
    let _ = thread::Builder::new()
        .name("calendar".into())
        .spawn(move || {
            let mut store = None;
            for job in jobs {
                autoreleasepool(|_| {
                    // SAFETY: The store is created, used and released on this worker alone.
                    let store = store.get_or_insert_with(|| unsafe { EKEventStore::new() });
                    match job {
                        Job::Request(done) => done(request(store)),
                        Job::Read(from, until, reply) => {
                            let _ = reply.send(read(store, from, until));
                        }
                    }
                });
            }
        });
    Arc::new(Calendar(send))
}

pub(super) fn access() -> Access {
    // SAFETY: This class method only inspects authorization for a valid entity type.
    match unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) } {
        Status::NotDetermined => Access::Unknown,
        Status::Restricted => Access::Restricted,
        Status::Denied => Access::Denied,
        // The SDK defines macOS 13's Authorized as an alias of FullAccess.
        Status::FullAccess => Access::Readable,
        Status::WriteOnly => Access::WriteOnly,
        _ => Access::Unsupported,
    }
}

impl Provider for Calendar {
    fn access(&self) -> Access {
        access()
    }

    fn request(&self, done: Completion) {
        if let Err(mpsc::SendError(Job::Request(done))) = self.0.send(Job::Request(done)) {
            done(Err(Failure::Unavailable));
        }
    }

    fn events(&self, from: i64, until: i64) -> Result<Vec<Event>, Failure> {
        let (send, reply) = mpsc::channel();
        self.0
            .send(Job::Read(from, until, send))
            .map_err(|_| Failure::Unavailable)?;
        reply.recv().map_err(|_| Failure::Unavailable)?
    }
}

fn request(store: &EKEventStore) -> Result<Access, Failure> {
    let current = access();
    if !matches!(current, Access::Unknown | Access::WriteOnly) {
        return Ok(current);
    }

    let (send, reply) = mpsc::channel();
    let completion = RcBlock::new(move |_: Bool, error: *mut NSError| {
        let _ = send.send(error.is_null());
    });
    // SAFETY: The block lives through completion on EventKit's callback queue,
    // captures only a thread-safe sender and never dereferences the native error.
    unsafe {
        if objc2::available!(macos = 14.0) {
            store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&completion));
        } else {
            #[allow(deprecated)]
            store.requestAccessToEntityType_completion(
                EKEntityType::Event,
                RcBlock::as_ptr(&completion),
            );
        }
    }
    match reply.recv() {
        Ok(true) => Ok(access()),
        _ => Err(Failure::Unavailable),
    }
}

fn read(store: &EKEventStore, from: i64, until: i64) -> Result<Vec<Event>, Failure> {
    let current = access();
    if current != Access::Readable {
        return Err(Failure::Access(current));
    }
    let start = NSDate::dateWithTimeIntervalSince1970(from as f64);
    let end = NSDate::dateWithTimeIntervalSince1970(until as f64);
    // SAFETY: The predicate belongs to this store. EventKit documents a possible
    // nil result despite the binding's non-null return type.
    let events: Option<Retained<NSArray<EKEvent>>> = unsafe {
        let predicate = store.predicateForEventsWithStartDate_endDate_calendars(&start, &end, None);
        objc2::msg_send![store, eventsMatchingPredicate: &*predicate]
    };
    Ok(events
        .ok_or(Failure::Unavailable)?
        .iter()
        .filter_map(|event| occurrence(&event))
        .collect())
}

fn occurrence(event: &EKEvent) -> Option<Event> {
    // SAFETY: Read only retained results of the worker's query, without mutating
    // either collection. All returned strings and timestamps are owned by Rust.
    unsafe {
        Some(Event {
            id: event.eventIdentifier()?.to_string(),
            start: event.startDate().timeIntervalSince1970() as i64,
            end: event.endDate().timeIntervalSince1970() as i64,
            title: event.title().to_string(),
            all_day: event.isAllDay(),
            cancelled: event.status() == EKEventStatus::Canceled,
            declined: event.attendees().is_some_and(|people| {
                people.iter().any(|person| {
                    person.isCurrentUser()
                        && person.participantStatus() == EKParticipantStatus::Declined
                })
            }),
            url: event
                .URL()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string()),
            location: event.location().map(|value| value.to_string()),
            notes: event.notes().map(|value| value.to_string()),
        })
    }
}
