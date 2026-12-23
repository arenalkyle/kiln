//! The listening TCP ports of processes: `/proc` on Linux, `lsof` on macOS, `netstat` on
//! Windows. When they cannot be read there are none. All parsers are tested on every system.

#![cfg_attr(not(test), allow(dead_code))]

use std::collections::{BTreeSet, HashMap, HashSet};

type Ports = HashMap<u32, BTreeSet<u16>>;

/// The ports each of `pids` listens on.
#[cfg(target_os = "linux")]
pub(super) fn listening(pids: &HashSet<u32>) -> Ports {
    let mut sockets = HashMap::new();
    for file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = std::fs::read_to_string(file) {
            sockets.extend(proc_net(&text));
        }
    }
    let mut out = Ports::new();
    for &pid in pids {
        let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for link in dir
            .flatten()
            .filter_map(|e| std::fs::read_link(e.path()).ok())
        {
            if let Some(port) = socket_inode(&link.to_string_lossy()).and_then(|i| sockets.get(&i))
            {
                out.entry(pid).or_default().insert(*port);
            }
        }
    }
    out
}

/// The ports each of `pids` listens on.
#[cfg(target_os = "macos")]
pub(super) fn listening(pids: &HashSet<u32>) -> Ports {
    let out = std::process::Command::new("lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"])
        .stdin(std::process::Stdio::null())
        .output();
    // `lsof` exits 1 when some files could not be read; what it printed still holds.
    let mut ports = out.map_or_else(
        |_| Ports::new(),
        |o| lsof(&String::from_utf8_lossy(&o.stdout)),
    );
    ports.retain(|pid, _| pids.contains(pid));
    ports
}

/// The ports each of `pids` listens on.
#[cfg(windows)]
pub(super) fn listening(pids: &HashSet<u32>) -> Ports {
    use std::os::windows::process::CommandExt;
    let mut ports = Ports::new();
    for protocol in ["TCP", "TCPv6"] {
        let out = std::process::Command::new("netstat")
            .args(["-ano", "-p", protocol])
            .stdin(std::process::Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        if let Ok(out) = out {
            for (pid, found) in netstat(&String::from_utf8_lossy(&out.stdout)) {
                ports.entry(pid).or_default().extend(found);
            }
        }
    }
    ports.retain(|pid, _| pids.contains(pid));
    ports
}

/// The port after the last `:` of an address.
fn port_of(address: &str) -> Option<u16> {
    address.rsplit_once(':')?.1.parse().ok()
}

/// `(inode, port)` of the listening sockets in `/proc/net/tcp` or `tcp6`.
fn proc_net(text: &str) -> Vec<(u64, u16)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let local = fields.nth(1)?;
            // State 0A is LISTEN.
            if fields.nth(1)? != "0A" {
                return None;
            }
            let inode = fields.nth(5)?.parse().ok()?;
            let port = u16::from_str_radix(local.rsplit_once(':')?.1, 16).ok()?;
            Some((inode, port))
        })
        .collect()
}

/// The inode of a `/proc/<pid>/fd` link to a socket.
fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// `lsof -F pn`: a `p` line names the process of the `n` lines after it.
fn lsof(text: &str) -> Ports {
    let mut out = Ports::new();
    let mut pid = None;
    for line in text.lines() {
        if let Some(id) = line.strip_prefix('p') {
            pid = id.parse().ok();
        } else if let (Some(pid), Some(port)) = (pid, line.strip_prefix('n').and_then(port_of)) {
            out.entry(pid).or_default().insert(port);
        }
    }
    out
}

/// `netstat -ano`. The state is translated, so a listening line is known by its remote port 0.
fn netstat(text: &str) -> Ports {
    let mut out = Ports::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [protocol, local, remote, .., pid] = fields[..] else {
            continue;
        };
        if protocol.starts_with("TCP")
            && port_of(remote) == Some(0)
            && let (Some(port), Ok(pid)) = (port_of(local), pid.parse())
        {
            out.entry(pid).or_default().insert(port);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ports(of: &Ports, pid: u32) -> Vec<u16> {
        of.get(&pid).into_iter().flatten().copied().collect()
    }

    #[test]
    fn proc_net_lists_listening_sockets() {
        let text = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 0100007F:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0000000000000000 100 0 0 10 0\n\
   1: 0100007F:9C40 0100007F:1435 01 00000000:00000000 00:00000000 00000000  1000        0 4243 1 0000000000000000 20 4 30 10 -1\n\
   2: 00000000000000000000000000000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4244 1 0000000000000000 100 0 0 10 0\n";
        assert_eq!(proc_net(text), [(4242, 5173), (4244, 3000)]);
        assert_eq!(socket_inode("socket:[4242]"), Some(4242));
        assert_eq!(socket_inode("pipe:[4242]"), None);
    }

    #[test]
    fn lsof_lists_ports_by_process() {
        let found = lsof("p501\nf23\nn*:3000\nf24\nn[::1]:5173\np77\nf3\nn127.0.0.1:8080\n");
        assert_eq!(ports(&found, 501), [3000, 5173]);
        assert_eq!(ports(&found, 77), [8080]);
    }

    #[test]
    fn netstat_is_read_in_english_and_in_german() {
        let english = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:3000           0.0.0.0:0              LISTENING       812\r\n  TCP    127.0.0.1:50000        127.0.0.1:3000         ESTABLISHED     900\r\n  TCP    [::]:5173              [::]:0                 LISTENING       812\r\n";
        assert_eq!(ports(&netstat(english), 812), [3000, 5173]);
        assert_eq!(ports(&netstat(english), 900), [0u16; 0]);
        let german = "\r\nAktive Verbindungen\r\n\r\n  Proto  Lokale Adresse         Remoteadresse          Status           PID\r\n  TCP    0.0.0.0:8000           0.0.0.0:0              ABH\u{FFFD}REN         44\r\n  TCP    10.0.0.2:8000          10.0.0.3:61000         HERGESTELLT      44\r\n  TCP    [::1]:9000             [::]:0                 ABH\u{FFFD}REN         45\r\n";
        assert_eq!(ports(&netstat(german), 44), [8000]);
        assert_eq!(ports(&netstat(german), 45), [9000]);
    }
}
