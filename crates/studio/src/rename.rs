//! Renames packages from a metadata template.

use crate::pkg::{is_pkg, PkgInfo};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const TOKENS: [&str; 6] = ["[TITLE]", "[TITLE_ID]", "[SIZE]", "[CATEGORY]", "[SYS_VER]", "[VER]"];

fn human_size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["bytes", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return format!("{n:.1} {unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.1} TB")
}

/// The file name without `.pkg`; empty when the template yields nothing usable.
fn render(template: &str, info: &PkgInfo, dashes: bool) -> String {
    let size = human_size(info.size);
    let values = [&info.title, &info.title_id, &size, &info.category, &info.sys_ver, &info.ver];
    let (mut out, mut rest) = (String::new(), template);
    // One pass, so a title that itself contains "[VER]" is left alone.
    while let Some(c) = rest.chars().next() {
        if let Some(i) = TOKENS.iter().position(|t| rest.starts_with(t)) {
            out.push_str(values[i]);
            rest = &rest[TOKENS[i].len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.retain(|c| (' '..='~').contains(&c) && !r#"<>:"/\|?*"#.contains(c));
    let out = out.trim_start().trim_end_matches([' ', '.']);
    if dashes {
        out.replace(' ', "-")
    } else {
        out.to_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Unchanged,
    Rename,
    /// Another package has, or would get, the same name.
    Conflict,
}

#[derive(Debug, Serialize)]
pub struct Planned {
    pub path: String,
    pub old_name: String,
    pub new_name: String,
    pub status: Status,
}

/// True when `target` exists and is a different file (not just a change of letter case).
fn taken(source: &Path, target: &Path) -> bool {
    target.symlink_metadata().is_ok()
        && match (source.canonicalize(), target.canonicalize()) {
            (Ok(a), Ok(b)) => a != b,
            _ => true,
        }
}

pub fn plan(infos: &[PkgInfo], template: &str, dashes: bool) -> Vec<Planned> {
    let mut planned: Vec<(PathBuf, Planned)> = infos
        .iter()
        .map(|info| {
            let source = Path::new(&info.path);
            let old_name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let stem = render(template, info, dashes);
            let new_name = if stem.is_empty() { old_name.clone() } else { format!("{stem}.pkg") };
            let target = source.with_file_name(&new_name);
            let status = match (new_name == old_name, taken(source, &target)) {
                (true, _) => Status::Unchanged,
                (_, true) => Status::Conflict,
                _ => Status::Rename,
            };
            (target, Planned { path: info.path.clone(), old_name, new_name, status })
        })
        .collect();
    let key = |target: &Path| target.to_string_lossy().to_lowercase();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for (target, _) in &planned {
        *uses.entry(key(target)).or_default() += 1;
    }
    for (target, item) in &mut planned {
        if item.status == Status::Rename && uses[&key(target)] > 1 {
            item.status = Status::Conflict;
        }
    }
    planned.into_iter().map(|(_, item)| item).collect()
}

#[derive(Debug, Deserialize)]
pub struct Rename {
    pub path: String,
    pub new_name: String,
}

#[derive(Debug, Serialize)]
pub struct Renamed {
    pub path: String,
    pub new_path: Option<String>,
    pub error: Option<String>,
}

fn rename_one(item: &Rename) -> Result<PathBuf> {
    let source = Path::new(&item.path);
    let plain = Path::new(&item.new_name).file_name().is_some_and(|name| name == item.new_name.as_str());
    if !plain || item.new_name.contains(['/', '\\', ':']) || !is_pkg(Path::new(&item.new_name)) || !is_pkg(source) {
        bail!("not a valid package name: {}", item.new_name);
    }
    let target = source.with_file_name(&item.new_name);
    // shortcut: another program could create the target between check and rename; use renamex_np/renameat2 if that matters.
    if taken(source, &target) {
        bail!("{} already exists", item.new_name);
    }
    std::fs::rename(source, &target).with_context(|| format!("could not rename {}", source.display()))?;
    Ok(target)
}

/// Each file is independent: one failure does not stop the rest.
pub fn apply(items: &[Rename]) -> Vec<Renamed> {
    items
        .iter()
        .map(|item| match rename_one(item) {
            Ok(target) => {
                Renamed { path: item.path.clone(), new_path: Some(target.to_string_lossy().into_owned()), error: None }
            }
            Err(error) => Renamed { path: item.path.clone(), new_path: None, error: Some(format!("{error:#}")) },
        })
        .collect()
}

pub fn write_csv(destination: &Path, rows: &[Vec<String>]) -> Result<()> {
    let quote = |cell: &String| format!("\"{}\"", cell.replace('"', "\"\""));
    let lines: Vec<String> = rows.iter().map(|row| row.iter().map(quote).collect::<Vec<_>>().join(",")).collect();
    // The BOM makes Excel read the titles as UTF-8.
    std::fs::write(destination, format!("\u{FEFF}{}\r\n", lines.join("\r\n")))
        .with_context(|| format!("could not write {}", destination.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn info(path: &Path, title: &str, id: &str) -> PkgInfo {
        PkgInfo {
            path: path.to_string_lossy().into(),
            title: title.into(),
            title_id: id.into(),
            ver: "01.00".into(),
            size: 1536,
            ..Default::default()
        }
    }

    #[test]
    fn templates() {
        let i = info(Path::new("/x/a.pkg"), "Demo: A/B™ [VER]", "CUSA00001");
        assert_eq!(render("[TITLE] [[TITLE_ID]] [VER]", &i, false), "Demo AB [VER] [CUSA00001] 01.00");
        assert_eq!(render("[TITLE_ID] [SIZE]", &i, true), "CUSA00001-1.5-KB");
        assert_eq!(render("../[TITLE_ID]", &i, false), "..CUSA00001");
        assert_eq!(render("[SYS_VER]", &i, false), "");
    }

    #[test]
    fn never_overwrites_another_package() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        for name in ["one.pkg", "two.pkg", "three.pkg", "CUSA00003.pkg"] {
            fs::write(file(name), name).unwrap();
        }
        let infos = [
            info(&file("one.pkg"), "A", "CUSA00001"),
            info(&file("two.pkg"), "B", "CUSA00001"),
            info(&file("three.pkg"), "C", "CUSA00003"),
        ];
        assert!(plan(&infos, "[TITLE_ID]", false).iter().all(|p| p.status == Status::Conflict));

        // Even when asked directly, the second and third are refused and every file survives.
        let ask = |name: &str, new_name: &str| Rename {
            path: file(name).to_string_lossy().into(),
            new_name: new_name.into(),
        };
        let done = apply(&[
            ask("one.pkg", "CUSA00001.pkg"),
            ask("two.pkg", "CUSA00001.pkg"),
            ask("three.pkg", "CUSA00003.pkg"),
            ask("three.pkg", "../escape.pkg"),
        ]);
        assert_eq!(done.iter().map(|d| d.error.is_none()).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(fs::read_to_string(file("CUSA00001.pkg")).unwrap(), "one.pkg");
        assert_eq!(fs::read_to_string(file("CUSA00003.pkg")).unwrap(), "CUSA00003.pkg");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);

        // Changing only the letter case is allowed.
        assert!(apply(&[ask("two.pkg", "TWO.pkg")])[0].error.is_none());
    }
}
