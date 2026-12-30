//! Process probes for the native Blood processes plugin: two C ABI
//! symbols only, no ranking, no signaling, no logging.
//! `sigil_process_rows` returns the byte count written or -1.
//! `sigil_process_start` returns start seconds (>= 0), -1 error,
//! -2 foreign-owned, -3 missing/dead. Output is unspecified on
//! failure.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;

use serde::Serialize;
use sysinfo::{
    Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
};

#[cfg(target_os = "macos")]
use std::collections::HashMap;

/// Hard upper bound for one rows payload.
const MAX_ROWS_BYTES: usize = 16 * 1024 * 1024;

/// Mirrors Row in native/plugins/processes/processes.blood.
#[derive(Serialize)]
struct Row {
    pid: u32,
    start: u64,
    name: String,
    executable: String,
    command: String,
    ports: Vec<u16>,
    memory: u64,
}

fn effective_cap(cap: u64) -> usize {
    usize::try_from(cap)
        .unwrap_or(usize::MAX)
        .min(MAX_ROWS_BYTES)
}

/// Serializes rows as JSON into `out`, returning bytes written.
/// Fails if the JSON does not fit in `out`.
fn write_rows(rows: &[Row], out: &mut [u8]) -> Result<usize, ()> {
    let initial = out.len();
    let mut remaining = out;
    serde_json::to_writer(&mut remaining, rows).map_err(|_| ())?;
    let len = initial - remaining.len();
    if len == 0 { Err(()) } else { Ok(len) }
}

fn owned(process: &Process) -> bool {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    process.user_id().is_some_and(|id| **id == uid)
}

fn live(process: &Process) -> bool {
    !matches!(
        process.status(),
        ProcessStatus::Zombie | ProcessStatus::Dead
    )
}

fn identity() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .without_tasks()
        .with_user(UpdateKind::Always)
}

/// TCP-listen ports per pid, macOS only; other platforms report
/// none (Blood handles Linux procfs itself).
#[cfg(target_os = "macos")]
fn listening_ports() -> HashMap<u32, Vec<u16>> {
    use listeners::{Protocol, SocketState};

    let mut ports = HashMap::<u32, Vec<u16>>::new();
    for listener in listeners::get_all().unwrap_or_default() {
        let pid = listener.process.pid;
        if listener.protocol == Protocol::TCP && listener.state == SocketState::Listen {
            ports.entry(pid).or_default().push(listener.socket.port());
        }
    }
    ports
}

fn collect_rows() -> Result<Vec<Row>, ()> {
    let mut system = System::new().map_err(|_| ())?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        identity()
            .with_memory()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    let exclude = std::process::id();
    let mut rows = Vec::new();
    for (id, process) in system.processes() {
        let pid = id.as_u32();
        if pid == 0 || pid == exclude || !owned(process) || !live(process) {
            continue;
        }
        rows.push(Row {
            pid,
            start: process.start_time(),
            name: process.name().to_string_lossy().into_owned(),
            executable: process
                .exe()
                .map(|path| path.as_os_str())
                .filter(|path| !path.is_empty())
                .or_else(|| {
                    process
                        .cmd()
                        .first()
                        .map(|arg| arg.as_os_str())
                        .filter(|arg| !arg.is_empty())
                })
                .unwrap_or_else(|| process.name())
                .to_string_lossy()
                .into_owned(),
            command: process
                .cmd()
                .iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            ports: Vec::new(),
            memory: process.memory(),
        });
    }
    // Unsorted: only each row's own port list is normalized.
    #[cfg(target_os = "macos")]
    {
        let mut ports = listening_ports();
        for row in &mut rows {
            row.ports = ports.remove(&row.pid).unwrap_or_default();
            row.ports.sort_unstable();
            row.ports.dedup();
        }
    }
    Ok(rows)
}

/// Maps one observation to sigil_process_start's result.
fn start_from_observation(observed: Option<(bool, bool, u64)>) -> i64 {
    match observed {
        None => -3,
        Some((false, _, _)) => -3,
        Some((true, false, _)) => -2,
        Some((true, true, start)) => i64::try_from(start).unwrap_or(-1),
    }
}

fn start_inner(pid: u32) -> i64 {
    if pid == 0 {
        return -3;
    }
    let Ok(mut system) = System::new() else {
        return -1;
    };
    let id = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[id]), true, identity());
    let observed = system
        .process(id)
        .map(|process| (live(process), owned(process), process.start_time()));
    start_from_observation(observed)
}

