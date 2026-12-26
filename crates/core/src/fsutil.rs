//! File safety primitives: safe paths, hashing, atomic writes, cancellation.

use anyhow::{anyhow, bail, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use walkdir::WalkDir;

/// A progress or log message from a long operation.
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    Progress { done: u64, total: u64, current: String },
}

/// Cancellation flag and event sink carried through every long operation.
#[derive(Clone)]
pub struct Ctx {
    pub cancel: Arc<AtomicBool>,
    sink: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Ctx {
    pub fn new(cancel: Arc<AtomicBool>, sink: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Ctx { cancel, sink: Arc::new(sink) }
    }
    pub fn silent() -> Self {
        Ctx::new(Arc::new(AtomicBool::new(false)), |_| {})
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            bail!("cancelled");
        }
        Ok(())
    }
    pub fn log(&self, message: impl Into<String>) {
        (self.sink)(Event::Log(message.into()));
    }
    pub fn progress(&self, done: u64, total: u64, current: &str) {
        (self.sink)(Event::Progress { done, total, current: current.to_string() });
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Relative path with `/` separators.
    pub path: String,
    pub size: u64,
    pub mtime_ns: u64,
}

#[derive(Debug, Default)]
pub struct Tree {
    pub files: Vec<FileEntry>,
    pub dirs: Vec<String>,
    pub total: u64,
}

pub fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Sortable unique id, e.g. `op-20261130-211500123-0001`.
pub fn new_id(prefix: &str) -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("{prefix}-{}-{n:04}", chrono::Utc::now().format("%Y%m%d-%H%M%S%3f"))
}

pub fn mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

/// The folder this application may create inside a game folder. It is never part
/// of the game: scans, backups and exports skip it.
pub const WORK_DIR: &str = "_PS5PKG";

/// Walks a tree in a stable order. Symlinks and special files are refused so
/// nothing can reach outside the tree.
pub fn walk(root: &Path) -> Result<Tree> {
    if !root.is_dir() {
        bail!("not a folder: {}", root.display());
    }
    let mut tree = Tree::default();
    let entries = WalkDir::new(root).min_depth(1).sort_by_file_name().into_iter();
    for entry in entries.filter_entry(|e| !(e.depth() == 1 && e.file_type().is_dir() && e.file_name() == WORK_DIR)) {
        let entry = entry.with_context(|| format!("reading {}", root.display()))?;
        let rel = entry
            .path()
            .strip_prefix(root)?
            .components()
            .map(|c| {
                c.as_os_str()
                    .to_str()
                    .ok_or_else(|| anyhow!("file name is not valid UTF-8: {}", entry.path().display()))
            })
            .collect::<Result<Vec<_>>>()?
            .join("/");
        let kind = entry.file_type();
        if kind.is_dir() {
            tree.dirs.push(rel);
        } else if kind.is_file() {
            let meta = entry.metadata()?;
            tree.total += meta.len();
            tree.files.push(FileEntry { path: rel, size: meta.len(), mtime_ns: mtime_ns(&meta) });
        } else {
            bail!("symbolic link or special file is not supported: {}", entry.path().display());
        }
    }
    Ok(tree)
}

/// Joins an untrusted relative path (from a manifest or the UI) to `root`.
pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let bad = rel.is_empty()
        || rel.contains('\0')
        || rel.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        || (cfg!(windows) && (rel.contains('\\') || rel.contains(':')));
    if bad {
        bail!("unsafe relative path: {rel:?}");
    }
    Ok(root.join(rel))
}

/// True when either path is the other or lies inside it.
pub fn overlaps(a: &Path, b: &Path) -> bool {
    let a = resolve(a);
    let b = resolve(b);
    a.starts_with(&b) || b.starts_with(&a)
}

/// `fs::canonicalize` without Windows' `\\?\` prefix, which external tools and
/// people do not expect.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    let full = fs::canonicalize(path)?;
    if cfg!(windows) {
        if let Some(text) = full.to_str() {
            return Ok(PathBuf::from(plain_windows_path(text)));
        }
    }
    Ok(full)
}

fn plain_windows_path(path: &str) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) if rest.get(1..2) == Some(":") => rest.to_string(),
        _ => path.to_string(),
    }
}

/// Canonical form of a path that may not exist yet.
pub fn resolve(path: &Path) -> PathBuf {
    if let Ok(p) = canonicalize(path) {
        return p;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => resolve(parent).join(name),
        _ => path.to_path_buf(),
    }
}

