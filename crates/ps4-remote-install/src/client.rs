//! Clients for the three install protocols (PS4 RPI, PS5 DPI v2, PS5 DPI v1).

use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::OnceLock;

pub const PS4_API_PORT: u16 = 12800;
pub const DPI_V2_PORT: u16 = 12800;
pub const DPI_V1_PORT: u16 = 9090;

/// One of the three supported install methods.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    Ps4Rpi,
    Ps5DpiV2,
    Ps5DpiV1,
}

impl InstallMethod {
    pub fn api_port(self) -> u16 {
        match self {
            InstallMethod::Ps5DpiV1 => DPI_V1_PORT,
            _ => 12800,
        }
    }
}

/// Install outcome surfaced back to the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstallResult {
    /// Install completed on the console.
    Success { title: Option<String>, bytes: u64 },
    /// `0x80990015` — the package is already installed.
    AlreadyInstalled,
    /// Accepted by DPI — progress continues on the console; byte progress
    /// comes from the HTTP server side via [`crate::ServerEvent`].
    Accepted,
    /// Console refused / errored. `code` is the raw RPI/bgft code if any.
    Failed { message: String, code: Option<u64> },
}

/// Progress events emitted while an install is in flight (PS4 RPI only — the
/// DPI APIs just hand off to the console and report nothing further).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallEvent {
    /// 0-100 percent + a short ETA string.
    Progress { percent: u8, eta: String },
    /// One human-readable line for the UI log.
    Log(String),
}

/// Build the safe `http://ip:port/p/<hex>.pkg` URL for a relative path.
/// Mirrors the Python helper; the server-side route decodes it back.
pub fn pkg_alias_url(server_ip: &str, server_port: u16, rel_path: &str) -> String {
    // Normalise Windows path separators so the hex encodes an http-style path.
    let normalised: String = rel_path.replace('\\', "/");
    let hex: String = normalised
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("http://{server_ip}:{server_port}/p/{hex}.pkg")
}

/// Rewrite a Remote PKG Installer reply (Python-literal syntax with `0x`
/// integers) into valid JSON that `serde_json` can parse.
fn hex_rewriter() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"0x([0-9a-fA-F]+)"#).unwrap())
}

/// Public for tests + callers that need the raw dict.
pub fn parse_rpi(raw: &str) -> serde_json::Value {
    let cleaned = raw.replace('\n', "");
    let trimmed = cleaned.trim();
    let decoded = hex_rewriter().replace_all(trimmed, |c: &regex::Captures| {
        u64::from_str_radix(&c[1], 16)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| c[0].to_string())
    });
    serde_json::from_str(&decoded).unwrap_or(serde_json::Value::Null)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn post_rpi(ps4_ip: &str, endpoint: &str, payload: &serde_json::Value) -> Result<serde_json::Value> {
    let url = format!("http://{ps4_ip}:{PS4_API_PORT}/api/{endpoint}");
    let mut resp = agent()
        .post(&url)
        .header("Content-Type", "application/json")
        .send(payload.to_string().as_bytes())
        .or_else(|e| {
            // The installer returns a well-formed body with a non-2xx status
            // for `status=fail` replies — surface that body too.
            if let ureq::Error::StatusCode(_) = e {
                Err(anyhow!("HTTP error: {e}"))
            } else {
                Err(anyhow!("{e}"))
            }
        })?;
    let mut body = String::new();
    resp.body_mut().as_reader().read_to_string(&mut body)?;
    Ok(parse_rpi(&body))
}

/// Human-friendly explanation for the known PS4 RPI error codes.
fn explain_code(code: u64) -> Option<&'static str> {
    match code & 0xFFFF_FFFF {
        0x8099_0015 => Some(
            "It's already installed on the PS4 — delete the existing copy to \
             reinstall the base game, or just install the update/DLC on top.",
        ),
        0x8099_0004 => Some(
            "Its base game/app isn't installed yet — install the base package \
             first (this looks like an update or DLC).",
        ),
        _ => None,
    }
}

