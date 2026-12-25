//! Whether another device is connected to a port on this machine, from the
//! system's own list of connections.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

pub const TABLES: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];

/// `01` in the state column.
const ESTABLISHED: &str = "01";

/// Why nothing may disturb this machine now, if another device is connected to
/// one of `ports`. `is`: that or `was`. `what`: what it would be disturbed by.
pub async fn reason(ports: &[u16], tables: &[PathBuf], is: &str, what: &str) -> Option<String> {
    let (ports, tables) = (ports.to_vec(), tables.to_vec());
    let port = tokio::task::spawn_blocking(move || port_in_use(&ports, &tables)).await.ok()??;
    Some(format!(
        "Another device {is} using port {port} on the machine Phoniquiti runs on, and a {what} could disturb it."
    ))
}

/// The first of `ports` that another device is connected to. A system without
/// these tables cannot tell, so there nothing counts as in use.
pub fn port_in_use(ports: &[u16], tables: &[PathBuf]) -> Option<u16> {
    if ports.is_empty() {
        return None;
    }
    let mut all = String::new();
    for table in tables {
        match std::fs::read_to_string(table) {
            Ok(text) => all.push_str(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("cannot tell who is connected, {}: {e}", table.display()),
        }
    }
    find(ports, &all)
}

fn find(ports: &[u16], tables: &str) -> Option<u16> {
    let connections: Vec<Connection> = tables.lines().filter_map(connection).collect();
    // Every address this machine has a connection on is its own. A connection
    // between two of its own addresses is in the list twice, once from each end.
    let own: HashSet<IpAddr> = connections.iter().map(|c| c.local.0).collect();
    let theirs = |c: &&Connection| !c.remote.is_loopback() && !own.contains(&c.remote);
    connections.iter().filter(theirs).map(|c| c.local.1).find(|port| ports.contains(port))
}

struct Connection {
    local: (IpAddr, u16),
    remote: IpAddr,
}

/// One line: number, local address, remote address, state, and more. `None`
/// for the heading and for anything that is not an established connection.
fn connection(line: &str) -> Option<Connection> {
    let mut columns = line.split_whitespace().skip(1);
    let (local, remote, state) = (columns.next()?, columns.next()?, columns.next()?);
    (state == ESTABLISHED).then_some(())?;
    Some(Connection { local: address(local)?, remote: address(remote)?.0 })
}

/// `0232A8C0:1F90` is 192.168.50.2, port 8080: the address as the processor
/// reads its four bytes as one number, the port as people write it. A long
/// address is four such numbers.
fn address(text: &str) -> Option<(IpAddr, u16)> {
    let (ip, port) = text.split_once(':')?;
    let word = |i: usize| Some(u32::from_str_radix(ip.get(i * 8..i * 8 + 8)?, 16).ok()?.to_ne_bytes());
    let ip = match ip.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(0)?)),
        32 => {
            let mut bytes = [0; 16];
            for (i, four) in bytes.chunks_exact_mut(4).enumerate() {
                four.copy_from_slice(&word(i)?);
            }
            // A program that listens on both kinds sees short addresses in
            // the long form.
            IpAddr::V6(Ipv6Addr::from(bytes)).to_canonical()
        }
        _ => return None,
    };
    Some((ip, u16::from_str_radix(port, 16).ok()?))
}

#[cfg(all(test, target_endian = "little"))]
mod tests {
    use super::*;

    const HEADING: &str =
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    const REST: &str = "00000000:00000000 00:00000000 00000000   998        0 41234 1 0000000000000000 20 4 30 10 -1";

    fn row(local: &str, remote: &str, state: &str) -> String {
        format!("   0: {local} {remote} {state} {REST}\n")
    }

    #[test]
    fn addresses() {
        let read = |s| address(s).map(|(ip, port)| format!("{ip} {port}"));
        assert_eq!(read("0232A8C0:1F90").as_deref(), Some("192.168.50.2 8080"));
        assert_eq!(read("0100007F:0016").as_deref(), Some("127.0.0.1 22"));
        assert_eq!(read("000000000000000000000000010000 00:0016"), None);
        assert_eq!(read("00000000000000000000000001000000:1FA0").as_deref(), Some("::1 8096"));
        assert_eq!(read("0000000000000000FFFF00004D32A8C0:1FA0").as_deref(), Some("192.168.50.77 8096"));
        assert_eq!(read("B80D0120000000000000000009000000:1FA0").as_deref(), Some("2001:db8::9 8096"));
        for bad in ["", ":", "0232A8C0", "0232A8C0:", "0232A8C0:1FFFF", "0232A8:1F90", "0232A8CG:1F90", "é232A8C:1F90"]
        {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn another_device_on_a_port() {
        // A phone, over the short and the long form.
        let phone = row("0232A8C0:1FA0", "4D32A8C0:C350", "01");
        let long = row("0000000000000000FFFF00000232A8C0:1FA0", "0000000000000000FFFF00004D32A8C0:C350", "01");
        for text in [&phone, &long, &format!("{HEADING}{phone}{HEADING}")] {
            assert_eq!(find(&[80, 8096], text), Some(8096));
            assert_eq!(find(&[8097], text), None);
        }
        // This machine is the phone's guest, not its host.
        assert_eq!(find(&[8096], &row("0232A8C0:C350", "4D32A8C0:1FA0", "01")), None);
    }

    #[test]
    fn what_does_not_count() {
        let listening = row("00000000:1FA0", "00000000:0000", "0A");
        let closing = row("0232A8C0:1FA0", "4D32A8C0:C350", "06");
        let loopback = row("0100007F:1FA0", "0100007F:C350", "01");
        let loopback6 = row("00000000000000000000000001000000:1FA0", "00000000000000000000000001000000:C350", "01");
        // To its own address, and between its cable and its Wi-Fi address.
        let itself = row("0232A8C0:1FA0", "0232A8C0:C350", "01");
        let both = row("0232A8C0:1FA0", "0332A8C0:C350", "01") + &row("0332A8C0:C350", "0232A8C0:1FA0", "01");
        for text in ["", HEADING, "x", "1: 2 3", &listening, &closing, &loopback, &loopback6, &itself, &both] {
            assert_eq!(find(&[8096], text), None, "{text}");
        }
    }

    #[test]
    fn a_system_without_the_tables() {
        let dir = tempfile::tempdir().unwrap();
        let (missing, table) = (dir.path().join("tcp"), dir.path().join("tcp6"));
        assert_eq!(port_in_use(&[8096], std::slice::from_ref(&missing)), None);
        std::fs::write(&table, row("0232A8C0:1FA0", "4D32A8C0:C350", "01")).unwrap();
        assert_eq!(port_in_use(&[8096], &[missing, table.clone()]), Some(8096));
        assert_eq!(port_in_use(&[], &[table]), None);
    }
}
