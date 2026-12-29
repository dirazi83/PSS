//! Finds consoles on the local network, as `playstation_studio/shared/discovery.py` does:
//! Sony's discovery broadcast, plus a look for the ports homebrew installers open.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde::Serialize;

/// Port and protocol version of the discovery broadcast: PS4, PS5.
const DISCOVERY: [(u16, &str); 2] = [(987, "00020020"), (9302, "00030010")];
/// Homebrew ports, and the console each one suggests.
const PORTS: [(u16, &str); 4] = [(9021, "PS5"), (9090, "PS5"), (9020, "PS4"), (12800, "PS4")];
/// Together with [`PORTS`] this stays under the 256 open files a Mac app may have.
const WORKERS: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Console {
    pub ip: String,
    /// `PS4` or `PS5`; a guess unless `announced`.
    pub kind: String,
    pub name: String,
    /// It answered the discovery broadcast, so it is a console for certain.
    pub announced: bool,
    pub ports: Vec<u16>,
}

/// Takes about four seconds.
// shortcut: only the /24 network of the main connection, widen it if someone has a larger one.
pub fn discover() -> Result<Vec<Console>> {
    let IpAddr::V4(own) = crate::queue::local_ip(SocketAddr::from(([8, 8, 8, 8], 80)))? else { unreachable!() };
    if own.is_loopback() {
        bail!("This computer is not connected to a network.");
    }
    let [a, b, c, _] = own.octets();
    let hosts: Vec<Ipv4Addr> = (1..255).map(|d| Ipv4Addr::new(a, b, c, d)).filter(|ip| *ip != own).collect();
    let mut found: BTreeMap<Ipv4Addr, Console> = BTreeMap::new();
    std::thread::scope(|scope| {
        let probes: Vec<_> = hosts
            .chunks(hosts.len().div_ceil(WORKERS))
            .map(|hosts| scope.spawn(|| hosts.iter().map(|ip| (*ip, open_ports(*ip))).collect::<Vec<_>>()))
            .collect();
        // A network that forbids broadcasts still gets the port check.
        found = broadcast(Ipv4Addr::new(a, b, c, 255)).unwrap_or_default();
        for (ip, ports) in probes.into_iter().flat_map(|probe| probe.join().unwrap()) {
            if !ports.is_empty() || found.contains_key(&ip) {
                let console = found.entry(ip).or_default();
                if console.kind.is_empty() {
                    let hint = PORTS.iter().find(|(port, _)| ports.contains(port));
                    console.kind = hint.map_or("", |(_, kind)| kind).into();
                }
                console.ports = ports;
            }
        }
    });
    Ok(found.into_iter().map(|(ip, console)| Console { ip: ip.to_string(), ..console }).collect())
}

fn open_ports(ip: Ipv4Addr) -> Vec<u16> {
    let open = |port| TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_millis(250)).is_ok();
    PORTS.iter().map(|(port, _)| *port).filter(|port| open(*port)).collect()
}

fn broadcast(subnet: Ipv4Addr) -> Result<BTreeMap<Ipv4Addr, Console>> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(400)))?;
    for (port, version) in DISCOVERY {
        let message = format!("SRCH * HTTP/1.1\ndevice-discovery-protocol-version:{version}\n");
        for target in [subnet, Ipv4Addr::BROADCAST] {
            let _ = socket.send_to(message.as_bytes(), (target, port));
        }
    }
    let mut found = BTreeMap::new();
    let (started, mut buffer) = (Instant::now(), [0; 2048]);
    while started.elapsed() < Duration::from_millis(2500) {
        let Ok((size, SocketAddr::V4(from))) = socket.recv_from(&mut buffer) else { continue };
        if let Some(console) = parse_answer(&String::from_utf8_lossy(&buffer[..size])) {
            found.insert(*from.ip(), console);
        }
    }
    Ok(found)
}

fn parse_answer(text: &str) -> Option<Console> {
    let field = |name: &str| {
        text.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_owned())
    };
    Some(Console {
        kind: field("host-type")?.to_uppercase(),
        name: field("host-name").unwrap_or_default(),
        announced: true,
        ..Console::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_discovery_answers() {
        let answer = "HTTP/1.1 200 Ok\r\nhost-id:0123456789AB\r\nhost-type:PS5\r\nhost-name:Living room: TV\r\n";
        let console = parse_answer(answer).unwrap();
        assert_eq!((console.kind.as_str(), console.name.as_str(), console.announced), ("PS5", "Living room: TV", true));
        assert_eq!(parse_answer("HTTP/1.1 404 Not Found\r\nserver: printer\r\n"), None);
    }

    /// Needs a console on the network: `cargo test -- --ignored --nocapture finds_consoles`
    #[test]
    #[ignore]
    fn finds_consoles_on_this_network() {
        println!("{:#?}", discover().unwrap());
    }
}
