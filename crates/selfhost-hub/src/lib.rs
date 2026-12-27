//! Local self-host registry + bundle update checker + downloader.
//!
//! Ported from `playstation_studio/ps4_manager/host_hub.py`. Keeps the same
//! GitHub releases endpoint and asset name (`self-host.zip`) so bundles
//! published for the Python app remain usable here.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

pub const SELFHOST_BUNDLE_VERSION: &str = "1.0.7";
pub const RELEASES_API: &str = "https://api.github.com/repos/dirazi83/PSS/releases/latest";
pub const AUTOLOADER_DEFAULT_TARGET: &str = "manuals.playstation.net";
/// Updated from the Python app's v0.3.0 to the Dec 2026 release.
pub const AUTOLOADER_PINNED_VERSION: &str = "v0.9.0";
const USER_AGENT: &str = "PlayStation-Studio-Hub";

/// One entry in the Self-Hosted registry — a locally available PS4/PS5
/// exploit host, or the WebKit Autoloader, that Exploit Host can serve.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfHostEntry {
    pub id: String,
    pub name: String,
    /// "PS4" | "PS5" | "All"
    pub platform: String,
    /// "chooser" | "site" | "autoloader"
    pub kind: String,
    /// HTTP serving root; `None` means this kind doesn't change it.
    pub directory: Option<PathBuf>,
    pub preferred_domain: String,
    pub available: bool,
    pub notes: String,
}

/// Scan every locally bundled/installed PS4 and PS5 host, plus the PS5
/// WebKit Autoloader, into one registry.
pub fn discover_hosts(site_root: Option<&Path>, autoloader_path: Option<&Path>) -> Vec<SelfHostEntry> {
    let mut hosts = Vec::new();
    if let Some(root) = site_root {
        if root.join("index.html").is_file() {
            hosts.push(SelfHostEntry {
                id: "chooser".into(),
                name: "All (PS4 + PS5 chooser)".into(),
                platform: "All".into(),
                kind: "chooser".into(),
                directory: Some(root.to_path_buf()),
                preferred_domain: AUTOLOADER_DEFAULT_TARGET.into(),
                available: true,
                notes: "Console picks PS4 or PS5 on load.".into(),
            });
            for (platform, sub) in [("PS4", "ps4"), ("PS5", "ps5")] {
                let base = root.join(sub);
                if !base.is_dir() {
                    continue;
                }
                let mut entries: Vec<_> = std::fs::read_dir(&base)
                    .map(|rd| rd.flatten().collect())
                    .unwrap_or_default();
                entries.sort_by_key(|e| e.file_name());
                for entry in entries {
                    let entry_dir = entry.path();
                    if entry_dir.is_dir() && entry_dir.join("index.html").is_file() {
                        let name = entry_dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        hosts.push(SelfHostEntry {
                            id: format!("{sub}-{name}"),
                            name: format!("{platform} · {name}"),
                            platform: platform.into(),
                            kind: "site".into(),
                            directory: Some(entry_dir),
                            preferred_domain: if platform == "PS5" {
                                AUTOLOADER_DEFAULT_TARGET.into()
                            } else {
                                String::new()
                            },
                            available: true,
                            notes: "Local mirror, glassmorphism-reskinned.".into(),
                        });
                    }
                }
            }
        }
    }
    if let Some(al) = autoloader_path {
        hosts.push(SelfHostEntry {
            id: "autoloader".into(),
            name: "PS5 · WebKit Autoloader".into(),
            platform: "PS5".into(),
            kind: "autoloader".into(),
            directory: None,
            preferred_domain: AUTOLOADER_DEFAULT_TARGET.into(),
            available: al.exists(),
            notes: "One-time install → PS5 homescreen app. Own HTTPS server (port 443).".into(),
        });
    }
    hosts
}

#[derive(Debug, Clone, Serialize)]
pub struct BundleUpdate {
    pub available: bool,
    pub latest: String,
    pub current: String,
    pub asset_url: String,
}

/// Fetch the latest release from GitHub and return whether a newer
/// self-host.zip is available. Errors propagate so callers can decide
/// whether to surface them.
pub fn check_bundle_update(current: &str) -> Result<BundleUpdate> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .new_agent();
    let mut resp = agent
        .get(RELEASES_API)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("GitHub releases API")?;
    let data: serde_json::Value = resp.body_mut().read_json()?;
    let tag = data
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_start_matches(['v', 'V'])
        .to_string();
    let asset_url = data
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|a| a.get("name").and_then(|n| n.as_str()) == Some("self-host.zip"))
                .and_then(|a| a.get("browser_download_url").and_then(|u| u.as_str()))
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let available = !asset_url.is_empty() && tag.as_str() > current;
    Ok(BundleUpdate {
        available,
        latest: tag,
        current: current.to_string(),
        asset_url,
    })
}

