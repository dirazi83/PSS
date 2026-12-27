//! Synchronous FTP engine over `suppaftp`, ported from
//! `playstation_studio/ftp_client/ftp_engine.py`.
//!
//! The caller owns a single [`FtpStream`] and runs one operation at a time, so
//! the control connection is never touched concurrently — the same guarantee
//! the Python worker thread gave. All blocking work is meant to run off the UI
//! thread (the Tauri layer uses `spawn_blocking`).
//!
//! shortcut: LIST-only directory listing (no MLSD) and no pause/resume;
//! upgrade if a console FTP server returns a non-Unix LIST format or users
//! ask to pause transfers.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use suppaftp::types::FileType;
use suppaftp::{FtpStream, Mode};

const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub struct FtpOptions {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub anonymous: bool,
    #[serde(default = "yes")]
    pub passive: bool,
}

fn default_port() -> u16 {
    21
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

/// Raised inside a transfer to abort it.
#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cancelled")
    }
}
impl std::error::Error for Cancelled {}

pub fn connect(opt: &FtpOptions) -> Result<(FtpStream, String)> {
    let mut ftp = FtpStream::connect((opt.host.as_str(), opt.port))
        .map_err(|e| anyhow!("connect {}:{}: {e}", opt.host, opt.port))?;
    if opt.anonymous {
        ftp.login("anonymous", "anonymous@")?;
    } else {
        ftp.login(&opt.user, &opt.password)?;
    }
    ftp.set_mode(if opt.passive { Mode::Passive } else { Mode::Active });
    let welcome = ftp.get_welcome_msg().unwrap_or("Connected").to_string();
    Ok((ftp, welcome))
}

pub fn list_dir(ftp: &mut FtpStream, path: &str) -> Result<Vec<Entry>> {
    let lines = ftp.list(Some(path))?;
    let mut entries: Vec<Entry> = lines
        .iter()
        .filter_map(|l| parse_list_line(l))
        .filter(|e| e.name != "." && e.name != "..")
        .collect();
    entries.sort_by(|a, b| (!a.is_dir, a.name.to_lowercase()).cmp(&(!b.is_dir, b.name.to_lowercase())));
    Ok(entries)
}

pub fn size(ftp: &mut FtpStream, remote: &str) -> u64 {
    ftp.transfer_type(FileType::Binary).ok();
    ftp.size(remote).ok().map(|s| s as u64).unwrap_or(0)
}

/// Download one file, reporting `(done, total)` and aborting when `cancel` is true.
pub fn download(
    ftp: &mut FtpStream,
    remote: &str,
    local: &Path,
    mut progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    let total = size(ftp, remote);
    if let Some(parent) = local.parent() {
        fs::create_dir_all(parent)?;
    }
    ftp.transfer_type(FileType::Binary).ok();
    let mut file = fs::File::create(local)?;
    let mut done: u64 = 0;
    ftp.retr(remote, |stream| {
        let mut buf = [0u8; CHUNK];
        loop {
            if cancel() {
                return Err(suppaftp::FtpError::ConnectionError(std::io::Error::other("cancelled")));
            }
            let n = stream.read(&mut buf).map_err(suppaftp::FtpError::ConnectionError)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(suppaftp::FtpError::ConnectionError)?;
            done += n as u64;
            progress(done, total);
        }
        Ok(())
    })?;
    Ok(())
}

/// Upload one file, reporting `(done, total)` and aborting when `cancel` is true.
pub fn upload(
    ftp: &mut FtpStream,
    local: &Path,
    remote: &str,
    mut progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    let total = fs::metadata(local)?.len();
    ftp.transfer_type(FileType::Binary).ok();
    let file = fs::File::open(local)?;
    let mut reader = ProgressReader { inner: file, done: 0, total, progress: &mut progress, cancel };
    ftp.put_file(remote, &mut reader)?;
    Ok(())
}

pub fn mkdir(ftp: &mut FtpStream, path: &str) -> Result<()> {
    ftp.mkdir(path)?;
    Ok(())
}

pub fn delete(ftp: &mut FtpStream, path: &str, is_dir: bool) -> Result<()> {
    if is_dir {
        ftp.rmdir(path)?;
    } else {
        ftp.rm(path)?;
    }
    Ok(())
}

pub fn rename(ftp: &mut FtpStream, src: &str, dst: &str) -> Result<()> {
    ftp.rename(src, dst)?;
    Ok(())
}

/// `SITE CHMOD <mode> <path>`; returns the server reply.
pub fn chmod(ftp: &mut FtpStream, mode: &str, path: &str) -> Result<String> {
    Ok(ftp.site(&format!("CHMOD {mode} {path}"))?.to_string())
}

pub fn raw(ftp: &mut FtpStream, command: &str) -> Result<String> {
    Ok(ftp.site(command)?.to_string())
}

struct ProgressReader<'a, R: Read> {
    inner: R,
    done: u64,
    total: u64,
    progress: &'a mut dyn FnMut(u64, u64),
    cancel: &'a dyn Fn() -> bool,
}

impl<R: Read> Read for ProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if (self.cancel)() {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.done += n as u64;
        (self.progress)(self.done, self.total);
        Ok(n)
    }
}

/// Parse one Unix-style `LIST` line into an [`Entry`], or `None` if it doesn't
/// look like one. Mirrors `_parse_list_line` in ftp_engine.py.
fn parse_list_line(line: &str) -> Option<Entry> {
    // Like Python's str.split(maxsplit=8): the first 8 whitespace-delimited
    // fields, then the name as the whole remainder (so names with spaces survive).
    let mut rest = line.trim_start();
    let mut fields: Vec<&str> = Vec::with_capacity(8);
    for _ in 0..8 {
        let end = rest.find(char::is_whitespace)?;
        fields.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    if rest.is_empty() {
        return None;
    }
    let perms = fields[0];
    let name = rest;
    let size = fields[4].parse::<u64>().unwrap_or(0);
    let modified = format!("{} {} {}", fields[5], fields[6], fields[7]);
    Some(Entry {
        name: name.to_string(),
        is_dir: perms.starts_with('d'),
        size,
        modified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unix_list_lines() {
        let dir = parse_list_line("drwxr-xr-x  2 user group  4096 Jan  1 12:00 games").unwrap();
        assert_eq!(dir.name, "games");
        assert!(dir.is_dir);

        let file = parse_list_line("-rw-r--r--  1 user group 123456 Dec 25 2026 game.pkg").unwrap();
        assert_eq!(file.name, "game.pkg");
        assert!(!file.is_dir);
        assert_eq!(file.size, 123456);

        // Names with spaces survive (splitn keeps the 9th field whole).
        let spaced = parse_list_line("-rw-r--r-- 1 u g 10 Jan 1 12:00 my game.pkg").unwrap();
        assert_eq!(spaced.name, "my game.pkg");

        assert!(parse_list_line("total 8").is_none());
    }
}
