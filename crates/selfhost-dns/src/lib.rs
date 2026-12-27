//! Local Pi-hole-style DNS record responder.
//!
//! Answers A queries for a user-supplied domain → IP table and either NXDOMAINs
//! everything else (default) or forwards it to a real upstream resolver. Ported
//! from `playstation_studio/ps4_manager/dns_tools/local_dns_server.py`; the
//! wire-format behaviour and record file schema are identical, so existing
//! `dns_records.json` files from the Python app keep working.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 53;
pub const DEFAULT_TTL: u32 = 60;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_UDP_PAYLOAD: usize = 512;

/// One row in the user-editable records table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub domain: String,
    pub ip: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

/// Compiled, lower-cased domain → IP map used at query time.
pub type Table = std::collections::HashMap<String, String>;

/// Load a records JSON file into the fast lookup table. Disabled rows and
/// rows with empty `domain`/`ip` are dropped.
pub fn load_records(path: &Path) -> Result<Table> {
    let bytes = std::fs::read(path)?;
    let rows: Vec<Record> = serde_json::from_slice(&bytes)?;
    Ok(compile(rows))
}

/// Compile a `Vec<Record>` into the fast lookup table. Public so GUI callers
/// can feed in-memory records straight through without a disk round-trip.
pub fn compile(rows: Vec<Record>) -> Table {
    let mut out = Table::new();
    for row in rows {
        if !row.enabled {
            continue;
        }
        let domain = row.domain.trim().to_ascii_lowercase();
        let domain = domain.trim_end_matches('.').to_string();
        let ip = row.ip.trim().to_string();
        if !domain.is_empty() && !ip.is_empty() {
            out.insert(domain, ip);
        }
    }
    out
}

/// Bind + serve. Loops until `stop` flips to true or the socket errors fatally.
///
/// * `records` — compiled table; empty is rejected before calling.
/// * `port`    — UDP port (53 requires root/admin).
/// * `ttl`     — A-record TTL in seconds.
/// * `upstream`— optional fallback resolver. `None` → NXDOMAIN unmatched.
/// * `stop`    — flip to `true` to stop the loop (the UDP recv has a 500ms
///               timeout so the stop flag is observed quickly).
pub fn serve(
    records: Table,
    port: u16,
    ttl: u32,
    upstream: Option<&str>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    if records.is_empty() {
        return Err(anyhow!("No enabled records; add at least one."));
    }
    let sock = UdpSocket::bind(("0.0.0.0", port))
        .map_err(|e| anyhow!("Could not bind UDP {port}: {e}"))?;
    // Short timeout so the stop flag is checked promptly without burning CPU.
    sock.set_read_timeout(Some(Duration::from_millis(500)))?;

    tracing::info!(
        "Local DNS running on UDP {port}, {} record(s)",
        records.len()
    );
    for (d, ip) in &records {
        tracing::info!("  {d} -> {ip}");
    }

    let mut buf = [0u8; MAX_UDP_PAYLOAD];
    while !stop.load(Ordering::Relaxed) {
        let (n, src) = match sock.recv_from(&mut buf) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock
                || e.kind() == io::ErrorKind::TimedOut => continue,
            Err(_) => continue,
        };
        if n < 12 {
            continue;
        }
        let query = &buf[..n];
        let (name, name_end) = match decode_qname(query, 12) {
            Some(v) => v,
            None => continue,
        };
        if query.len() < name_end + 4 {
            continue;
        }
        let qtype = u16::from_be_bytes([query[name_end], query[name_end + 1]]);

        if let Some(ip) = records.get(&name) {
            tracing::debug!("{src} asked {name} -> {ip}");
            if let Ok(resp) = build_response(query, qtype, Some(ip), ttl) {
                let _ = sock.send_to(&resp, src);
            }
        } else if let Some(upstream_ip) = upstream {
            if let Some(reply) = forward(query, upstream_ip) {
                let _ = sock.send_to(&reply, src);
            }
        } else {
            tracing::debug!("{src} asked {name} -> NXDOMAIN");
            if let Ok(resp) = build_response(query, qtype, None, ttl) {
                let _ = sock.send_to(&resp, src);
            }
        }
    }
    tracing::info!("DNS responder stopped.");
    Ok(())
}

/// Decode a DNS question name starting at `offset`. Returns the dotted,
/// lower-cased name and the offset immediately past the terminating zero byte.
fn decode_qname(data: &[u8], mut offset: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    loop {
        let length = *data.get(offset)? as usize;
        if length == 0 {
            offset += 1;
            break;
        }
        // Reject compression pointers in the question (RFC 1035 forbids them
        // here anyway) and any label longer than 63 bytes.
        if length & 0xC0 != 0 || length > 63 {
            return None;
        }
        offset += 1;
        let label = data.get(offset..offset + length)?;
        labels.push(String::from_utf8_lossy(label).to_string());
        offset += length;
    }
    Some((labels.join(".").to_ascii_lowercase(), offset))
}

