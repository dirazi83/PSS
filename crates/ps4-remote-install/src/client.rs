//! Clients for the three install protocols (PS4 RPI, PS5 DPI v2, PS5 DPI v1).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// One of the three supported install methods.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    Ps4Rpi,
    Ps5DpiV2,
    Ps5DpiV1,
}

impl InstallMethod {
    pub fn port(self) -> u16 {
        match self {
            InstallMethod::Ps5DpiV1 => 9090,
            _ => 12800,
        }
    }
}

/// What the console said to an install request.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// The PS4 reports progress on this task.
    Task(u64),
    AlreadyInstalled,
    /// The PS5 downloads it and reports nothing further.
    Accepted,
}

/// Fails unless something listens on the console's install port.
pub fn check(console: SocketAddr) -> Result<()> {
    TcpStream::connect_timeout(&console, Duration::from_secs(4)).map(drop).map_err(|e| {
        anyhow!(
            "No answer from {console} ({e}). Check the console's IP address and that its installer is running. \
             On a Mac, also allow PlayStation Studio under System Settings > Privacy & Security > Local Network."
        )
    })
}

pub fn install(method: InstallMethod, console: SocketAddr, package_url: &str) -> Result<Reply> {
    match method {
        InstallMethod::Ps4Rpi => install_ps4_rpi(console, package_url),
        InstallMethod::Ps5DpiV2 => install_dpi_v2(console, package_url),
        InstallMethod::Ps5DpiV1 => install_dpi_v1(console, package_url),
    }
}

/// Rewrite a Remote PKG Installer reply (Python-literal syntax with `0x`
/// integers) into valid JSON that `serde_json` can parse.
pub fn parse_rpi(raw: &str) -> Value {
    static HEX: OnceLock<Regex> = OnceLock::new();
    let hex = HEX.get_or_init(|| Regex::new(r#"0x([0-9a-fA-F]+)"#).unwrap());
    let cleaned = raw.replace('\n', "");
    let decoded = hex.replace_all(cleaned.trim(), |c: &regex::Captures| {
        u64::from_str_radix(&c[1], 16).map(|v| v.to_string()).unwrap_or_else(|_| c[0].to_string())
    });
    serde_json::from_str(&decoded).unwrap_or(Value::Null)
}

fn post(console: SocketAddr, path: &str, content_type: &str, body: &str) -> Result<String> {
    // The reason for a refusal is in the body, whatever the HTTP status.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response =
        agent.post(format!("http://{console}{path}")).header("Content-Type", content_type).send(body.as_bytes())?;
    let mut text = String::new();
    response.body_mut().as_reader().read_to_string(&mut text)?;
    Ok(text)
}

fn post_rpi(console: SocketAddr, endpoint: &str, payload: Value) -> Result<Value> {
    Ok(parse_rpi(&post(console, &format!("/api/{endpoint}"), "application/json", &payload.to_string())?))
}

const ALREADY_INSTALLED: u64 = 0x8099_0015;

fn refusal(code: u64) -> anyhow::Error {
    let hint = match code {
        ALREADY_INSTALLED => "it is already installed; delete it on the PS4 to install it again",
        0x8099_0004 => "its base game is not installed yet",
        _ => "check the PS4's free space and that the package suits its firmware",
    };
    anyhow!("The PS4 refused it (0x{code:08X}): {hint}.")
}

fn install_ps4_rpi(console: SocketAddr, package_url: &str) -> Result<Reply> {
    let reply = post_rpi(console, "install", json!({ "type": "direct", "packages": [package_url] }))?;
    if let (Some("success"), Some(task)) = (reply["status"].as_str(), reply["task_id"].as_u64()) {
        return Ok(Reply::Task(task));
    }
    match reply["error_code"].as_u64().map(|code| code & 0xFFFF_FFFF) {
        Some(ALREADY_INSTALLED) => Ok(Reply::AlreadyInstalled),
        Some(code) => Err(refusal(code)),
        None => bail!("The PS4 refused it: {}", reply["error"].as_str().unwrap_or("no reason given")),
    }
}

pub struct TaskProgress {
    pub sent: u64,
    pub total: u64,
    pub seconds_left: u64,
}

pub fn task_progress(console: SocketAddr, task: u64) -> Result<Result<TaskProgress>> {
    let reply = post_rpi(console, "get_task_progress", json!({ "task_id": task }))?;
    if reply.is_null() {
        bail!("The PS4 did not report any progress.");
    }
    let number = |key: &str| reply[key].as_u64().unwrap_or(0);
    Ok(match number("error") & 0xFFFF_FFFF {
        0 => Ok(TaskProgress {
            sent: number("transferred"),
            total: number("length_total"),
            seconds_left: number("rest_sec"),
        }),
        code => Err(refusal(code)),
    })
}

/// etaHEN DPI v2. It always answers 200; the result is in the text.
fn install_dpi_v2(console: SocketAddr, package_url: &str) -> Result<Reply> {
    let form = format!("url={}", urlencoding::encode(package_url));
    let text = post(console, "/upload", "application/x-www-form-urlencoded", &form)?;
    match text.trim() {
        ok if ok.to_ascii_uppercase().starts_with("SUCCESS") => Ok(Reply::Accepted),
        "" => bail!("The PS5 gave no answer."),
        reason => bail!("The PS5 refused it: {}", reason.chars().take(200).collect::<String>()),
    }
}

/// etaHEN DPI v1: JSON over plain TCP, answered with `{"res":"0"}`.
fn install_dpi_v1(console: SocketAddr, package_url: &str) -> Result<Reply> {
    let mut stream = TcpStream::connect_timeout(&console, Duration::from_secs(15)).context("connecting")?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.write_all(json!({ "url": package_url }).to_string().as_bytes())?;
    let mut buffer = [0u8; 256];
    let read = stream.read(&mut buffer).unwrap_or(0);
    let reply = String::from_utf8_lossy(&buffer[..read]);
    match serde_json::from_str::<Value>(&reply).unwrap_or_default()["res"] {
        Value::String(ref res) if res == "0" => Ok(Reply::Accepted),
        Value::Number(ref res) if res.as_u64() == Some(0) => Ok(Reply::Accepted),
        _ => bail!("The PS5 refused it: {}", if read == 0 { "no answer" } else { reply.trim() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rpi_normalises_hex() {
        let v =
            parse_rpi("\n {\"status\":\"success\",\"task_id\":1,\n\"transferred\":0x1A2B,\"error_code\":0x80990015}\n");
        assert_eq!(v["status"], "success");
        assert_eq!(v["task_id"], 1);
        assert_eq!(v["transferred"], 0x1A2B);
        assert_eq!(v["error_code"], ALREADY_INSTALLED);
        assert!(parse_rpi("totally not json").is_null());
    }

    #[test]
    fn methods_match_the_saved_settings() {
        for (method, name, port) in [
            (InstallMethod::Ps4Rpi, "ps4_rpi", 12800),
            (InstallMethod::Ps5DpiV2, "ps5_dpi_v2", 12800),
            (InstallMethod::Ps5DpiV1, "ps5_dpi_v1", 9090),
        ] {
            assert_eq!((json!(method), method.port()), (json!(name), port));
        }
    }
}