pub fn sha256_file(path: &Path, ctx: &Ctx) -> Result<String> {
    // Network shares sometimes end a read early or drop one. A hash is trusted only when
    // exactly as many bytes were read as the file has, and a bad read is repeated.
    let mut last = String::new();
    for attempt in 1..=3 {
        match hash_once(path, ctx) {
            Ok(hash) => return Ok(hash),
            Err(error) => {
                // Cancellation wins over another attempt, and permanent errors are not retried.
                ctx.check()?;
                if !transient(&error) {
                    return Err(error);
                }
                tracing::warn!("hashing {} failed on attempt {attempt}: {error:#}", path.display());
                last = format!("{error:#}");
                sleep_cancellable(Duration::from_secs(2 * attempt), ctx)?;
            }
        }
    }
    bail!("{last} (three attempts)")
}

/// Whether a hashing failure is worth repeating. Opening the file wrong will not fix
/// itself, so clearly permanent I/O errors are returned immediately; everything else
/// (a short read, a dropped connection, `Other`) may succeed on a retry.
fn transient(error: &anyhow::Error) -> bool {
    for cause in error.chain() {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind::*;
            return !matches!(
                io.kind(),
                NotFound | PermissionDenied | AlreadyExists | IsADirectory | NotADirectory | InvalidInput
            );
        }
    }
    true
}

/// Sleeps while still honouring cancellation, so a paused job stops promptly.
fn sleep_cancellable(duration: Duration, ctx: &Ctx) -> Result<()> {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        ctx.check()?;
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn hash_once(path: &Path, ctx: &Ctx) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let expected = file.metadata()?.len();
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        ctx.check()?;
        let n = match file.read(&mut buffer) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buffer[..n]);
    }
    if total != expected {
        bail!("read {total} of {expected} bytes of {}", path.display());
    }
    Ok(hex(&hasher.finalize()))
}

pub fn sha256_bytes(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn temp_sibling(dest: &Path) -> Result<PathBuf> {
    let name = dest.file_name().ok_or_else(|| anyhow!("no file name: {}", dest.display()))?;
    Ok(dest.with_file_name(format!(".{}.{}.tmp", name.to_string_lossy(), new_id("w"))))
}

#[allow(clippy::permissions_set_readonly_false)]
pub fn set_readonly(path: &Path, readonly: bool) -> Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = perms.mode();
        perms.set_mode(if readonly { mode & !0o222 } else { mode | 0o200 });
    }
    #[cfg(not(unix))]
    perms.set_readonly(readonly);
    // Network shares may reject permission changes, so only ask for real ones.
    if perms == fs::metadata(path)?.permissions() {
        return Ok(());
    }
    fs::set_permissions(path, perms).with_context(|| format!("setting permissions on {}", path.display()))
}

/// Pushes a file to storage. On macOS `sync_all` asks the drive to empty its cache
/// (`F_FULLFSYNC`), which network shares reject; a plain `fsync` still works there.
fn flush(file: &File) -> std::io::Result<()> {
    match file.sync_all() {
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => {
            use std::os::fd::AsRawFd;
            // SAFETY: the descriptor stays open for as long as `file` is borrowed.
            if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        }
        result => result,
    }
}

/// Replaces `dest` through a temporary file in the same folder, so a crash never
/// leaves a half-written file under the real name. The result is writable.
pub fn replace_with(dest: &Path, fill: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = temp_sibling(dest)?;
    let result = (|| {
        fill(&temp)?;
        set_readonly(&temp, false)?;
        flush(&File::options().write(true).open(&temp)?).with_context(|| format!("flushing {}", temp.display()))?;
        // Windows cannot rename over a read-only file.
        if cfg!(windows) && dest.exists() {
            set_readonly(dest, false)?;
        }
        fs::rename(&temp, dest).with_context(|| format!("replacing {}", dest.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp); // our own temporary file
    }
    result
}

pub fn atomic_copy(source: &Path, dest: &Path) -> Result<()> {
    replace_with(dest, |temp| {
        fs::copy(source, temp).with_context(|| format!("copying {} to {}", source.display(), dest.display()))?;
        Ok(())
    })
}

/// Copies `source` to `dest` and trusts the result only after re-reading it and seeing
/// `expected`. A network share can end a copy early or drop bytes without raising an
/// error, so a copy that does not match the source is repeated.
pub fn copy_verified(source: &Path, dest: &Path, expected: &str, ctx: &Ctx) -> Result<()> {
    let mut last = String::new();
    for attempt in 1..=3 {
        ctx.check()?;
        let copied = match atomic_copy(source, dest) {
            Ok(()) => true,
            Err(error) => {
                if !transient(&error) {
                    return Err(error);
                }
                last = format!("{error:#}");
                tracing::warn!("copying {} failed on attempt {attempt}: {error:#}", source.display());
                false
            }
        };
        if copied {
            match sha256_file(dest, ctx) {
                Ok(hash) if hash == expected => return Ok(()),
                Ok(hash) => {
                    last = format!("hash {hash}, expected {expected}");
                    tracing::warn!("copy of {} did not match on attempt {attempt}: {last}", dest.display());
                }
                Err(error) => {
                    if !transient(&error) {
                        return Err(error);
                    }
                    last = format!("{error:#}");
                    tracing::warn!("hashing {} after copy failed on attempt {attempt}: {error:#}", dest.display());
                }
            }
        }
        sleep_cancellable(Duration::from_secs(2 * attempt), ctx)?;
    }
    bail!("{} (three attempts)", last)
}

pub fn atomic_write(dest: &Path, data: &[u8]) -> Result<()> {
    replace_with(dest, |temp| {
        let mut file = File::create_new(temp)?;
        file.write_all(data)?;
        Ok(())
    })
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("invalid JSON in {}", path.display()))
}

/// Fails early when the volume holding `dir` cannot take `needed` bytes plus a margin.
pub fn ensure_space(dir: &Path, needed: u64) -> Result<()> {
    let mut probe = dir;
    while !probe.exists() {
        probe = probe.parent().ok_or_else(|| anyhow!("no existing parent for {}", dir.display()))?;
    }
    let free = fs4::available_space(probe)?;
    let wanted = needed.saturating_add(needed / 20).saturating_add(64 << 20);
    if free < wanted {
        bail!("not enough free space at {}: need about {} MB, {} MB free", probe.display(), wanted >> 20, free >> 20);
    }
    Ok(())
}

/// Removes a folder this application created (staging, partial copies). Files are
/// made writable first because copies can inherit read-only permissions.
pub fn remove_own_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in WalkDir::new(dir) {
        let entry = entry?;
        if entry.file_type().is_file() {
            set_readonly(entry.path(), false)?;
        }
    }
    fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))
}

