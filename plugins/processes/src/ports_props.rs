use crate::scan::scan;
use std::{
    net::{TcpListener, UdpSocket},
    os::fd::OwnedFd,
    process::{Child, Command},
};
use tear_pbt::prelude::*;

#[derive(Clone, Copy, Debug)]
enum Action {
    BindV4,
    BindV6,
    BindUdp,
    Close(usize),
    SpawnHolder(usize),
    KillHolder(usize),
}

struct Socket {
    fd: OwnedFd,
    port: u16,
    tcp: bool,
}

impl Socket {
    fn listen(addr: &str) -> Self {
        let listener = TcpListener::bind(addr).unwrap();
        let port = listener.local_addr().unwrap().port();
        Self {
            fd: listener.into(),
            port,
            tcp: true,
        }
    }

    fn udp() -> Self {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = udp.local_addr().unwrap().port();
        Self {
            fd: udp.into(),
            port,
            tcp: false,
        }
    }
}

struct Holder {
    child: Child,
    expected: Option<u16>,
}

impl Holder {
    fn spawn(socket: &Socket) -> Self {
        Self {
            child: Command::new("sleep")
                .arg("30")
                .stdin(socket.fd.try_clone().unwrap())
                .spawn()
                .unwrap(),
            expected: socket.tcp.then_some(socket.port),
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tear_pbt::test]
fn every_socket_holder() {
    use Action::*;
    let action = gens::constant_from([
        BindV4,
        BindV6,
        BindUdp,
        SpawnHolder(0),
        SpawnHolder(1),
        Close(0),
        Close(1),
        KillHolder(0),
        KillHolder(1),
    ]);
    property(gens::vec(action, 2..=6), |_, actions| {
        let mut sockets = Vec::new();
        let mut holders = Vec::new();
        for action in actions {
            match action {
                BindV4 => sockets.push(Socket::listen("127.0.0.1:0")),
                BindV6 => sockets.push(Socket::listen("[::1]:0")),
                BindUdp => sockets.push(Socket::udp()),
                Close(i) if i < sockets.len() => {
                    sockets.remove(i);
                }
                SpawnHolder(i) if i < sockets.len() => holders.push(Holder::spawn(&sockets[i])),
                KillHolder(i) if i < holders.len() => {
                    holders.remove(i);
                }
                _ => continue,
            }
            let rows = scan(0).unwrap();
            let ports = |pid| {
                &rows
                    .iter()
                    .find(|row| row.pid == pid)
                    .expect("live holder missing")
                    .ports
            };
            let own = ports(std::process::id());
            assert!(
                own.windows(2).all(|p| p[0] < p[1]),
                "ports must be sorted and unique"
            );
            for socket in sockets.iter().filter(|socket| socket.tcp) {
                assert!(
                    own.contains(&socket.port),
                    "parent must report every open TCP listener"
                );
            }
            for holder in &holders {
                assert_eq!(
                    ports(holder.child.id()),
                    holder.expected.as_slice(),
                    "child must report its inherited TCP listener or no ports for UDP"
                );
            }
        }
    })
    .example(vec![
        BindV4,
        SpawnHolder(0),
        SpawnHolder(0),
        Close(0),
        KillHolder(0),
    ])
    .example(vec![BindUdp, SpawnHolder(0)])
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn tcp_table() {
    use crate::ports::parse_listener;
    let cases = (
        gens::bool(),
        gens::constant_from([0u16, 1, 255, 256, 65534, 65535]),
        gens::constant_from(["0A", "01", "06", "07"]),
        gens::constant_from([0, 1, 123456, 1u64 << 32, u64::MAX]),
        gens::u8_range(0..=20),
    );
    property(cases, |_, (v6, port, state, inode, slot)| {
        let addr = if v6 {
            "00000000000000000000000001000000"
        } else {
            "0100007F"
        };
        let remote = "0".repeat(addr.len());
        let queues = "00000000:00000000 00:00000000 00000000";
        let prefix = format!("{slot:4}: {addr}:{port:04X} {remote}:0000 {state} {queues} 1000 0");
        let line = format!("{prefix} {inode} 1 0000000000000000 100 0 0 10 0");
        let expected = (state == "0A").then_some((inode, port));
        assert_eq!(
            parse_listener(&line),
            expected,
            "TCP LISTEN state and local port"
        );
        assert_eq!(parse_listener(&prefix), None, "missing inode");
        let bad_addr = line.replacen(addr, &format!("Z{}", &addr[1..]), 1);
        let bad_port = line.replacen(&format!(":{port:04X}"), ":ZZZZ", 1);
        assert_eq!(parse_listener(&bad_addr), None, "invalid address");
        assert_eq!(parse_listener(&bad_port), None, "invalid port");
        let header =
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when uid timeout inode";
        assert_eq!(parse_listener(header), None, "header");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn socket_links() {
    use crate::ports::socket_inode;
    use std::path::Path;
    property(
        gens::constant_from([0, 1, 12, 1u64 << 32, u64::MAX]),
        |_, n| {
            let socket = format!("socket:[{n}]");
            assert_eq!(socket_inode(Path::new(&socket)), Some(n), "socket inode");
            for link in [
                &format!("pipe:[{n}]"),
                "anon_inode:[eventfd]",
                "/dev/null",
                "socket:[]",
                "socket:[12a]",
                &format!("socket:[+{n}]"),
                &format!("{socket}x"),
                &format!("x{socket}"),
            ] {
                assert_eq!(
                    socket_inode(Path::new(link)),
                    None,
                    "unexpected socket link: {link}"
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
