use super::Script;
use std::{
    io::{self, Read},
    os::unix::{io::AsRawFd, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub trait Runner: Send + Sync {
    fn run(
        &self,
        script: &Script,
        args: &[String],
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String>;
    fn run_inline(
        &self,
        script: &Script,
        cancelled: &dyn Fn() -> bool,
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        if cancelled() {
            return Err("cancelled".into());
        }
        self.run(script, &[], output)
    }
}
pub struct Process(pub Duration);

pub fn working_dir(script: &Script) -> PathBuf {
    let path = Path::new(script.header.cwd.as_deref().unwrap_or("."));
    if let Ok(rest) = path.strip_prefix("~")
        && let Some(home) = std::env::home_dir()
    {
        return home.join(rest);
    }
    script.dir().join(path)
}

fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    // SAFETY: pipe owns this live descriptor, and F_GETFL/F_SETFL use integer flags.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn kill_group(child: &Child) {
    // SAFETY: process_group(0) made the child the leader of a dedicated group.
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
}

impl Runner for Process {
    fn run(
        &self,
        script: &Script,
        args: &[String],
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        self.execute(script, args, &|| false, output)
    }
    fn run_inline(
        &self,
        script: &Script,
        cancelled: &dyn Fn() -> bool,
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        self.execute(script, &[], cancelled, output)
    }
}
impl Process {
    fn execute(
        &self,
        script: &Script,
        args: &[String],
        cancelled: &dyn Fn() -> bool,
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        let cwd = working_dir(script);
        if !cwd.is_dir() {
            return Err(format!("Working directory not found: {}", cwd.display()));
        }
        if cancelled() {
            return Err("cancelled".into());
        }
        let mut child = Command::new(&script.path)
            .process_group(0)
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let start = Instant::now();
        let mut exited = None;
        let mut remaining = 16 * 1024 * 1024;
        let mut buf = [0; 8192];
        // Read both pipes on this worker. No reader can outlive the run, even if
        // a descendant escapes the group and inherits a write end.
        let result = (|| -> io::Result<i32> {
            nonblocking(&stdout)?;
            nonblocking(&stderr)?;
            loop {
                if cancelled() {
                    return Err(io::Error::other("cancelled"));
                }
                if exited.is_none() {
                    if let Some(status) = child.try_wait()? {
                        kill_group(&child);
                        exited = Some((status, Instant::now()));
                    } else if start.elapsed() >= self.0 {
                        return Err(io::Error::other("timed out"));
                    }
                }
                let mut progress = false;
                for (err, pipe) in [(false, &mut stdout as &mut dyn Read), (true, &mut stderr)] {
                    match pipe.read(&mut buf) {
                        Ok(0) => (),
                        Ok(n) => {
                            if n > remaining {
                                return Err(io::Error::other("output exceeded 16 MiB"));
                            }
                            remaining -= n;
                            output(err, &buf[..n]);
                            progress = true;
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) => {}
                        Err(e) => return Err(e),
                    }
                }
                if let Some((status, at)) = exited
                    && (!progress || at.elapsed() > Duration::from_millis(250))
                {
                    return status
                        .code()
                        .ok_or_else(|| io::Error::other("terminated by signal"));
                }
                if !progress {
                    thread::sleep(Duration::from_millis(10))
                }
            }
        })();
        if exited.is_none() {
            kill_group(&child);
            let _ = child.kill();
            let _ = child.wait();
        }
        result.map_err(|e| e.to_string())
    }
}