/// Build a DNS response: an A answer if `ip` is set, else NXDOMAIN.
fn build_response(query: &[u8], qtype: u16, ip: Option<&str>, ttl: u32) -> Result<Vec<u8>> {
    let (_, name_end) = decode_qname(query, 12).ok_or_else(|| anyhow!("bad qname"))?;
    let question = &query[12..name_end + 4];

    let rcode: u16 = if ip.is_some() { 0 } else { 3 };
    let flags: u16 = 0x8180 | rcode;
    let answers: u16 = if ip.is_some() && qtype == 1 { 1 } else { 0 };

    let mut out = Vec::with_capacity(32 + question.len() + 16);
    out.extend_from_slice(&query[0..2]); // txn id
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // qdcount
    out.extend_from_slice(&answers.to_be_bytes()); // ancount
    out.extend_from_slice(&0u16.to_be_bytes()); // nscount
    out.extend_from_slice(&0u16.to_be_bytes()); // arcount
    out.extend_from_slice(question);

    if answers == 1 {
        let ip = ip.expect("answers=1 implies ip=Some");
        let octets: Vec<u8> = ip
            .split('.')
            .map(|p| p.parse::<u8>().map_err(|e| anyhow!("bad ip {ip}: {e}")))
            .collect::<Result<_>>()?;
        if octets.len() != 4 {
            return Err(anyhow!("bad ip {ip}: need 4 octets"));
        }
        out.extend_from_slice(&[0xC0, 0x0C]); // name pointer to question
        out.extend_from_slice(&1u16.to_be_bytes()); // TYPE A
        out.extend_from_slice(&1u16.to_be_bytes()); // CLASS IN
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&4u16.to_be_bytes()); // rdlength
        out.extend_from_slice(&octets);
    }
    Ok(out)
}

/// Forward a raw query to `upstream` and return its reply, if any.
fn forward(query: &[u8], upstream: &str) -> Option<Vec<u8>> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.set_read_timeout(Some(UPSTREAM_TIMEOUT)).ok()?;
    let addr: SocketAddr = format!("{upstream}:53").parse().ok()?;
    sock.send_to(query, addr).ok()?;
    let mut buf = [0u8; 4096];
    let (n, _) = sock.recv_from(&mut buf).ok()?;
    Some(buf[..n].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_filters_disabled_and_blank() {
        let rows = vec![
            Record { domain: "a.com".into(), ip: "1.1.1.1".into(), enabled: true },
            Record { domain: "b.com".into(), ip: "2.2.2.2".into(), enabled: false },
            Record { domain: "".into(), ip: "3.3.3.3".into(), enabled: true },
            Record { domain: "C.COM.".into(), ip: " 4.4.4.4 ".into(), enabled: true },
        ];
        let table = compile(rows);
        assert_eq!(table.get("a.com"), Some(&"1.1.1.1".to_string()));
        assert!(!table.contains_key("b.com"));
        assert_eq!(table.get("c.com"), Some(&"4.4.4.4".to_string()));
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn decode_qname_simple() {
        // "example.com" encoded + terminator
        let mut q = vec![0u8; 12];
        q.extend_from_slice(&[7, b'e', b'x', b'a', b'm', b'p', b'l', b'e']);
        q.extend_from_slice(&[3, b'c', b'o', b'm', 0]);
        q.extend_from_slice(&[0, 1, 0, 1]); // qtype A, qclass IN
        let (name, end) = decode_qname(&q, 12).unwrap();
        assert_eq!(name, "example.com");
        assert_eq!(end, 12 + 13);
    }

    #[test]
    fn build_response_a_record() {
        let mut q = vec![0xAB, 0xCD, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        q.extend_from_slice(&[7, b'e', b'x', b'a', b'm', b'p', b'l', b'e']);
        q.extend_from_slice(&[3, b'c', b'o', b'm', 0]);
        q.extend_from_slice(&[0, 1, 0, 1]);
        let resp = build_response(&q, 1, Some("192.168.1.50"), 60).unwrap();
        // txn id preserved
        assert_eq!(&resp[0..2], &[0xAB, 0xCD]);
        // ancount = 1
        assert_eq!(&resp[6..8], &[0, 1]);
        // tail: 4 bytes of A record
        let tail = &resp[resp.len() - 4..];
        assert_eq!(tail, &[192, 168, 1, 50]);
    }

    #[test]
    fn build_response_nxdomain_when_no_ip() {
        let mut q = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        q.extend_from_slice(&[3, b'a', b'b', b'c', 0]);
        q.extend_from_slice(&[0, 1, 0, 1]);
        let resp = build_response(&q, 1, None, 60).unwrap();
        // flags low nibble = 3 (NXDOMAIN)
        assert_eq!(resp[3] & 0x0F, 3);
        // ancount = 0
        assert_eq!(&resp[6..8], &[0, 0]);
    }
}
