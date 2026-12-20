use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::{fs, path::Path};

#[cfg(target_os = "linux")]
fn decimal(value: &str) -> Option<u64> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

#[cfg(target_os = "linux")]
pub(super) fn parse_listener(line: &str) -> Option<(u64, u16)> {
    let mut fields = line.split_ascii_whitespace();
    let local = fields.nth(1)?;
    if fields.nth(1)? != "0A" {
        return None;
    }
    let inode = decimal(fields.nth(5)?)?;
    let (address, port) = local.split_once(':')?;
    if !matches!(address.len(), 8 | 32)
        || !address.bytes().all(|b| b.is_ascii_hexdigit())
        || port.len() != 4
        || !port.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some((inode, u16::from_str_radix(port, 16).ok()?))
}

#[cfg(target_os = "linux")]
pub(super) fn socket_inode(link: &Path) -> Option<u64> {
    decimal(link.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?)
}

#[cfg(target_os = "linux")]
pub(super) fn listening(pids: &[u32]) -> HashMap<u32, Vec<u16>> {
    let mut listeners = HashMap::new();
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(table) = fs::read_to_string(path) {
            listeners.extend(table.lines().filter_map(parse_listener));
        }
    }

    // A fork can leave several processes holding the same listening socket.
    let mut ports = HashMap::<u32, Vec<u16>>::new();
    for &pid in pids {
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            if let Some(inode) = socket_inode(&link)
                && let Some(&port) = listeners.get(&inode)
            {
                ports.entry(pid).or_default().push(port);
            }
        }
    }
    ports
}

#[cfg(not(target_os = "linux"))]
pub(super) fn listening(_pids: &[u32]) -> HashMap<u32, Vec<u16>> {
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