/// Writes the JSON rows array to `out` and returns its byte count,
/// or -1 on any failure (null/zero cap, probe or write error,
/// insufficient capacity, caught panic). On failure the contents
/// of `out` are unspecified.
///
/// # Safety
///
/// `out` must be null, or must point to `cap` initialized,
/// writable bytes that are disjoint from all other memory accessed
/// during the call (no other live reference or pointer may alias
/// that range). At most `min(cap, 16 MiB)` bytes are accessed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_process_rows(out: *mut u8, cap: u64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if out.is_null() || cap == 0 {
            return -1;
        }
        // SAFETY: per this function's contract, out is non-null
        // here and valid for writes of effective_cap(cap) bytes,
        // which is <= cap and <= the caller-guaranteed range.
        let buf = unsafe { slice::from_raw_parts_mut(out, effective_cap(cap)) };
        let Ok(rows) = collect_rows() else {
            return -1;
        };
        match write_rows(&rows, buf) {
            Ok(len) => i64::try_from(len).unwrap_or(-1),
            Err(()) => -1,
        }
    }))
    .unwrap_or(-1)
}

/// Returns start seconds (>= 0), -1 error, -2 foreign-owned, or
/// -3 missing/dead. Never panics across the FFI.
#[unsafe(no_mangle)]
pub extern "C" fn sigil_process_start(pid: u32) -> i64 {
    catch_unwind(AssertUnwindSafe(|| start_inner(pid))).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    fn synthetic_rows() -> Vec<Row> {
        vec![
            Row {
                pid: 4242,
                start: 1_700_000_000,
                name: "worker".into(),
                executable: "/usr/bin/worker".into(),
                command: "worker --flag value".into(),
                ports: vec![8080, 443],
                memory: 65_536,
            },
            Row {
                pid: 7,
                start: 0,
                name: "quo\"te\\back\nline".into(),
                executable: String::new(),
                command: "tab\tchar".into(),
                ports: Vec::new(),
                memory: 0,
            },
        ]
    }

    #[test]
    fn write_rows_exact_json_with_escapes() {
        let mut buf = [0u8; 4096];
        let len = write_rows(&synthetic_rows(), &mut buf).unwrap();
        let expected = "[{\"pid\":4242,\"start\":1700000000,\"name\":\"worker\",\"executable\":\"/usr/bin/worker\",\"command\":\"worker --flag value\",\"ports\":[8080,443],\"memory\":65536},{\"pid\":7,\"start\":0,\"name\":\"quo\\\"te\\\\back\\nline\",\"executable\":\"\",\"command\":\"tab\\tchar\",\"ports\":[],\"memory\":0}]";
        assert_eq!(&buf[..len], expected.as_bytes());
    }

    #[test]
    fn write_rows_empty_and_caps() {
        let mut two = [0u8; 2];
        assert_eq!(write_rows(&[], &mut two).unwrap(), 2);
        assert_eq!(&two, b"[]");
        let mut one = [0u8; 1];
        assert!(write_rows(&[], &mut one).is_err());
        assert!(write_rows(&[], &mut []).is_err());

        let rows = synthetic_rows();
        let mut big = vec![0u8; 4096];
        let len = write_rows(&rows, &mut big).unwrap();
        let mut exact = vec![0u8; len];
        assert_eq!(write_rows(&rows, &mut exact).unwrap(), len);
        assert_eq!(exact, big[..len]);
        let mut short = vec![0u8; len - 1];
        assert!(write_rows(&rows, &mut short).is_err());
    }

    #[test]
    fn effective_cap_clamps_to_16_mib() {
        assert_eq!(effective_cap(0), 0);
        assert_eq!(effective_cap(5), 5);
        assert_eq!(effective_cap(MAX_ROWS_BYTES as u64), MAX_ROWS_BYTES);
        assert_eq!(effective_cap(MAX_ROWS_BYTES as u64 + 1), MAX_ROWS_BYTES);
        assert_eq!(effective_cap(u64::MAX), MAX_ROWS_BYTES);
    }

    #[test]
    fn rows_rejects_null_and_zero_cap_without_writing() {
        // Returns before any process probe.
        // SAFETY: null out is the rejected case under test.
        unsafe {
            assert_eq!(sigil_process_rows(ptr::null_mut(), 4096), -1);
            assert_eq!(sigil_process_rows(ptr::null_mut(), 0), -1);
        }
        let mut buffer = [0xABu8; 16];
        // SAFETY: zero-capacity writable buffer; nothing may be written.
        assert_eq!(unsafe { sigil_process_rows(buffer.as_mut_ptr(), 0) }, -1);
        assert_eq!(buffer, [0xABu8; 16]);
    }

    #[test]
    fn start_identity_mapping() {
        assert_eq!(start_from_observation(None), -3);
        assert_eq!(start_from_observation(Some((false, true, 100))), -3);
        assert_eq!(start_from_observation(Some((false, false, 100))), -3);
        assert_eq!(start_from_observation(Some((true, false, 100))), -2);
        assert_eq!(start_from_observation(Some((true, true, 0))), 0);
        assert_eq!(start_from_observation(Some((true, true, 100))), 100);
        assert_eq!(start_from_observation(Some((true, true, u64::MAX))), -1);
        assert_eq!(sigil_process_start(0), -3);
    }
}