#[derive(Debug, Clone, Serialize)]
pub enum DownloadEvent {
    Progress { percent: i32 },
    Status(String),
}

/// Download a self-host.zip from `url` into `dest/self-host.zip`, extract
/// into `dest/site`, and return the folder that actually contains
/// `index.html` (unwrapping a single top-level folder if present).
pub fn download_and_extract<F: FnMut(DownloadEvent)>(
    url: &str,
    dest: &Path,
    mut emit: F,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dest)?;
    let zip_path = dest.join("self-host.zip");
    emit(DownloadEvent::Status("Downloading self-host bundle…".into()));

    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .new_agent();
    let mut resp = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .context("bundle download")?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut file = std::fs::File::create(&zip_path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut got: u64 = 0;
    let mut reader = resp.body_mut().as_reader();
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        got += n as u64;
        let pct = if total > 0 {
            (got as f64 / total as f64 * 100.0) as i32
        } else {
            -1
        };
        emit(DownloadEvent::Progress { percent: pct });
    }
    drop(file);

    emit(DownloadEvent::Status("Extracting…".into()));
    let out = dest.join("site");
    if out.exists() {
        std::fs::remove_dir_all(&out).ok();
    }
    std::fs::create_dir_all(&out)?;
    let zip_file = std::fs::File::open(&zip_path)?;
    let mut archive = zip::ZipArchive::new(zip_file)?;
    archive.extract(&out)?;

    let served = if out.join("index.html").is_file() {
        out.clone()
    } else {
        std::fs::read_dir(&out)?
            .flatten()
            .find_map(|e| {
                let p = e.path();
                if p.is_dir() && p.join("index.html").is_file() {
                    Some(p)
                } else {
                    None
                }
            })
            .unwrap_or(out)
    };
    Ok(served)
}

#[allow(dead_code)]
trait AgentExt {
    fn new_agent(self) -> ureq::Agent;
}
impl AgentExt for ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    fn new_agent(self) -> ureq::Agent {
        self.build().into()
    }
}

/// Fetch the autoloader script from the pinned itsPLK release, writing it
/// to `dest`. Returns the final file path.
pub fn download_autoloader(dest_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    // itsPLK/ps5-webkit-autoloader-host: assets are versioned as
    //   webkit-autoloader-host_v<ver>.py
    let name = format!("webkit-autoloader-host_{AUTOLOADER_PINNED_VERSION}.py");
    let url = format!(
        "https://github.com/itsPLK/ps5-webkit-autoloader-host/releases/download/\
         {AUTOLOADER_PINNED_VERSION}/{name}"
    );
    let dest = dest_dir.join(&name);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .new_agent();
    let mut resp = agent
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .call()
        .context("autoloader download")?;
    let mut file = std::fs::File::create(&dest)?;
    std::io::copy(&mut resp.body_mut().as_reader(), &mut file)?;
    Ok(dest)
}

/// Small semver-ish comparison used only for the bundle/autoloader version check
pub fn version_newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Vec<u32> {
        v.trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    }
    let pa = parts(a);
    let pb = parts(b);
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Serialize the result of a discovery scan as JSON for Tauri.
pub fn discover_hosts_json(site_root: Option<&Path>, autoloader_path: Option<&Path>) -> Result<String> {
    let entries = discover_hosts(site_root, autoloader_path);
    serde_json::to_string(&entries).map_err(|e| anyhow!(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_newer_cases() {
        assert!(version_newer("1.0.8", "1.0.7"));
        assert!(version_newer("v0.9.0", "v0.3.0"));
        assert!(!version_newer("1.0.7", "1.0.7"));
        assert!(!version_newer("1.0.6", "1.0.7"));
        assert!(version_newer("2.0.0", "1.9.99"));
    }

    #[test]
    fn discover_hosts_finds_subsites() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("index.html"), "<html></html>").unwrap();
        std::fs::create_dir_all(root.join("ps4/karo")).unwrap();
        std::fs::write(root.join("ps4/karo/index.html"), "<html></html>").unwrap();
        std::fs::create_dir_all(root.join("ps5/slopkit")).unwrap();
        std::fs::write(root.join("ps5/slopkit/index.html"), "<html></html>").unwrap();
        let al = root.join("webkit-autoloader-host_v0.9.0.py");
        std::fs::write(&al, "#!/usr/bin/env python").unwrap();

        let entries = discover_hosts(Some(root), Some(&al));
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert!(ids.contains(&"chooser"));
        assert!(ids.contains(&"ps4-karo"));
        assert!(ids.contains(&"ps5-slopkit"));
        assert!(ids.contains(&"autoloader"));
        assert!(entries.iter().find(|e| e.id == "autoloader").unwrap().available);
    }

    #[test]
    fn discover_hosts_empty_root() {
        let entries = discover_hosts(None, None);
        assert!(entries.is_empty());
    }
}
