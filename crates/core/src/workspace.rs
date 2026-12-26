//! The working copy: the only place game files are ever modified. Every change is
//! journalled and preceded by a snapshot.

use crate::backup::{self, GameDirs, ManifestFile};
use crate::fsutil::{self, Ctx};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;
const STATE: &str = "state.json";
const SNAPSHOT: &str = "snapshot.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub mtime_ns: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    /// Hash in the original backup; `None` for a file the original does not have.
    pub original_sha256: Option<String>,
    /// Hash after the operation; `None` when the file was removed.
    pub modified_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpStatus {
    Pending,
    Completed,
    Partial,
    Failed,
    Recovered,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    pub operation: String,
    pub title_id: String,
    pub backup_id: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: OpStatus,
    pub target_sdk: Option<u8>,
    /// State of the working copy before this operation.
    pub snapshot_id: String,
    pub files_modified: Vec<FileChange>,
    pub error: Option<String>,
}

impl Operation {
    /// True when the working copy may be half-modified.
    pub fn unresolved(&self) -> bool {
        self.status == OpStatus::Pending || (self.status == OpStatus::Failed && !self.files_modified.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackportMark {
    pub operation_id: String,
    pub target_sdk: u8,
    pub partial: bool,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub schema_version: u32,
    pub title_id: String,
    pub backup_id: String,
    pub created_at: String,
    pub baseline: BTreeMap<String, Stamp>,
    pub operations: Vec<Operation>,
    pub backport: Option<BackportMark>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub id: String,
    pub created_at: String,
    pub label: String,
    pub backup_id: String,
    pub backport: Option<BackportMark>,
    /// Files that differed from the original backup.
    pub files: Vec<ManifestFile>,
    /// Original files that were absent.
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    Modified,
    Added,
    Removed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub path: String,
    pub status: ChangeStatus,
    pub original_size: Option<u64>,
    pub current_size: Option<u64>,
    pub original_sha256: Option<String>,
    pub current_sha256: Option<String>,
    pub modified_at: Option<String>,
    pub operation_id: Option<String>,
    pub operation: Option<String>,
    /// The current content is not what any recorded operation produced.
    pub unexpected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Compare {
    pub path: String,
    pub original_size: Option<u64>,
    pub current_size: Option<u64>,
    pub differing_bytes: u64,
    pub first_difference: Option<u64>,
    pub original_hex: String,
    pub current_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Restore {
    All,
    Files { paths: Vec<String> },
    Snapshot { snapshot_id: String },
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Preview {
    pub backup_id: String,
    pub replace: Vec<String>,
    pub recreate: Vec<String>,
    pub remove: Vec<String>,
    pub unexpected: Vec<String>,
}

#[derive(Debug)]
pub struct Workspace {
    pub dirs: GameDirs,
    pub state: State,
}

pub fn exists(dirs: &GameDirs) -> bool {
    dirs.working().join(STATE).is_file()
}

pub fn open(dirs: &GameDirs) -> Result<Workspace> {
    if !exists(dirs) {
        bail!("there is no working copy for {} yet", dirs.key);
    }
    let state: State = fsutil::read_json(&dirs.working().join(STATE))?;
    if state.schema_version != SCHEMA {
        bail!("unsupported working copy version {}", state.schema_version);
    }
    for path in state.baseline.keys() {
        fsutil::safe_join(Path::new("x"), path)?;
    }
    Ok(Workspace { dirs: dirs.clone(), state })
}

/// Copies a verified backup into a new working copy.
pub fn create(dirs: &GameDirs, backup_id: &str, ctx: &Ctx) -> Result<Workspace> {
    if dirs.working().exists() {
        bail!("a working copy already exists; reset it to start from another backup");
    }
    let manifest = backup::require_verified(dirs, backup_id, ctx)?;
    let staging = dirs.root.join(".partial-working");
    fsutil::remove_own_dir(&staging)?;
    let files = staging.join("files");
    fs::create_dir_all(&files)?;
    fsutil::ensure_space(&files, manifest.total_bytes)?;
    let source = dirs.backup_files(backup_id)?;
    for dir in &manifest.directories {
        fs::create_dir_all(fsutil::safe_join(&files, dir)?)?;
    }
    let mut baseline = BTreeMap::new();
    let mut done = 0;
    ctx.log("Creating the working copy");
    for file in &manifest.files {
        ctx.check()?;
        ctx.progress(done, manifest.total_bytes, &file.path);
        let to = fsutil::safe_join(&files, &file.path)?;
        fsutil::atomic_copy(&fsutil::safe_join(&source, &file.path)?, &to)?;
        if fsutil::sha256_file(&to, ctx)? != file.sha256 {
            bail!("copy of {} does not match the backup", file.path);
        }
        let meta = fs::metadata(&to)?;
        baseline.insert(
            file.path.clone(),
            Stamp { size: file.size, mtime_ns: fsutil::mtime_ns(&meta), sha256: file.sha256.clone() },
        );
        done += file.size;
    }
    let state = State {
        schema_version: SCHEMA,
        title_id: manifest.title_id,
        backup_id: backup_id.to_string(),
        created_at: fsutil::now(),
        baseline,
        operations: Vec::new(),
        backport: None,
    };
    fsutil::write_json(&staging.join(STATE), &state)?;
    fs::rename(&staging, dirs.working())?;
    Ok(Workspace { dirs: dirs.clone(), state })
}

/// Starts over from a backup. The old working copy is moved aside, not deleted.
pub fn reset(dirs: &GameDirs, backup_id: &str, ctx: &Ctx) -> Result<Workspace> {
    backup::require_verified(dirs, backup_id, ctx)?;
    if dirs.working().exists() {
        fs::create_dir_all(dirs.snapshots())?;
        let archive = dirs.snapshots().join(fsutil::new_id("working-archive"));
        fs::rename(dirs.working(), &archive)?;
        ctx.log(format!("Previous working copy kept at {}", archive.display()));
    }
    create(dirs, backup_id, ctx)
}

pub fn snapshots(dirs: &GameDirs) -> Vec<Snapshot> {
    let mut found: Vec<Snapshot> = fs::read_dir(dirs.snapshots())
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .filter_map(|e| fsutil::read_json(&e.path().join(SNAPSHOT)).ok())
                .collect()
        })
        .unwrap_or_default();
    found.sort_by(|a, b| b.id.cmp(&a.id));
    found
}

impl Workspace {
    pub fn files(&self) -> PathBuf {
        self.dirs.working().join("files")
    }

    fn save(&self) -> Result<()> {
        fsutil::write_json(&self.dirs.working().join(STATE), &self.state)
    }

    pub fn unresolved(&self) -> Option<&Operation> {
        self.state.operations.iter().find(|o| o.unresolved())
    }

    fn hash_current(&self, path: &str, ctx: &Ctx) -> Result<Option<String>> {
        let file = fsutil::safe_join(&self.files(), path)?;
        file.is_file().then(|| fsutil::sha256_file(&file, ctx)).transpose()
    }

    /// Differences from the original. Files with an unchanged size and timestamp that
    /// no operation touched are trusted unless `full` asks for every file to be hashed.
    pub fn diff(&self, full: bool, ctx: &Ctx) -> Result<Vec<Change>> {
        let tree = fsutil::walk(&self.files())?;
        let mut last: BTreeMap<&str, (&Operation, &FileChange)> = BTreeMap::new();
        for operation in &self.state.operations {
            for change in &operation.files_modified {
                last.insert(&change.path, (operation, change));
            }
        }
        let change =
            |path: &str, status, base: Option<&Stamp>, size: Option<u64>, sha: Option<String>, mtime: Option<u64>| {
                let by = last.get(path);
                Change {
                    path: path.to_string(),
                    status,
                    original_size: base.map(|b| b.size),
                    current_size: size,
                    original_sha256: base.map(|b| b.sha256.clone()),
                    modified_at: mtime.and_then(|ns| {
                        chrono::DateTime::from_timestamp((ns / 1_000_000_000) as i64, 0).map(|t| {
                            t.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
                        })
                    }),
                    unexpected: by.is_none_or(|(_, c)| c.modified_sha256 != sha),
                    current_sha256: sha,
                    operation_id: by.map(|(o, _)| o.id.clone()),
                    operation: by.map(|(o, _)| o.operation.clone()),
                }
            };
        let mut changes = Vec::new();
        let mut present = BTreeSet::new();
        let mut done = 0;
        for file in &tree.files {
            ctx.check()?;
            ctx.progress(done, tree.total, &file.path);
            done += file.size;
            present.insert(file.path.as_str());
            let base = self.state.baseline.get(&file.path);
            let trusted = !full
                && !last.contains_key(file.path.as_str())
                && base.is_some_and(|b| b.size == file.size && b.mtime_ns == file.mtime_ns);
            if trusted {
                continue;
            }
            let sha = fsutil::sha256_file(&fsutil::safe_join(&self.files(), &file.path)?, ctx)?;
            let status = match base {
                Some(b) if b.sha256 == sha => continue,
                Some(_) => ChangeStatus::Modified,
                None => ChangeStatus::Added,
            };
            changes.push(change(&file.path, status, base, Some(file.size), Some(sha), Some(file.mtime_ns)));
        }
        for (path, base) in self.state.baseline.iter().filter(|(p, _)| !present.contains(p.as_str())) {
            changes.push(change(path, ChangeStatus::Removed, Some(base), None, None, None));
        }
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(changes)
    }

    pub fn compare(&self, path: &str, ctx: &Ctx) -> Result<Compare> {
        let original = fsutil::safe_join(&self.dirs.backup_files(&self.state.backup_id)?, path)?;
        let current = fsutil::safe_join(&self.files(), path)?;
        let open = |p: &Path| -> Result<(Box<dyn Read>, Option<u64>)> {
            if !p.is_file() {
                return Ok((Box::new(std::io::empty()), None));
            }
            let file = File::open(p)?;
            let size = file.metadata()?.len();
            Ok((Box::new(file), Some(size)))
        };
        let (mut a, original_size) = open(&original)?;
        let (mut b, current_size) = open(&current)?;
        if original_size.is_none() && current_size.is_none() {
            bail!("{path} exists in neither copy");
        }
        let fill = |r: &mut Box<dyn Read>, buffer: &mut [u8]| -> Result<usize> {
            let mut n = 0;
            while n < buffer.len() {
                match r.read(&mut buffer[n..])? {
                    0 => break,
                    read => n += read,
                }
            }
            Ok(n)
        };
        let (mut left, mut right) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
        let mut out = Compare {
            path: path.to_string(),
            original_size,
            current_size,
            differing_bytes: 0,
            first_difference: None,
            original_hex: String::new(),
            current_hex: String::new(),
        };
        let mut offset = 0u64;
        loop {
            ctx.check()?;
            let (n, m) = (fill(&mut a, &mut left)?, fill(&mut b, &mut right)?);
            if n == 0 && m == 0 {
                break;
            }
            for i in 0..n.max(m) {
                if (i < n).then(|| left[i]) != (i < m).then(|| right[i]) {
                    out.differing_bytes += 1;
                    if out.first_difference.is_none() {
                        out.first_difference = Some(offset + i as u64);
                        let hex =
                            |s: &[u8]| s.iter().take(32).map(|v| format!("{v:02x}")).collect::<Vec<_>>().join(" ");
                        out.original_hex = hex(&left[i.min(n)..n]);
                        out.current_hex = hex(&right[i.min(m)..m]);
                    }
                }
            }
            offset += n.max(m) as u64;
        }
        Ok(out)
    }

    /// Records how the working copy differs from the original right now.
    pub fn snapshot(&self, label: &str, ctx: &Ctx) -> Result<Snapshot> {
        let changes = self.diff(false, ctx)?;
        let id = fsutil::new_id("snap");
        let staging = self.dirs.snapshots().join(format!(".partial-{id}"));
        fs::create_dir_all(staging.join("files"))?;
        fsutil::ensure_space(&staging, changes.iter().filter_map(|c| c.current_size).sum())?;
        let mut snapshot = Snapshot {
            schema_version: SCHEMA,
            id: id.clone(),
            created_at: fsutil::now(),
            label: label.to_string(),
            backup_id: self.state.backup_id.clone(),
            backport: self.state.backport.clone(),
            files: Vec::new(),
            removed: Vec::new(),
        };
        for change in changes {
            ctx.check()?;
            let (Some(sha256), Some(size)) = (change.current_sha256, change.current_size) else {
                snapshot.removed.push(change.path);
                continue;
            };
            let to = fsutil::safe_join(&staging.join("files"), &change.path)?;
            fsutil::atomic_copy(&fsutil::safe_join(&self.files(), &change.path)?, &to)?;
            if fsutil::sha256_file(&to, ctx)? != sha256 {
                bail!("snapshot copy of {} does not match", change.path);
            }
            snapshot.files.push(ManifestFile { path: change.path, size, sha256 });
        }
        fsutil::write_json(&staging.join(SNAPSHOT), &snapshot)?;
        fs::rename(&staging, self.dirs.snapshots().join(&id))?;
        Ok(snapshot)
    }

    /// Runs a modification as a transaction: snapshot, `pending` journal entry, the
    /// change, then the outcome. `change` must push each path before touching it.
    /// A failed run leaves the files as they are for inspection; `recover` undoes it.
    pub fn run<T>(
        &mut self,
        operation: &str,
        target_sdk: Option<u8>,
        ctx: &Ctx,
        change: impl FnOnce(&Path, &mut Vec<String>) -> Result<T>,
    ) -> Result<(String, T)> {
        if !operation.starts_with("restore") && !operation.starts_with("recover") {
            if let Some(open) = self.unresolved() {
                bail!(
                    "operation {} ({}) did not finish; recover or restore before changing anything else",
                    open.id,
                    open.operation
                );
            }
        }
        let snapshot = self.snapshot(&format!("before {operation}"), ctx)?;
        let id = fsutil::new_id("op");
        self.state.operations.push(Operation {
            id: id.clone(),
            operation: operation.to_string(),
            title_id: self.state.title_id.clone(),
            backup_id: self.state.backup_id.clone(),
            started_at: fsutil::now(),
            finished_at: None,
            status: OpStatus::Pending,
            target_sdk,
            snapshot_id: snapshot.id,
            files_modified: Vec::new(),
            error: None,
        });
        self.save()?;
        let mut touched = Vec::new();
        let result = change(&self.files(), &mut touched);
        touched.sort();
        touched.dedup();
        let mut files_modified = Vec::new();
        for path in &touched {
            files_modified.push(FileChange {
                original_sha256: self.state.baseline.get(path).map(|s| s.sha256.clone()),
                // Not cancellable: the journal must be written.
                modified_sha256: self.hash_current(path, &Ctx::silent())?,
                path: path.clone(),
            });
        }
        let entry = self.state.operations.last_mut().ok_or_else(|| anyhow!("journal entry vanished"))?;
        entry.files_modified = files_modified;
        entry.finished_at = Some(fsutil::now());
        entry.status = if result.is_ok() { OpStatus::Completed } else { OpStatus::Failed };
        entry.error = result.as_ref().err().map(|e| format!("{e:#}"));
        self.save()?;
        result.map(|value| (id, value))
    }

    /// Marks the last operation partial and/or updates the backport status.
    pub fn finish_backport(&mut self, mark: BackportMark) -> Result<()> {
        if let Some(entry) = self.state.operations.last_mut().filter(|o| o.id == mark.operation_id) {
            if mark.partial {
                entry.status = OpStatus::Partial;
            }
        }
        self.state.backport = Some(mark);
        self.save()
    }

    /// Copies a folder of modified files over the working copy.
    pub fn overlay(&mut self, folder: &Path, ctx: &Ctx) -> Result<String> {
        if fsutil::overlaps(folder, &self.dirs.root) {
            bail!("the modification folder must be outside this game's library folder");
        }
        let tree = fsutil::walk(folder)?;
        if tree.files.is_empty() {
            bail!("the modification folder is empty");
        }
        fsutil::ensure_space(&self.files(), tree.total)?;
        let (id, ()) = self.run("overlay", None, ctx, |root, touched| {
            for file in &tree.files {
                ctx.check()?;
                ctx.log(format!("Applying {}", file.path));
                touched.push(file.path.clone());
                fsutil::atomic_copy(&fsutil::safe_join(folder, &file.path)?, &fsutil::safe_join(root, &file.path)?)?;
            }
            Ok(())
        })?;
        Ok(id)
    }

    /// What each affected path should become: `Some(file)` to copy, `None` to remove.
    fn restore_targets(
        &self,
        mode: &Restore,
        changes: &[Change],
    ) -> Result<BTreeMap<String, Option<(PathBuf, String)>>> {
        let backup = self.dirs.backup_files(&self.state.backup_id)?;
        let original = |path: &str| -> Result<Option<(PathBuf, String)>> {
            self.state.baseline.get(path).map(|s| Ok((fsutil::safe_join(&backup, path)?, s.sha256.clone()))).transpose()
        };
        let mut targets = BTreeMap::new();
        match mode {
            Restore::All => {
                for change in changes {
                    targets.insert(change.path.clone(), original(&change.path)?);
                }
            }
            Restore::Files { paths } => {
                if paths.is_empty() {
                    bail!("select at least one file to restore");
                }
                for path in paths {
                    if !changes.iter().any(|c| &c.path == path) {
                        bail!("{path} is not a modified file");
                    }
                    targets.insert(path.clone(), original(path)?);
                }
            }
            Restore::Snapshot { snapshot_id } => {
                let folder = fsutil::safe_join(&self.dirs.snapshots(), snapshot_id)?;
                let snapshot: Snapshot = fsutil::read_json(&folder.join(SNAPSHOT)).context("snapshot not found")?;
                if snapshot.schema_version != SCHEMA || snapshot.backup_id != self.state.backup_id {
                    bail!(
                        "that snapshot was made from {}, not the current {}",
                        snapshot.backup_id,
                        self.state.backup_id
                    );
                }
                for change in changes {
                    targets.insert(change.path.clone(), original(&change.path)?);
                }
                for file in &snapshot.files {
                    let source = fsutil::safe_join(&folder.join("files"), &file.path)?;
                    targets.insert(file.path.clone(), Some((source, file.sha256.clone())));
                }
                for path in &snapshot.removed {
                    fsutil::safe_join(&self.files(), path)?;
                    targets.insert(path.clone(), None);
                }
                // Drop paths that are already in the wanted state.
                let current: BTreeMap<&str, &Option<String>> =
                    changes.iter().map(|c| (c.path.as_str(), &c.current_sha256)).collect();
                targets.retain(|path, wanted| {
                    let now = match current.get(path.as_str()) {
                        Some(sha) => (*sha).clone(),
                        None => self.state.baseline.get(path).map(|s| s.sha256.clone()),
                    };
                    now != wanted.as_ref().map(|w| w.1.clone())
                });
            }
        }
        Ok(targets)
    }

    pub fn preview(&self, mode: &Restore, ctx: &Ctx) -> Result<Preview> {
        let changes = self.diff(false, ctx)?;
        let mut preview = Preview { backup_id: self.state.backup_id.clone(), ..Default::default() };
        for (path, wanted) in self.restore_targets(mode, &changes)? {
            let exists = fsutil::safe_join(&self.files(), &path)?.is_file();
            if changes.iter().any(|c| c.path == path && c.unexpected) {
                preview.unexpected.push(path.clone());
            }
            match (wanted, exists) {
                (Some(_), true) => preview.replace.push(path),
                (Some(_), false) => preview.recreate.push(path),
                (None, true) => preview.remove.push(path),
                (None, false) => {}
            }
        }
        Ok(preview)
    }

    /// Restores from the verified backup or a snapshot. The state being replaced is
    /// snapshotted first, so removed or overwritten files can be brought back.
    pub fn restore(&mut self, mode: &Restore, ctx: &Ctx) -> Result<String> {
        backup::require_verified(&self.dirs, &self.state.backup_id, ctx)?;
        let changes = self.diff(true, ctx)?;
        let targets = self.restore_targets(mode, &changes)?;
        // Check every source before the first write.
        for (path, wanted) in &targets {
            if let Some((source, sha)) = wanted {
                if &fsutil::sha256_file(source, ctx)? != sha {
                    bail!("the stored copy of {path} is damaged; nothing was changed");
                }
            }
        }
        let name = match mode {
            Restore::All => "restore-all",
            Restore::Files { .. } => "restore-files",
            Restore::Snapshot { .. } => "restore-snapshot",
        };
        let snapshot_mark = match mode {
            Restore::Snapshot { snapshot_id } => {
                let folder = fsutil::safe_join(&self.dirs.snapshots(), snapshot_id)?;
                fsutil::read_json::<Snapshot>(&folder.join(SNAPSHOT))?.backport
            }
            _ => None,
        };
        let (id, ()) = self.run(name, None, ctx, |root, touched| {
            for (done, (path, wanted)) in targets.iter().enumerate() {
                ctx.check()?;
                ctx.progress(done as u64, targets.len() as u64, path);
                let destination = fsutil::safe_join(root, path)?;
                touched.push(path.clone());
                match wanted {
                    Some((source, sha)) => {
                        fsutil::atomic_copy(source, &destination)?;
                        if &fsutil::sha256_file(&destination, ctx)? != sha {
                            bail!("restored {path} does not match");
                        }
                    }
                    None if destination.is_file() => fs::remove_file(&destination)?,
                    None => {}
                }
            }
            Ok(())
        })?;
        match mode {
            Restore::Files { paths } => {
                let touches_backport =
                    self.state.backport.as_ref().is_some_and(|m| m.files.iter().any(|f| paths.contains(f)));
                if let Some(mark) = self.state.backport.as_mut().filter(|_| touches_backport) {
                    mark.partial = true;
                }
            }
            Restore::All | Restore::Snapshot { .. } => {
                self.state.backport = snapshot_mark;
                for operation in self.state.operations.iter_mut().filter(|o| o.unresolved()) {
                    operation.status = OpStatus::Recovered;
                }
            }
        }
        self.save()?;
        Ok(id)
    }

    /// Undoes an unfinished operation by returning to the snapshot taken before it.
    pub fn recover(&mut self, ctx: &Ctx) -> Result<String> {
        let snapshot_id =
            self.unresolved().map(|o| o.snapshot_id.clone()).ok_or_else(|| anyhow!("nothing needs recovery"))?;
        self.restore(&Restore::Snapshot { snapshot_id }, ctx)
    }
}

/// Writes the verified original into a new, empty folder.
pub fn export_original(dirs: &GameDirs, backup_id: &str, destination: &Path, ctx: &Ctx) -> Result<()> {
    if destination.exists() && fs::read_dir(destination)?.next().is_some() {
        bail!("{} is not empty", destination.display());
    }
    if fsutil::overlaps(destination, &dirs.root) {
        bail!("choose a folder outside the library");
    }
    let manifest = backup::require_verified(dirs, backup_id, ctx)?;
    fsutil::ensure_space(destination, manifest.total_bytes)?;
    fsutil::copy_tree(&dirs.backup_files(backup_id)?, destination, ctx, |_| true)?;
    for file in &manifest.files {
        if fsutil::sha256_file(&fsutil::safe_join(destination, &file.path)?, ctx)? != file.sha256 {
            bail!("exported {} does not match the backup", file.path);
        }
    }
    Ok(())
}
