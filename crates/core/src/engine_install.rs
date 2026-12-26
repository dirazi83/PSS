//! Downloads the recommended `fpkg-cli` (PSVIETHOA FPKG Builder) from its own release
//! page the first time a build needs it. The release is pinned and checked against its
//! published SHA-256, so a different file is never run.

use crate::fsutil::Ctx;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const VERSION: &str = "3.3.0";

/// Release file name and SHA-256 for this system, if the release has one.
fn asset() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some((
            "PSVIETHOA-FPKG-Builder-3.3.0-Windows-x64.zip",
            "990a762cf46dea01c53056a41280b13c9d00fd84779c67f4b1c629c0c7f74e10",
        )),
        ("macos", "aarch64") => Some((
            "PSVIETHOA-FPKG-Builder-3.3.0-macOS-AppleSilicon.zip",
            "cfd5857d567a2d99d2d8def21be2b79de476ff3e5750a5bdf53cb4fec3165a6d",
        )),
        ("macos", "x86_64") => Some((
            "PSVIETHOA-FPKG-Builder-3.3.0-macOS-Intel.zip",
            "dbf6009cdb40122cf640d86b88289fbab2fd183e83a128bcf890cec9d265175b",
        )),
        ("linux", "x86_64") => Some((
            "PSVIETHOA-FPKG-Builder-3.3.0-Linux-x64.tar.gz",
            "94a9408577632db21aed4bab15cd650df416a56cceb1b7c992d54bd75024fd7a",
        )),
        ("linux", "aarch64") => Some((
            "PSVIETHOA-FPKG-Builder-3.3.0-Linux-arm64.tar.gz",
            "4bc91e8d85cca192d4ea44d34d26721362a0e3075307c74f8e46cf63565da69c",
        )),
        _ => None,
    }
}

fn home(data: &Path) -> PathBuf {
    data.join("engines").join(format!("fpkg-cli-{VERSION}"))
}

/// The downloaded `fpkg-cli`, if it is already there.
pub fn installed(data: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "fpkg-cli.exe" } else { "fpkg-cli" };
    walkdir::WalkDir::new(home(data))
        .max_depth(4)
        .into_iter()
        .flatten()
        .find(|e| e.file_type().is_file() && e.file_name() == name)
        .map(|e| e.into_path())
}

pub fn available() -> bool {
    asset().is_some()
}

/// Downloads, checks and unpacks the engine. Progress is reported in bytes.
pub fn install(data: &Path, ctx: &Ctx) -> Result<PathBuf> {
    if let Some(path) = installed(data) {
        return Ok(path);
    }
    let Some((name, sha)) = asset() else {
        bail!("no automatic download for this system: choose your own fpkg-cli in Settings");
    };
    let url = format!("https://github.com/thanhsondev/PSVIETHOA-FPKG-Builder/releases/download/v{VERSION}/{name}");
    let target = home(data);
    let work = data.join("engines").join(format!(".download-{VERSION}"));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let zip_path = work.join(name);

    let response = ureq::get(&url).call().with_context(|| format!("downloading the package engine from {url}"))?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
    let mut reader = response.into_body().into_reader();
    let mut file = File::create(&zip_path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        ctx.check()?;
        let n = reader.read(&mut buffer).context("the download was interrupted")?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
        done += n as u64;
        ctx.progress(done, total, "downloading the package engine");
    }
    file.sync_all()?;
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != sha {
        bail!("the downloaded package engine does not match the expected checksum; it was not used");
    }

    let staging = work.join("unpacked");
    if name.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(File::open(&zip_path)?)?;
        for i in 0..archive.len() {
            ctx.check()?;
            let mut entry = archive.by_index(i)?;
            let Some(relative) = entry.enclosed_name() else { continue };
            let out = staging.join(relative);
            if entry.is_dir() {
                fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut entry, &mut File::create(&out)?)?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&out, fs::Permissions::from_mode(mode))?;
            }
        }
    } else {
        // The Linux builds ship as a .tar.gz.
        fs::create_dir_all(&staging)?;
        let gz = flate2::read::GzDecoder::new(File::open(&zip_path)?);
        let mut archive = tar::Archive::new(gz);
        for entry in archive.entries()? {
            ctx.check()?;
            let mut entry = entry?;
            let Ok(relative) = entry.path() else { continue };
            // Refuse anything that would escape the staging folder.
            if relative.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)
                )
            }) {
                continue;
            }
            entry.unpack_in(&staging)?;
        }
    }
    let _ = fs::remove_file(&zip_path);
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staging, &target).context("placing the package engine")?;
    let _ = fs::remove_dir_all(&work);
    installed(data).context("the downloaded package engine has no fpkg-cli file")
}

#[cfg(test)]
mod tests {
    /// Downloads about 300 MB from GitHub, so it only runs when asked for.
    #[test]
    #[ignore]
    fn downloads_and_unpacks_the_recommended_engine() {
        let temp = tempfile::tempdir().unwrap();
        let path = super::install(temp.path(), &crate::fsutil::Ctx::silent()).unwrap();
        assert!(path.is_file());
        assert_eq!(super::installed(temp.path()), Some(path));
    }
}
