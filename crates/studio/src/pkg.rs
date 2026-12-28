//! Reads PS4 (`param.sfo`) and PS5 (`param.json`) `.pkg` metadata and cover art, and finds packages.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const ENTRY_PARAM_SFO: u32 = 0x1000;
const ENTRY_ICON0_PNG: u32 = 0x1200;
const ENTRY_PARAM_JSON: u32 = 0x2000;
const PS5_ADD_ON: u32 = 0x21;
/// Sizes come from the file, so a damaged one must not make us allocate gigabytes.
const MAX_ENTRIES: u32 = 65_536;
const MAX_ENTRY_BYTES: u32 = 32 * 1024 * 1024;

const LANGUAGES: [&str; 30] = [
    "JA", "EN", "FR", "ES", "DE", "IT", "NL", "PT", "RU", "KO", "CH", "ZH", "FI", "SV", "DA", "NO", "PL", "BR", "GB",
    "TR", "LA", "AR", "CA", "CS", "HU", "EL", "RO", "TH", "VI", "IN",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PkgInfo {
    pub path: String,
    /// PS4 or PS5.
    pub console: String,
    pub title: String,
    pub title_id: String,
    pub content_id: String,
    /// Game, Update, DLC, or the raw code when unknown.
    pub category: String,
    pub version: String,
    pub app_ver: String,
    /// `app_ver(U)` for updates, otherwise `version`.
    pub ver: String,
    pub app_type: String,
    pub format: String,
    pub parental_level: String,
    pub sys_ver: String,
    pub region: String,
    pub languages: String,
    pub size: u64,
}

fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn le32(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// The package's file table. A PS5 package wraps the PS4-style container, and `base` is where that starts.
struct Table {
    base: u64,
    content_type: u32,
    entries: Vec<u8>,
}

impl Table {
    fn open(file: &mut File) -> Option<Self> {
        let mut head = [0u8; 0x78];
        let mut base = 0;
        file.read_exact(&mut head).ok()?;
        if &head[..4] == b"\x7FFIH" {
            base = u64::from_le_bytes(head[0x58..0x60].try_into().unwrap());
            file.seek(SeekFrom::Start(base)).ok()?;
            file.read_exact(&mut head).ok()?;
        }
        let count = be32(&head, 0x10);
        if &head[..4] != b"\x7FCNT" || count > MAX_ENTRIES {
            return None;
        }
        let mut entries = vec![0u8; count as usize * 32];
        file.seek(SeekFrom::Start(base.checked_add(be32(&head, 0x18).into())?)).ok()?;
        file.read_exact(&mut entries).ok()?;
        Some(Self { base, content_type: be32(&head, 0x74), entries })
    }

    fn read(&self, file: &mut File, kind: u32) -> Option<Vec<u8>> {
        let entry = self.entries.as_chunks::<32>().0.iter().find(|e| be32(*e, 0) == kind)?;
        let (offset, size) = (be32(entry, 16), be32(entry, 20));
        if size > MAX_ENTRY_BYTES {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        file.seek(SeekFrom::Start(self.base.checked_add(offset.into())?)).ok()?;
        file.read_exact(&mut data).ok()?;
        Some(data)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace(['\u{FFFD}', '\0'], "")
}

fn parse_sfo(data: &[u8]) -> Option<HashMap<String, String>> {
    if !data.starts_with(b"\0PSF") {
        return None;
    }
    let (labels, values, count) = (le32(data, 8)?, le32(data, 12)?, le32(data, 16)?);
    let mut out = HashMap::new();
    for section in data.get(20..)?.as_chunks::<16>().0.iter().take(count) {
        let label = labels + u16::from_le_bytes([section[0], section[1]]) as usize;
        let name = data.get(label..)?.split(|b| *b == 0).next()?;
        let (used, start) = (le32(section, 4)?, values + le32(section, 12)?);
        let value = match section[3] {
            2 => text(data.get(start..start + used.saturating_sub(1))?),
            4 => format!("{:X}", le32(data, start)?),
            _ => continue,
        };
        out.insert(text(name), value);
    }
    Some(out)
}

/// 0x05050000 is 5.05 and 0x10010000 is 10.01.
fn firmware(system: u32) -> String {
    if system == 0 {
        String::new()
    } else {
        format!("{:x}.{:02x}", system >> 24, system >> 16 & 0xFF)
    }
}

fn region(content_id: &str) -> String {
    match content_id.bytes().next() {
        Some(b'E') => "EU",
        Some(b'U') => "US",
        Some(b'H') => "CN",
        Some(b'I') => "IN",
        Some(b'J') => "JP",
        _ => "UNKNOWN",
    }
    .into()
}

/// `None` when the file is not a readable package.
pub fn read(path: &Path) -> Option<PkgInfo> {
    let mut file = File::open(path).ok()?;
    let table = Table::open(&mut file)?;
    // Some PS4 packages also hold a partial `param.json`, so `param.sfo` decides.
    let info = match table.read(&mut file, ENTRY_PARAM_SFO) {
        Some(sfo) => read_ps4(&sfo)?,
        None => read_ps5(&table.read(&mut file, ENTRY_PARAM_JSON)?, table.content_type)?,
    };
    Some(PkgInfo { path: path.to_string_lossy().into_owned(), size: file.metadata().ok()?.len(), ..info })
}

// shortcut: PS5 updates are listed as games, as no sample shows how they are marked; add it when one turns up.
fn read_ps5(json: &[u8], content_type: u32) -> Option<PkgInfo> {
    let param: Value = serde_json::from_slice(json).ok()?;
    let get = |key: &str| param[key].as_str().unwrap_or_default().trim().to_owned();
    let names = param["localizedParameters"].as_object()?;
    let name = |language: &str| names.get(language)?["titleName"].as_str().filter(|t| !t.trim().is_empty());
    let default = names.get("defaultLanguage").and_then(Value::as_str).unwrap_or_default();
    let system = u64::from_str_radix(get("requiredSystemSoftwareVersion").trim_start_matches("0x"), 16).unwrap_or(0);
    let (version, content_id) = (get("contentVersion"), get("contentId"));
    Some(PkgInfo {
        console: "PS5".into(),
        title: name(default).or_else(|| names.keys().find_map(|l| name(l))).unwrap_or_default().trim().to_owned(),
        title_id: get("titleId"),
        category: if content_type == PS5_ADD_ON { "DLC" } else { "Game" }.into(),
        ver: version.clone(),
        version,
        sys_ver: firmware((system >> 32) as u32),
        region: region(&content_id),
        content_id,
        languages: names.keys().filter(|l| name(l).is_some()).cloned().collect::<Vec<_>>().join(","),
        ..Default::default()
    })
}

fn read_ps4(data: &[u8]) -> Option<PkgInfo> {
    let sfo = parse_sfo(data)?;
    let get = |key: &str| sfo.get(key).cloned().unwrap_or_default();
    let category = get("CATEGORY");
    let (version, app_ver, content_id) = (get("VERSION"), get("APP_VER"), get("CONTENT_ID"));
    let system = u32::from_str_radix(&get("SYSTEM_VER"), 16).unwrap_or(0);
    let languages =
        LANGUAGES.iter().enumerate().filter(|(i, _)| sfo.get(&format!("TITLE_{i:02}")).is_some_and(|t| !t.is_empty()));
    Some(PkgInfo {
        // PS5 titles can be packed in the PS4 format.
        console: if get("TITLE_ID").starts_with("PPSA") { "PS5" } else { "PS4" }.into(),
        title: get("TITLE").trim().to_owned(),
        title_id: get("TITLE_ID"),
        ver: if category == "gp" { format!("{app_ver}(U)") } else { version.clone() },
        category: match category.as_str() {
            "gd" => "Game".into(),
            "gp" => "Update".into(),
            "ac" => "DLC".into(),
            "" => "Unknown".into(),
            _ => category,
        },
        version,
        app_ver,
        app_type: get("APP_TYPE"),
        format: get("FORMAT"),
        parental_level: get("PARENTAL_LEVEL"),
        sys_ver: firmware(system),
        region: region(&content_id),
        content_id,
        languages: languages.map(|(_, code)| *code).collect::<Vec<_>>().join(","),
        ..Default::default()
    })
}

pub fn cover(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    Table::open(&mut file)?.read(&mut file, ENTRY_ICON0_PNG).filter(|png| png.starts_with(b"\x89PNG"))
}

pub fn is_pkg(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pkg"))
}

#[derive(Debug, Default, Serialize)]
pub struct ScanResult {
    /// Files and folders that could not be read.
    pub skipped: Vec<String>,
    pub cancelled: bool,
}

/// Reads every package in `paths` (files, or folders searched recursively).
pub fn scan(paths: &[PathBuf], cancelled: impl Fn() -> bool, mut found: impl FnMut(PkgInfo)) -> ScanResult {
    let mut result = ScanResult::default();
    let mut seen = std::collections::HashSet::new();
    for entry in paths.iter().flat_map(|p| WalkDir::new(p).sort_by_file_name()) {
        if cancelled() {
            result.cancelled = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                result.skipped.push(error.to_string());
                continue;
            }
        };
        // `._name.pkg` files are macOS metadata, not packages.
        let hidden = entry.file_name().to_string_lossy().starts_with("._");
        if hidden || !entry.path().is_file() || !is_pkg(entry.path()) || !seen.insert(entry.path().to_owned()) {
            continue;
        }
        match read(entry.path()) {
            Some(info) => found(info),
            None => result.skipped.push(entry.path().to_string_lossy().into_owned()),
        }
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal package holding only `param.sfo` and a cover.
    pub(crate) fn fake_pkg(fields: &[(&str, &str)], system_ver: u32) -> Vec<u8> {
        let (mut labels, mut values, mut index) = (vec![], vec![], vec![]);
        let numbers = system_ver.to_le_bytes();
        let all = fields.iter().map(|(k, v)| (*k, 2u8, [v.as_bytes(), b"\0"].concat()));
        for (key, kind, value) in all.chain([("SYSTEM_VER", 4u8, numbers.to_vec())]) {
            index.extend((labels.len() as u16).to_le_bytes());
            index.extend([4, kind]);
            index.extend((value.len() as u32).to_le_bytes());
            index.extend((value.len() as u32).to_le_bytes());
            index.extend((values.len() as u32).to_le_bytes());
            labels.extend([key.as_bytes(), b"\0"].concat());
            values.extend(value);
        }
        let count = fields.len() as u32 + 1;
        let labels_at = 20 + index.len() as u32;
        let mut sfo = b"\0PSF\x01\x01\0\0".to_vec();
        for n in [labels_at, labels_at + labels.len() as u32, count] {
            sfo.extend(n.to_le_bytes());
        }
        sfo.extend([index, labels, values].concat());

        container(&[(ENTRY_PARAM_SFO, &sfo), (ENTRY_PARAM_JSON, b"{}")], 0x1A)
    }

    fn container(params: &[(u32, &[u8])], content_type: u32) -> Vec<u8> {
        let entries = [params, &[(ENTRY_ICON0_PNG, b"\x89PNG-cover")]].concat();
        let mut pkg = vec![0u8; 0x78];
        pkg[..4].copy_from_slice(b"\x7FCNT");
        pkg[0x10..0x14].copy_from_slice(&(entries.len() as u32).to_be_bytes());
        pkg[0x18..0x1C].copy_from_slice(&0x78u32.to_be_bytes());
        pkg[0x74..].copy_from_slice(&content_type.to_be_bytes());
        let mut at = 0x78 + entries.len() as u32 * 32;
        for (kind, data) in &entries {
            for n in [*kind, 0, 0, 0, at, data.len() as u32, 0, 0] {
                pkg.extend(n.to_be_bytes());
            }
            at += data.len() as u32;
        }
        entries.iter().for_each(|(_, data)| pkg.extend(*data));
        pkg
    }

    /// Every truncation and every corrupted byte must be handled, never panic.
    fn survives_damage(path: &Path, good: &[u8]) {
        for cut in 0..good.len() {
            std::fs::write(path, &good[..cut]).unwrap();
            read(path);
        }
        for at in 0..good.len() {
            let mut bad = good.to_vec();
            bad[at] = 0xFF;
            std::fs::write(path, bad).unwrap();
            read(path);
        }
    }

    #[test]
    fn reads_ps5_packages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pkg");
        let json = r#"{"titleId":"PPSA00001","contentId":"UP0001-PPSA00001_00-DEMO","contentVersion":"01.006.038",
            "requiredSystemSoftwareVersion":"0x1360000000000000",
            "localizedParameters":{"defaultLanguage":"en-US","ja-JP":{"titleName":"x"},"en-US":{"titleName":"Demo "}}}"#;
        let mut good = vec![0u8; 0x100];
        good[..4].copy_from_slice(b"\x7FFIH");
        good[0x58..0x60].copy_from_slice(&0x100u64.to_le_bytes());
        good.extend(container(&[(ENTRY_PARAM_JSON, json.as_bytes())], PS5_ADD_ON));
        std::fs::write(&path, &good).unwrap();
        let info = read(&path).unwrap();
        assert_eq!((info.console.as_str(), info.title.as_str(), info.category.as_str()), ("PS5", "Demo", "DLC"));
        assert_eq!((info.ver.as_str(), info.sys_ver.as_str(), info.region.as_str()), ("01.006.038", "13.60", "US"));
        assert_eq!(cover(&path).unwrap(), b"\x89PNG-cover");
        survives_damage(&path, &good);
    }

    #[test]
    fn reads_metadata_and_survives_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.PKG");
        let fields = [
            ("TITLE", "Démo: Game™"),
            ("TITLE_ID", "CUSA00001"),
            ("CONTENT_ID", "EP0001-CUSA00001_00-DEMO"),
            ("CATEGORY", "gp"),
            ("VERSION", "01.00"),
            ("APP_VER", "01.05"),
            ("TITLE_01", "x"),
            ("TITLE_21", "y"),
        ];
        let good = fake_pkg(&fields, 0x1001_0000);
        std::fs::write(&path, &good).unwrap();
        let info = read(&path).unwrap();
        assert_eq!((info.title.as_str(), info.title_id.as_str()), ("Démo: Game™", "CUSA00001"));
        assert_eq!((info.category.as_str(), info.ver.as_str()), ("Update", "01.05(U)"));
        assert_eq!((info.sys_ver.as_str(), info.region.as_str()), ("10.01", "EU"));
        assert_eq!((info.languages.as_str(), info.size), ("EN,AR", good.len() as u64));
        assert_eq!(cover(&path).unwrap(), b"\x89PNG-cover");

        assert_eq!(info.console, "PS4");
        survives_damage(&path, &good);
        let mut found = 0;
        let result = scan(&[dir.path().into(), path.clone()], || false, |_| found += 1);
        assert_eq!(found + result.skipped.len(), 1, "the same file is read once");
    }
}
