//! PS5 PFS compressor front-end, ported from `playstation_studio/ps5_compressor`.
//!
//! This crate only *builds the `mkpfs` command line* and scans for game dumps;
//! the actual packing is done by the `mkpfs` tool (≈9,000 lines of pure-Python
//! PFS code), which the Tauri layer runs as a subprocess — exactly as the
//! Python app did. Porting MkPFS itself is out of scope: a wrong byte there
//! produces a broken game image.
//!
//! shortcut: temp folder is a single optional path (no app/custom/game temp
//! modes); upgrade if users need per-game temp placement.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// ShadowMountPlus rejects a PFS image whose cluster size is below its default
/// `lvd_pfs_sector_size` (32768); build >= 32 KiB blocks to mount cleanly.
const SHADOWMOUNT_MIN_BLOCK: u32 = 32768;

const GAME_MARKERS: [&str; 2] = ["eboot.bin", "sce_sys"];
const PFS_EXTENSIONS: [&str; 5] = ["ffpfs", "ffpfsc", "pfs", "dat", "bin"];

#[derive(Debug, Clone, Deserialize)]
pub struct PackSettings {
    #[serde(default)]
    pub output_dir: String,
    #[serde(default = "ffpfsc")]
    pub output_format: String, // "ffpfsc" | "ffpfs" | "exfat"
    #[serde(default = "yes")]
    pub compress: bool,
    #[serde(default = "nine")]
    pub compression_level: u8,
    #[serde(default = "yes")]
    pub skip_executable_compression: bool,
    #[serde(default = "yes")]
    pub auto_block_size: bool,
    #[serde(default)]
    pub shadowmount_compatible: bool,
    #[serde(default)]
    pub verify: bool,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub require_game_files: bool,
    #[serde(default)]
    pub cpu_count: u32, // 0 = auto
    #[serde(default)]
    pub low_memory: bool,
    /// Optional intermediate-data folder; empty = mkpfs default.
    #[serde(default)]
    pub temp_path: String,
}

fn ffpfsc() -> String {
    "ffpfsc".into()
}
fn yes() -> bool {
    true
}
fn nine() -> u8 {
    9
}

#[derive(Debug, Clone, Serialize)]
pub struct GameDir {
    pub source_dir: String,
    pub name: String,
    pub title: String,
}

/// True when `path` directly contains a game-dump marker.
fn dir_is_game(path: &Path) -> bool {
    GAME_MARKERS.iter().any(|m| path.join(m).exists())
}

/// Characters illegal in Windows file names (`:` is the NTFS ADS separator, and
/// titles like "Mortal Kombat: Legacy Kollection" use it constantly).
fn safe_filename(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '-' } else { c }).collect();
    let cleaned = cleaned.trim_end_matches([' ', '.']).to_string();
    if cleaned.is_empty() {
        "image".into()
    } else {
        cleaned
    }
}