/// Copies every file of `source` (filtered by `keep`) into the new folder `dest`.
pub fn copy_tree(source: &Path, dest: &Path, ctx: &Ctx, keep: impl Fn(&str) -> bool) -> Result<Tree> {
    let tree = walk(source)?;
    fs::create_dir_all(dest)?;
    for dir in tree.dirs.iter().filter(|d| keep(d)) {
        fs::create_dir_all(safe_join(dest, dir)?)?;
    }
    let mut done = 0;
    for file in tree.files.iter().filter(|f| keep(&f.path)) {
        ctx.check()?;
        ctx.progress(done, tree.total, &file.path);
        atomic_copy(&safe_join(source, &file.path)?, &safe_join(dest, &file.path)?)?;
        done += file.size;
    }
    ctx.progress(tree.total, tree.total, "");
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_lose_the_verbatim_prefix_only_when_safe() {
        assert_eq!(plain_windows_path(r"\\?\C:\Games\A"), r"C:\Games\A");
        assert_eq!(plain_windows_path(r"\\?\UNC\nas\games\A"), r"\\nas\games\A");
        assert_eq!(plain_windows_path(r"\\?\Volume{1}\A"), r"\\?\Volume{1}\A");
        assert_eq!(plain_windows_path("/home/a"), "/home/a");
    }

    #[test]
    fn only_transient_errors_are_retried() {
        let io = |kind| anyhow::Error::new(std::io::Error::from(kind));
        // Permanent failures must not be repeated.
        assert!(!transient(&io(std::io::ErrorKind::NotFound)));
        assert!(!transient(&io(std::io::ErrorKind::PermissionDenied)));
        assert!(!transient(&io(std::io::ErrorKind::AlreadyExists)));
        assert!(!transient(&io(std::io::ErrorKind::IsADirectory)));
        assert!(!transient(&io(std::io::ErrorKind::NotADirectory)));
        assert!(!transient(&io(std::io::ErrorKind::InvalidInput)));
        // Flaky-share failures should be.
        assert!(transient(&io(std::io::ErrorKind::UnexpectedEof)));
        assert!(transient(&io(std::io::ErrorKind::ConnectionReset)));
        assert!(transient(&io(std::io::ErrorKind::Other)));
        // A short read bails with a plain message (no I/O error), which is retryable.
        assert!(transient(&anyhow::anyhow!("read 3 of 10 bytes of x")));
    }

    #[test]
    fn copy_verified_writes_a_matching_copy() {
        let dir = std::env::temp_dir().join(format!("ps5pkg-copy-verified-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.bin");
        let dst = dir.join("dst.bin");
        fs::write(&src, b"hello world").unwrap();
        let hash = sha256_file(&src, &Ctx::silent()).unwrap();
        copy_verified(&src, &dst, &hash, &Ctx::silent()).unwrap();
        assert_eq!(sha256_file(&dst, &Ctx::silent()).unwrap(), hash);
        fs::remove_dir_all(&dir).unwrap();
    }
}
