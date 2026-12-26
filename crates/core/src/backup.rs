//! Versioned, verified copies of the original game. A finished backup is never
//! written to again.

use crate::fsutil::{self, Ctx};
use crate::scanner::{self, GameInfo};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
const MANIFEST: &str = "backup-manifest.json";
const INTENT: &str = "intent.json";
const PARTIAL: &str = ".partial-";

/// Folder layout for one game inside the library.
#[derive(Debug, Clone)]
pub struct GameDirs {
    pub key: String,
    pub root: PathBuf,
}

impl GameDirs {
    pub fn new(library: &Path, key: &str) -> Self {
        GameDirs { key: key.to_string(), root: library.join("Games").join(key) }
    }
    pub fn original(&self) -> PathBuf {
        self.root.join("Original")
    }
    pub fn working(&self) -> PathBuf {
        self.root.join("Working")
    }
    pub fn snapshots(&self) -> PathBuf {
        self.root.join("Snapshots")
    }
    pub fn backport(&self) -> PathBuf {
        self.root.join("Backport")
    }
    pub fn packages(&self) -> PathBuf {
        self.root.join("Packages")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("Logs")
    }
    pub fn backup_files(&self, id: &str) -> Result<PathBuf> {
        Ok(fsutil::safe_join(&self.original(), id)?.join("files"))
    }
}

/// Where games' backups, working copies and packages are kept.
#[derive(Debug, Clone)]
pub enum Place {
    /// One folder for all games.
    Library(PathBuf),
    /// A `_PS5PKG` folder inside each game folder.
    GameFolder,
}

impl Place {
    pub fn dirs(&self, key: &str, source: &Path) -> GameDirs {
        match self {
            Place::Library(library) => GameDirs::new(library, key),
            Place::GameFolder => GameDirs { key: key.to_string(), root: source.join(fsutil::WORK_DIR) },
        }
    }
}