/// Title from `sce_sys/param.json` (best effort).
fn read_title(folder: &Path) -> String {
    let param = folder.join("sce_sys").join("param.json");
    let Ok(bytes) = std::fs::read(&param) else {
        return String::new();
    };
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return String::new();
    };
    let localized = &data["localizedParameters"];
    if let Some(lang) = localized["defaultLanguage"].as_str() {
        if let Some(t) = localized[lang]["titleName"].as_str() {
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    if let Some(obj) = localized.as_object() {
        for v in obj.values() {
            if let Some(t) = v["titleName"].as_str() {
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    String::new()
}

/// Locate game-dump folders under `root` (a folder that is itself a game is not
/// descended into). Mirrors `iter_game_dirs`.
pub fn find_game_dirs(root: &Path, max_depth: usize) -> Vec<GameDir> {
    let mut out = Vec::new();
    walk(root, max_depth, &mut out);
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<GameDir>) {
    if dir_is_game(dir) {
        let canon = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let title = read_title(dir);
        let name = if title.is_empty() {
            dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        } else {
            title.clone()
        };
        out.push(GameDir { source_dir: canon.to_string_lossy().to_string(), name, title });
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    children.sort();
    for child in children {
        walk(&child, depth - 1, out);
    }
}

/// Intended output path for a game, with a Windows-safe file name.
pub fn default_output(source_dir: &str, name: &str, settings: &PackSettings) -> PathBuf {
    let out_dir = if settings.output_dir.is_empty() {
        Path::new(source_dir).parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        PathBuf::from(&settings.output_dir)
    };
    let ext = match settings.output_format.as_str() {
        "ffpfs" => "ffpfs",
        "exfat" => "exfat",
        _ => "ffpfsc",
    };
    out_dir.join(format!("{}.{ext}", safe_filename(name)))
}

/// Build the `mkpfs` arguments (everything after the base command) for a pack.
pub fn build_pack_args(source_dir: &str, output: &str, settings: &PackSettings) -> Vec<String> {
    let s = |v: &str| v.to_string();
    if settings.output_format == "exfat" {
        let mut cmd = vec![s("pack"), s("exfat"), s(source_dir), s(output), s("--overwrite")];
        if settings.shadowmount_compatible {
            cmd.push(s("--cluster-size"));
            cmd.push(SHADOWMOUNT_MIN_BLOCK.to_string());
        }
        return cmd;
    }
    let mut cmd = vec![s("pack"), s("folder"), s(source_dir), s(output), s("--version"), s("PS5"), s("--raw")];
    cmd.push(if settings.compress { s("--compress") } else { s("--no-compress") });
    if settings.compress {
        cmd.push(s("--compression-level"));
        cmd.push(settings.compression_level.to_string());
    }
    if settings.skip_executable_compression {
        cmd.push(s("--skip-executable-compression"));
    }
    if settings.shadowmount_compatible {
        cmd.push(s("--block-size"));
        cmd.push(SHADOWMOUNT_MIN_BLOCK.to_string());
    } else if settings.auto_block_size {
        cmd.push(s("--block-size"));
        cmd.push(s("auto-fit"));
    }
    if !settings.temp_path.is_empty() {
        cmd.push(s("--temp-folder"));
        cmd.push(settings.temp_path.clone());
    }
    let effective_cpu = if settings.low_memory { 1 } else { settings.cpu_count };
    if effective_cpu > 0 {
        cmd.push(s("--cpu-count"));
        cmd.push(effective_cpu.to_string());
    }
    if settings.verify {
        cmd.push(s("--verify"));
    }
    if settings.encrypted {
        cmd.push(s("--encrypted"));
    }
    if settings.require_game_files {
        cmd.push(s("--require-game-files"));
    }
    cmd
}

/// `mkpfs unpack <image> <out_dir> --overwrite`.
pub fn build_unpack_args(image: &str, out_dir: &str) -> Vec<String> {
    vec!["unpack".into(), image.into(), out_dir.into(), "--overwrite".into()]
}

/// mkpfs may adjust the extension; find the file it actually wrote.
pub fn resolve_actual_output(output: &str) -> String {
    let intended = Path::new(output);
    if intended.exists() {
        return output.to_string();
    }
    let (Some(parent), Some(stem)) = (intended.parent(), intended.file_stem()) else {
        return output.to_string();
    };
    let stem = stem.to_string_lossy();
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            let p = e.path();
            let matches_stem = p.file_stem().map(|s| s.to_string_lossy() == stem).unwrap_or(false);
            let good_ext = p
                .extension()
                .map(|x| PFS_EXTENSIONS.contains(&x.to_string_lossy().to_lowercase().as_str()))
                .unwrap_or(false);
            if matches_stem && good_ext {
                let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                    best = Some((mtime, p));
                }
            }
        }
    }
    best.map(|(_, p)| p.to_string_lossy().to_string()).unwrap_or_else(|| output.to_string())
}

/// Parse an mkpfs stderr progress line, e.g. `[####----] 42% compress @ ...`
/// into `(percent, phase)`. Mirrors `_PROGRESS_RE` in runner.py.
pub fn parse_progress(line: &str) -> Option<(u8, String)> {
    let bytes = line.as_bytes();
    for (i, _) in line.match_indices('%') {
        // Walk back over the digits before '%'.
        let mut start = i;
        while start > 0 && bytes[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == i {
            continue;
        }
        let pct: u16 = line[start..i].parse().ok()?;
        if pct > 100 {
            continue;
        }
        // Phase = first run of letters/underscore after the '%' and whitespace.
        let rest = line[i + 1..].trim_start();
        let phase: String = rest.chars().take_while(|c| c.is_ascii_alphabetic() || *c == '_').collect();
        if phase.is_empty() {
            continue;
        }
        return Some((pct as u8, phase));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_filename_strips_illegal() {
        assert_eq!(safe_filename("Mortal Kombat: Legacy"), "Mortal Kombat- Legacy");
        assert_eq!(safe_filename("trail. "), "trail");
        assert_eq!(safe_filename(":::"), "---");
    }

    #[test]
    fn parses_progress_lines() {
        assert_eq!(parse_progress("[####------]  42% compress @ 12MB/s"), Some((42, "compress".into())));
        assert_eq!(parse_progress("100% done"), Some((100, "done".into())));
        assert_eq!(parse_progress("no percent here"), None);
        assert_eq!(parse_progress("999% nonsense"), None);
    }

    #[test]
    fn pack_args_compressed_and_exfat() {
        let mut s: PackSettings = serde_json::from_str("{}").unwrap();
        let a = build_pack_args("/src", "/out.ffpfsc", &s);
        assert!(a.windows(2).any(|w| w == ["--compression-level", "9"]));
        assert!(a.contains(&"auto-fit".to_string()));
        assert!(a.contains(&"--raw".to_string()));

        s.output_format = "exfat".into();
        let e = build_pack_args("/src", "/out.exfat", &s);
        assert_eq!(e[0..2], ["pack", "exfat"]);
        assert!(e.contains(&"--overwrite".to_string()));
    }

    #[test]
    fn finds_game_dumps() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("deep/MyGame");
        std::fs::create_dir_all(game.join("sce_sys")).unwrap();
        std::fs::write(
            game.join("sce_sys/param.json"),
            r#"{"localizedParameters":{"defaultLanguage":"en-US","en-US":{"titleName":"My Game"}}}"#,
        )
        .unwrap();
        let found = find_game_dirs(tmp.path(), 3);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "My Game");
    }
}
