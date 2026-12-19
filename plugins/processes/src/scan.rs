use listeners::{Protocol, SocketState};
use std::collections::HashMap;
use sysinfo::{
    Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
};

#[derive(Clone)]
pub(super) struct Row {
    pub pid: u32,
    pub start: u64,
    pub name: String,
    pub executable: String,
    pub command: String,
    pub ports: Vec<u16>,
    pub memory: u64,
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

pub(super) fn scan(exclude: u32) -> Result<Vec<Row>, String> {
    let mut system = System::new().map_err(|err| err.to_string())?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        identity()
            .with_memory()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    let mut ports = HashMap::<u32, Vec<u16>>::new();
    for listener in listeners::get_all().unwrap_or_default() {
        if listener.protocol == Protocol::TCP && listener.state == SocketState::Listen {
            ports
                .entry(listener.process.pid)
                .or_default()
                .push(listener.socket.port());
        }
    }
    let mut rows = Vec::new();
    for (id, process) in system.processes() {
        let pid = id.as_u32();
        if pid == 0 || pid == exclude || !owned(process) || !live(process) {
            continue;
        }
        let mut ports = ports.remove(&pid).unwrap_or_default();
        ports.sort_unstable();
        ports.dedup();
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
            ports,
            memory: process.memory(),
        });
    }
    rows.sort_by_cached_key(|row| (row.ports.is_empty(), row.name.to_lowercase(), row.pid));
    Ok(rows)
}

impl Row {
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, self.pid)
    }

    pub fn live_start(&self) -> Result<Option<u64>, String> {
        let mut system = System::new().map_err(|err| err.to_string())?;
        let pid = Pid::from_u32(self.pid);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, identity());
        let Some(process) = system.process(pid).filter(|p| live(p)) else {
            return Ok(None);
        };
        if !owned(process) {
            return Err("Permission denied".into());
        }
        Ok(Some(process.start_time()))
    }

    pub fn signal(&self, force: bool) -> Result<(), String> {
        let pid = self.pid as libc::pid_t;
        if pid <= 0 || self.pid == std::process::id() {
            return Err("Invalid target".into());
        }
        let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
        let Some(start) = self.live_start()? else {
            return Err(format!("{} already exited", self.label()));
        };
        if start != self.start {
            return Err(format!("PID {} was reused. No signal sent.", self.pid));
        }
        // SAFETY: a positive PID targets a single process, never a process group.
        if unsafe { libc::kill(pid, signal) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        Err(match error.raw_os_error() {
            Some(libc::EPERM) => "Permission denied".into(),
            Some(libc::ESRCH) => format!("{} already exited", self.label()),
            _ => error.to_string(),
        })
    }
}