/// Folder name for a game: its title ID, or a stable id derived from its path.
pub fn game_key(info: &GameInfo) -> String {
    match &info.title_id {
        Some(id) if scanner::is_title_id(id) => id.clone(),
        _ => format!("UNKNOWN-{}", &fsutil::sha256_bytes(info.path.as_bytes())[..8]),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub backup_id: String,
    pub title_id: String,
    pub source_path: String,
    pub created_at: String,
    pub app_version: String,
    pub game: GameInfo,
    pub directories: Vec<String>,
    pub files: Vec<ManifestFile>,
    pub total_bytes: u64,
    /// Set only after every copied file was re-read and matched.
    pub verified: bool,
    pub verified_at: Option<String>,
}

impl Manifest {
    pub fn index(&self) -> BTreeMap<&str, &ManifestFile> {
        self.files.iter().map(|f| (f.path.as_str(), f)).collect()
    }
}

#[derive(Serialize, Deserialize)]
struct Intent {
    source_path: String,
    started_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub backup_id: String,
    pub created_at: String,
    pub source_path: String,
    pub game_version: Option<String>,
    pub files: usize,
    pub total_bytes: u64,
    pub verified: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Partial {
    pub name: String,
    pub source_path: Option<String>,
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct VerifyReport {
    pub backup_id: String,
    pub ok: bool,
    pub checked: usize,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    pub changed: Vec<String>,
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn number_of(name: &str) -> Option<u32> {
    name.strip_prefix(PARTIAL).unwrap_or(name).strip_prefix("backup-")?.parse().ok()
}

pub fn load(dirs: &GameDirs, id: &str) -> Result<Manifest> {
    let manifest: Manifest = fsutil::read_json(&fsutil::safe_join(&dirs.original(), id)?.join(MANIFEST))?;
    validate(&manifest)?;
    if manifest.backup_id != id {
        bail!("manifest in {id} belongs to {}", manifest.backup_id);
    }
    Ok(manifest)
}

fn validate(manifest: &Manifest) -> Result<()> {
    if manifest.schema_version != SCHEMA {
        bail!("unsupported backup manifest version {}", manifest.schema_version);
    }
    let root = Path::new("x");
    let mut seen = BTreeSet::new();
    for path in manifest.files.iter().map(|f| &f.path).chain(&manifest.directories) {
        fsutil::safe_join(root, path)?;
        if !seen.insert(path) {
            bail!("manifest lists {path} twice");
        }
    }
    Ok(())
}

pub fn list(dirs: &GameDirs) -> Vec<Summary> {
    entry_names(&dirs.original())
        .into_iter()
        .filter(|n| !n.starts_with('.'))
        .map(|id| match load(dirs, &id) {
            Ok(m) => Summary {
                backup_id: id,
                created_at: m.created_at,
                source_path: m.source_path,
                game_version: m.game.version,
                files: m.files.len(),
                total_bytes: m.total_bytes,
                verified: m.verified,
                error: None,
            },
            Err(error) => Summary {
                backup_id: id,
                created_at: String::new(),
                source_path: String::new(),
                game_version: None,
                files: 0,
                total_bytes: 0,
                verified: false,
                error: Some(format!("{error:#}")),
            },
        })
        .collect()
}

/// Backups that were interrupted before they were verified.
pub fn partials(dirs: &GameDirs) -> Vec<Partial> {
    entry_names(&dirs.original())
        .into_iter()
        .filter(|n| n.starts_with(PARTIAL))
        .map(|name| {
            let intent: Option<Intent> = fsutil::read_json(&dirs.original().join(&name).join(INTENT)).ok();
            Partial {
                source_path: intent.as_ref().map(|i| i.source_path.clone()),
                started_at: intent.map(|i| i.started_at),
                name,
            }
        })
        .collect()
}

/// Deletes an unfinished copy. Only called when the user asks.
pub fn discard_partial(dirs: &GameDirs, name: &str) -> Result<()> {
    if !name.starts_with(PARTIAL) {
        bail!("{name} is not an unfinished backup");
    }
    fsutil::remove_own_dir(&fsutil::safe_join(&dirs.original(), name)?)
}

/// Newest verified backup made from `source`.
pub fn latest_verified(dirs: &GameDirs, source: &Path) -> Option<String> {
    list(dirs)
        .into_iter()
        .filter(|s| s.verified && Path::new(&s.source_path) == source)
        .max_by_key(|s| number_of(&s.backup_id))
        .map(|s| s.backup_id)
}

/// [`create_in`] a central library folder.
pub fn create(library: &Path, source: &Path, ctx: &Ctx) -> Result<(GameDirs, Manifest)> {
    create_in(&Place::Library(library.to_path_buf()), source, ctx)
}

/// Creates (or resumes) a backup of `source` and verifies it. Game files are only
/// read; with [`Place::GameFolder`] the copy goes into the skipped `_PS5PKG` folder.
pub fn create_in(place: &Place, source: &Path, ctx: &Ctx) -> Result<(GameDirs, Manifest)> {
    let source = fsutil::canonicalize(source).with_context(|| format!("source folder {}", source.display()))?;
    match place {
        Place::Library(library) if fsutil::overlaps(&source, library) => {
            bail!("the library folder and the game folder must not contain each other")
        }
        Place::GameFolder => {
            if source.components().any(|c| c.as_os_str() == fsutil::WORK_DIR) {
                bail!("{} is inside a work folder, not a game", source.display());
            }
            let work = source.join(fsutil::WORK_DIR);
            if fs::symlink_metadata(&work).is_ok_and(|m| !m.is_dir()) {
                bail!("{} exists and is not a folder", work.display());
            }
        }
        Place::Library(_) => {}
    }
    ctx.log(format!("Scanning {}", source.display()));
    let mut game = scanner::analyze(&source, ctx)?;
    game.path = source.to_string_lossy().into_owned();
    let tree = fsutil::walk(&source)?;
    let dirs = place.dirs(&game_key(&game), &source);
    let originals = dirs.original();
    fs::create_dir_all(&originals)?;

    let resume = partials(&dirs).into_iter().find(|p| p.source_path.as_deref() == Some(game.path.as_str()));
    let (id, partial) = match resume {
        Some(p) => {
            ctx.log(format!("Resuming unfinished backup {}", p.name));
            (p.name.trim_start_matches(PARTIAL).to_string(), originals.join(p.name))
        }
        None => {
            let next = entry_names(&originals).iter().filter_map(|n| number_of(n)).max().unwrap_or(0) + 1;
            let id = format!("backup-{next:03}");
            let partial = originals.join(format!("{PARTIAL}{id}"));
            fs::create_dir(&partial)?;
            (id, partial)
        }
    };
    fsutil::write_json(&partial.join(INTENT), &Intent { source_path: game.path.clone(), started_at: fsutil::now() })?;
    let files = partial.join("files");
    fs::create_dir_all(&files)?;

    let present: u64 = fsutil::walk(&files)?.total;
    fsutil::ensure_space(&files, tree.total.saturating_sub(present))?;

    for dir in &tree.dirs {
        fs::create_dir_all(fsutil::safe_join(&files, dir)?)?;
    }
    let mut manifest_files = Vec::with_capacity(tree.files.len());
    let mut done = 0;
    for file in &tree.files {
        ctx.check()?;
        ctx.progress(done, tree.total * 2, &file.path);
        let from = fsutil::safe_join(&source, &file.path)?;
        let to = fsutil::safe_join(&files, &file.path)?;
        let sha256 = fsutil::sha256_file(&from, ctx)?;
        let already = to.is_file() && fs::metadata(&to)?.len() == file.size && fsutil::sha256_file(&to, ctx)? == sha256;
        if !already {
            // The copy is only trusted once it re-reads to the same hash as the source,
            // so a truncated or dropped network read is caught and repeated now instead
            // of surfacing hours later as a failed verification.
            fsutil::copy_verified(&from, &to, &sha256, ctx)?;
        }
        manifest_files.push(ManifestFile { path: file.path.clone(), size: file.size, sha256 });
        done += file.size;
    }

    // A source that changed underneath us would make the backup inconsistent.
    let after = fsutil::walk(&source)?;
    let stamp = |t: &fsutil::Tree| t.files.iter().map(|f| (f.path.clone(), f.size, f.mtime_ns)).collect::<Vec<_>>();
    if stamp(&after) != stamp(&tree) {
        bail!("the source folder changed while it was being backed up; run the backup again");
    }

    // Remove leftovers a resumed copy might hold that the source no longer has.
    let wanted: BTreeSet<&str> = tree.files.iter().map(|f| f.path.as_str()).collect();
    for extra in fsutil::walk(&files)?.files.iter().filter(|f| !wanted.contains(f.path.as_str())) {
        fs::remove_file(fsutil::safe_join(&files, &extra.path)?)?;
    }

    let mut manifest = Manifest {
        schema_version: SCHEMA,
        backup_id: id.clone(),
        title_id: dirs.key.clone(),
        source_path: game.path.clone(),
        created_at: fsutil::now(),
        app_version: crate::APP_VERSION.to_string(),
        game,
        directories: tree.dirs.clone(),
        files: manifest_files,
        total_bytes: tree.total,
        verified: false,
        verified_at: None,
    };
    fsutil::write_json(&partial.join(MANIFEST), &manifest)?;

    ctx.log("Verifying the backup");
    let report = check(&files, &manifest, ctx, tree.total)?;
    if !report.ok {
        bail!(
            "backup verification failed: {} missing, {} changed, {} unexpected{}",
            report.missing.len(),
            report.changed.len(),
            report.extra.len(),
            named(&report)
        );
    }
    manifest.verified = true;
    manifest.verified_at = Some(fsutil::now());
    fsutil::write_json(&partial.join(MANIFEST), &manifest)?;

    let final_dir = originals.join(&id);
    if final_dir.exists() {
        bail!("{} already exists; refusing to overwrite a backup", final_dir.display());
    }
    fs::rename(&partial, &final_dir)?;
    fs::remove_file(final_dir.join(INTENT))?;
    for file in &manifest.files {
        // Protection only; the hashes are what prove the backup. Some shares refuse it.
        if let Err(error) = fsutil::set_readonly(&fsutil::safe_join(&final_dir.join("files"), &file.path)?, true) {
            ctx.log(format!("Backup files could not be marked read-only: {error:#}"));
            break;
        }
    }
    ctx.log(format!("Backup {id} verified: {} files", manifest.files.len()));
    Ok((dirs, manifest))
}

fn check(files: &Path, manifest: &Manifest, ctx: &Ctx, already_done: u64) -> Result<VerifyReport> {
    let tree = fsutil::walk(files)?;
    let present: BTreeMap<&str, u64> = tree.files.iter().map(|f| (f.path.as_str(), f.size)).collect();
    let mut report = VerifyReport { backup_id: manifest.backup_id.clone(), ..Default::default() };
    let mut done = already_done;
    for expected in &manifest.files {
        ctx.check()?;
        ctx.progress(done, already_done + manifest.total_bytes, &expected.path);
        match present.get(expected.path.as_str()) {
            None => report.missing.push(expected.path.clone()),
            Some(&size) => {
                let path = fsutil::safe_join(files, &expected.path)?;
                // A second look rules out a one-off bad read from a network share.
                if size != expected.size
                    || (fsutil::sha256_file(&path, ctx)? != expected.sha256
                        && fsutil::sha256_file(&path, ctx)? != expected.sha256)
                {
                    report.changed.push(expected.path.clone());
                }
                report.checked += 1;
            }
        }
        done += expected.size;
    }
    let listed = manifest.index();
    report.extra = present.keys().filter(|p| !listed.contains_key(*p)).map(|p| p.to_string()).collect();
    report.ok = report.missing.is_empty() && report.changed.is_empty() && report.extra.is_empty();
    Ok(report)
}

/// Re-hashes a backup and records the outcome in its manifest.
pub fn verify(dirs: &GameDirs, id: &str, ctx: &Ctx) -> Result<VerifyReport> {
    let mut manifest = load(dirs, id)?;
    let report = check(&dirs.backup_files(id)?, &manifest, ctx, 0)?;
    manifest.verified = report.ok;
    manifest.verified_at = Some(fsutil::now());
    fsutil::write_json(&dirs.original().join(id).join(MANIFEST), &manifest)?;
    Ok(report)
}

/// ": changed a/b.bin, missing ..." for the first few offending files.
fn named(report: &VerifyReport) -> String {
    let list = |label: &str, paths: &[String]| {
        (!paths.is_empty()).then(|| {
            format!(
                "{label} {}{}",
                paths.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
                if paths.len() > 3 { ", …" } else { "" }
            )
        })
    };
    let parts: Vec<String> =
        [list("changed", &report.changed), list("missing", &report.missing), list("unexpected", &report.extra)]
            .into_iter()
            .flatten()
            .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join("; "))
    }
}

/// Verifies and returns the manifest, failing if anything is wrong.
pub fn require_verified(dirs: &GameDirs, id: &str, ctx: &Ctx) -> Result<Manifest> {
    ctx.log(format!("Verifying backup {id}"));
    let report = verify(dirs, id, ctx)?;
    if !report.ok {
        bail!(
            "backup {id} failed verification: {} missing, {} changed, {} unexpected{}. Make a new backup.",
            report.missing.len(),
            report.changed.len(),
            report.extra.len(),
            named(&report)
        );
    }
    load(dirs, id)
}