/// Install a package via PS4 Remote PKG Installer, polling task progress to
/// completion. `emit` is called for each UI log/progress event.
pub fn install_ps4_rpi<F: FnMut(InstallEvent)>(
    ps4_ip: &str,
    package_url: &str,
    _pkg_name: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    mut emit: F,
) -> InstallResult {
    let req = serde_json::json!({ "type": "direct", "packages": [package_url] });
    let resp = match post_rpi(ps4_ip, "install", &req) {
        Ok(v) => v,
        Err(e) => {
            return InstallResult::Failed {
                message: format!("cannot reach PS4 ({e})"),
                code: None,
            }
        }
    };

    let status = resp.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let task_id = resp.get("task_id").and_then(|v| v.as_u64());
    if status != "success" || task_id.is_none() {
        let code = resp.get("error_code").and_then(|v| v.as_u64());
        if code == Some(0x8099_0015) {
            return InstallResult::AlreadyInstalled;
        }
        let head = if let Some(c) = code {
            format!("PS4 refused it [0x{c:08X}]")
        } else {
            resp.get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("PS4 rejected the package (no task id)")
                .to_string()
        };
        if let Some(c) = code {
            if let Some(hint) = explain_code(c) {
                emit(InstallEvent::Log(format!("↳ {hint}")));
            }
        }
        return InstallResult::Failed { message: head, code };
    }
    let task_id = task_id.unwrap();
    let title = resp
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let Some(t) = &title {
        emit(InstallEvent::Log(format!("Installing {t}")));
    }

    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            emit(InstallEvent::Log(
                "install cancelled (continues on the PS4)".into(),
            ));
            return InstallResult::Failed {
                message: "Cancelled".into(),
                code: None,
            };
        }
        let st = match post_rpi(
            ps4_ip,
            "get_task_progress",
            &serde_json::json!({ "task_id": task_id }),
        ) {
            Ok(v) => v,
            Err(e) => {
                return InstallResult::Failed {
                    message: format!("progress error: {e}"),
                    code: None,
                }
            }
        };
        if st.is_null() {
            return InstallResult::Failed {
                message: "no progress response from PS4".into(),
                code: None,
            };
        }
        let err = st.get("error").and_then(|v| v.as_u64()).unwrap_or(0);
        if err != 0 {
            let code = err & 0xFFFF_FFFF;
            if let Some(hint) = explain_code(code) {
                emit(InstallEvent::Log(format!("↳ {hint}")));
            }
            return InstallResult::Failed {
                message: format!("PS4 install error 0x{code:08X}"),
                code: Some(code),
            };
        }
        let transferred = st.get("transferred").and_then(|v| v.as_u64()).unwrap_or(0);
        let total = st
            .get("length_total")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            .max(1);
        let rest = st.get("rest_sec").and_then(|v| v.as_u64()).unwrap_or(0);
        let pct = if transferred > 0 {
            ((transferred as f64 / total as f64) * 100.0) as u8
        } else {
            0
        };
        emit(InstallEvent::Progress {
            percent: pct,
            eta: if transferred > 0 {
                format_hms(rest)
            } else {
                "Installing…".into()
            },
        });
        if rest == 0 && transferred > 0 {
            emit(InstallEvent::Log(format!(
                "ready ({})",
                human_bytes(total)
            )));
            return InstallResult::Success {
                title,
                bytes: total,
            };
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Install via etaHEN DPI v2 (HTTP POST /upload).
pub fn install_dpi_v2(ps_ip: &str, package_url: &str) -> InstallResult {
    let endpoint = format!("http://{ps_ip}:{DPI_V2_PORT}/upload");
    let body = urlencoding::encode(package_url).into_owned();
    let form = format!("url={body}");
    let resp = agent()
        .post(&endpoint)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(form.as_bytes());
    let text = match resp {
        Ok(mut r) => {
            let mut s = String::new();
            let _ = r.body_mut().as_reader().read_to_string(&mut s);
            s
        }
        Err(e) => format!("request failed: {e}"),
    };
    let t = text.trim();
    if t.to_ascii_uppercase().starts_with("SUCCESS") {
        InstallResult::Accepted
    } else {
        InstallResult::Failed {
            message: if t.is_empty() {
                "no response from DPI v2".into()
            } else {
                t.to_string()
            },
            code: None,
        }
    }
}

/// Install via etaHEN DPI v1 (raw-TCP JSON on :9090).
pub fn install_dpi_v1(ps_ip: &str, package_url: &str) -> InstallResult {
    let payload = serde_json::json!({ "url": package_url }).to_string();
    let mut stream = match TcpStream::connect_timeout(
        &format!("{ps_ip}:{DPI_V1_PORT}")
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:0".parse().unwrap()),
        Duration::from_secs(15),
    ) {
        Ok(s) => s,
        Err(e) => {
            return InstallResult::Failed {
                message: format!("connect: {e}"),
                code: None,
            }
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    if let Err(e) = stream.write_all(payload.as_bytes()) {
        return InstallResult::Failed {
            message: format!("send: {e}"),
            code: None,
        };
    }
    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf).unwrap_or(0);
    let reply = String::from_utf8_lossy(&buf[..n]);
    let res = serde_json::from_str::<serde_json::Value>(&reply)
        .ok()
        .and_then(|v| v.get("res").cloned())
        .and_then(|v| v.as_str().map(|s| s.to_string()).or_else(|| v.as_u64().map(|u| u.to_string())));
    if res.as_deref() == Some("0") {
        InstallResult::Accepted
    } else {
        InstallResult::Failed {
            message: format!("DPI v1 res={res:?} ({})", reply.trim()),
            code: None,
        }
    }
}

/// Test connectivity to the console's install API port + our HTTP server.
pub fn test_connectivity(
    server_ip: &str,
    server_port: u16,
    ps_ip: &str,
    ps_port: u16,
) -> (bool, bool) {
    let ps_ok = std::net::TcpStream::connect_timeout(
        &format!("{ps_ip}:{ps_port}")
            .parse()
            .unwrap_or_else(|_| "0.0.0.0:0".parse().unwrap()),
        Duration::from_secs(4),
    )
    .is_ok();
    let http_ok = agent()
        .get(&format!("http://{server_ip}:{server_port}"))
        .call()
        .is_ok();
    (ps_ok, http_ok)
}

fn format_hms(sec: u64) -> String {
    let h = sec / 3600;
    let m = (sec % 3600) / 60;
    let s = sec % 60;
    format!("{h}:{m:02}:{s:02}")
}

fn human_bytes(b: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.2} {}", UNITS[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkg_alias_roundtrip() {
        let url = pkg_alias_url("10.0.0.5", 80, "sub/My Game (™).pkg");
        assert!(url.starts_with("http://10.0.0.5:80/p/"));
        assert!(url.ends_with(".pkg"));
        // Decode hex payload and check we get the original back.
        let hex = url
            .trim_start_matches("http://10.0.0.5:80/p/")
            .trim_end_matches(".pkg");
        let decoded: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(String::from_utf8(decoded).unwrap(), "sub/My Game (™).pkg");
    }

    #[test]
    fn parse_rpi_normalises_hex() {
        let v = parse_rpi(r#"{"status":"success","task_id":1,"transferred":0x1A2B,"error_code":0x80990015}"#);
        assert_eq!(v["status"], "success");
        assert_eq!(v["task_id"], 1);
        assert_eq!(v["transferred"], 0x1A2B);
        assert_eq!(v["error_code"], 0x80990015u64);
    }

    #[test]
    fn parse_rpi_handles_newlines() {
        let v = parse_rpi("\n  {\"status\":\"fail\",\"error\":\"nope\"}  \n");
        assert_eq!(v["status"], "fail");
        assert_eq!(v["error"], "nope");
    }

    #[test]
    fn parse_rpi_bad_input_is_null() {
        assert!(parse_rpi("totally not json").is_null());
    }

    #[test]
    fn install_method_api_port() {
        assert_eq!(InstallMethod::Ps4Rpi.api_port(), 12800);
        assert_eq!(InstallMethod::Ps5DpiV2.api_port(), 12800);
        assert_eq!(InstallMethod::Ps5DpiV1.api_port(), 9090);
    }
}
