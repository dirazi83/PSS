//! FPKG building: staging copy, engine build, then verification by unpacking the
//! package and comparing hashes. Nothing is reported as built until that passes.

use crate::backup::{self, GameDirs};
use crate::elf::{self, Kind};
use crate::engine::{BuildInput, Engine, EngineKind};
use crate::fsutil::{self, Ctx};
use crate::scanner::{self, GameInfo};
use crate::{backport, workspace};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Observed 2026-11-30 with LibProsperoPkg 748eabf; remove once a newer pin passes
/// the ignored round-trip test.
pub const ENGINE_LIMITATION: &str =
    "Known engine limitation: the pinned LibProsperoPkg cannot read back the packages it builds, \
so content verification fails and the build is reported as failed";

pub const FPKG_CLI_NOTE: &str = "The fpkg-cli engine has been tested with release 3.3.0 only. Its library leaves \
fakelib/libSceAmpr.sprx and fakelib/libScePlayGo.sprx out of packages";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Working,
    Original,
    /// The game folder as it is: no backup, no backport. It is only read.
    Dump,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Options {
    #[serde(default)]
    pub source: Source,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    /// 32 characters; zeros when empty.
    #[serde(default)]
    pub passcode: String,
    /// The user confirmed replacing an existing package.
    #[serde(default)]
    pub overwrite: bool,
    /// Packaging engine for this build; the setting when absent.
    #[serde(default)]
    pub engine: Option<EngineKind>,
}

impl Options {
    pub fn passcode(&self) -> String {
        if self.passcode.is_empty() {
            "0".repeat(32)
        } else {
            self.passcode.clone()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Preflight {
    pub title: String,
    pub title_id: String,
    pub content_id: String,
    pub version: String,
    pub source: String,
    pub sdk_major: Option<u8>,
    pub target_sdk: Option<u8>,
    pub engine: Option<String>,
    pub engine_kind: Option<EngineKind>,
    pub output_path: String,
    pub output_exists: bool,
    pub size: u64,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub app_version: String,
    pub job_id: String,
    pub title_id: String,
    pub title: String,
    pub content_id: String,
    pub version: String,
    pub source: Source,
    /// The game folder a `Dump` build read; other builds are tied by `backup_id`.
    #[serde(default)]
    pub source_path: String,
    pub backup_id: String,
    pub target_sdk: Option<u8>,
    pub package_path: String,
    pub size: u64,
    pub sha256: String,
    pub engine: Value,
    pub checks: Value,
    pub files_compared: usize,
    /// Metadata under `sce_sys/` that is absent as a file, or that the engine rewrote.
    pub not_content_verified: Vec<String>,
    pub warnings: Vec<String>,
    pub built_at: String,
    /// `verified` means the package unpacked to the staged bytes. It is not a console test.
    pub status: String,
    pub console_tested: bool,
}

struct Resolved {
    root: PathBuf,
    backup_id: String,
    info: GameInfo,
    target_sdk: Option<u8>,
    destination: PathBuf,
}

fn excluded(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    rel == "decrypted"
        || rel.starts_with("decrypted/")
        || name == ".DS_Store"
        || name == "Thumbs.db"
        || name.starts_with("._")
        || name.ends_with(".bak")
        // Backups of original modules left by backport tools; the engine treats them as junk too.
        || name.ends_with(".esbak")
}

/// `01.002.000` to the `NN.NN` form the engine uses.
fn short_version(version: Option<&str>) -> String {
    let v = version.unwrap_or_default();
    let mut parts = v.split('.');
    match (parts.next(), parts.next()) {
        (Some(a), Some(b))
            if a.len() == 2 && b.len() >= 2 && a.chars().chain(b.chars()).all(|c| c.is_ascii_digit()) =>
        {
            // "01.002.000" carries the minor version in the last two digits of the middle part.
            format!("{a}.{}", &b[b.len() - 2..])
        }
        _ => "01.00".into(),
    }
}

fn package_name(options: &Options, content_id: &str, version: &str) -> Result<String> {
    match options.file_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if name.starts_with('.') || name.contains(['/', '\\', ':', '\0']) {
                bail!("the package file name must be a plain file name");
            }
            Ok(if name.to_ascii_lowercase().ends_with(".pkg") { name.into() } else { format!("{name}.pkg") })
        }
        None => {
            let v = version.replace('.', "");
            Ok(format!("{content_id}-A{v}-V{v}.pkg"))
        }
    }
}

fn resolve(
    dirs: &GameDirs,
    source_path: &Path,
    options: &Options,
    ctx: &Ctx,
    problems: &mut Vec<String>,
) -> Result<Resolved> {
    let (root, backup_id, target_sdk) = match options.source {
        Source::Working => {
            let ws = workspace::open(dirs)?;
            if let Some(open) = ws.unresolved() {
                problems.push(format!(
                    "operation {} ({}) did not finish; recover or restore first",
                    open.id, open.operation
                ));
            }
            if ws.state.backport.as_ref().is_some_and(|m| m.partial) {
                problems.push("the backport is partial; finish it or restore before packaging".into());
            }
            let target = ws.state.backport.as_ref().map(|m| m.target_sdk);
            (ws.files(), ws.state.backup_id.clone(), target)
        }
        Source::Dump => (source_path.to_path_buf(), String::new(), None),
        Source::Original => {
            let id = backup::latest_verified(dirs, source_path)
                .ok_or_else(|| anyhow!("there is no verified backup of this folder yet"))?;
            (dirs.backup_files(&id)?, id, None)
        }
    };
    let info = scanner::analyze(&root, ctx)?;
    let output = match options.output_dir.as_deref().filter(|s| !s.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => dirs.packages(),
    };
    let target = fsutil::resolve(&output);
    // The game's own work folder may sit inside the game folder; nothing else there is allowed.
    if !target.starts_with(fsutil::resolve(&dirs.root)) && target.starts_with(fsutil::resolve(source_path)) {
        problems.push(format!("the output folder cannot be inside {}", source_path.display()));
    }
    for forbidden in [dirs.original(), dirs.working()] {
        if target.starts_with(fsutil::resolve(&forbidden)) {
            problems.push(format!("the output folder cannot be inside {}", forbidden.display()));
        }
    }
    if fsutil::resolve(source_path).starts_with(fsutil::resolve(&output)) {
        problems.push("the output folder cannot contain the game folder".into());
    }
    let content_id = info.content_id.clone().unwrap_or_default();
    let name = package_name(options, &content_id, &short_version(info.version.as_deref()))?;
    Ok(Resolved { root, backup_id, info, target_sdk, destination: output.join(name) })
}

/// Everything shown before a build, including why it cannot start. `signer` is the
/// library helper, which fake-signs raw executables for engines that cannot.
pub fn preflight(
    dirs: &GameDirs,
    source_path: &Path,
    options: &Options,
    engine: &Result<Engine>,
    signer: &Result<Engine>,
    ctx: &Ctx,
) -> Result<Preflight> {
    let mut problems = Vec::new();
    let resolved = resolve(dirs, source_path, options, ctx, &mut problems)?;
    let info = &resolved.info;
    let mut warnings = Vec::new();
    if !info.has_eboot {
        problems.push("eboot.bin is missing".into());
    }
    if !info.has_param_json {
        problems.push("sce_sys/param.json is missing".into());
    }
    if !info.content_id.as_deref().is_some_and(scanner::is_content_id) {
        problems.push("param.json has no valid 36-character content ID".into());
    }
    let passcode = options.passcode();
    if passcode.len() != 32 || !passcode.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        problems.push("the passcode must be 32 letters, digits, '-' or '_'".into());
    }
    for module in info.executables.iter().filter(|m| m.kind == Kind::ProtectedSelf) {
        problems.push(format!("{} is encrypted, compressed or unreadable and cannot be packaged", module.path));
    }
    match engine {
        Err(error) => problems.push(format!("{error:#}")),
        Ok(engine) if engine.kind == EngineKind::FpkgCli => {
            let raw = info.executables.iter().filter(|m| m.kind == Kind::Elf).count();
            if let (true, Err(error)) = (raw > 0, signer) {
                problems
                    .push(format!("{raw} raw executable(s) need fake signing, which fpkg-cli cannot do: {error:#}"));
            }
        }
        Ok(_) => {}
    }
    if let Err(error) = fsutil::ensure_space(&resolved.destination, info.size.saturating_mul(3)) {
        problems.push(format!("{error:#}"));
    }
    let exists = resolved.destination.exists();
    if exists && !options.overwrite {
        problems.push("a package with this name already exists; confirm overwrite or change the name".into());
    }
    if options.source == Source::Working && resolved.target_sdk.is_none() {
        warnings.push("the working copy has not been backported".into());
    }
    warnings.push("a verified package is not proof that a console will install or run it".into());
    match engine.as_ref().map(|e| e.kind) {
        Ok(EngineKind::Library) => warnings.push(ENGINE_LIMITATION.into()),
        Ok(EngineKind::FpkgCli) => warnings.push(FPKG_CLI_NOTE.into()),
        Err(_) => {}
    }
    Ok(Preflight {
        title: info.title.clone(),
        title_id: info.title_id.clone().unwrap_or_default(),
        content_id: info.content_id.clone().unwrap_or_default(),
        version: info.version.clone().unwrap_or_default(),
        source: resolved.root.to_string_lossy().into_owned(),
        sdk_major: info.sdk_major,
        target_sdk: resolved.target_sdk,
        engine: engine.as_ref().ok().map(|e| e.path.to_string_lossy().into_owned()),
        engine_kind: engine.as_ref().ok().map(|e| e.kind),
        output_path: resolved.destination.to_string_lossy().into_owned(),
        output_exists: exists,
        size: info.size,
        problems,
        warnings,
    })
}

pub fn build(
    dirs: &GameDirs,
    source_path: &Path,
    options: &Options,
    engine: &Engine,
    signer: &Result<Engine>,
    job_id: &str,
    ctx: &Ctx,
) -> Result<Report> {
    let found: Result<Engine> = Ok(engine.clone());
    let check = preflight(dirs, source_path, options, &found, signer, ctx)?;
    if !check.problems.is_empty() {
        bail!(check.problems.join("; "));
    }
    if options.source == Source::Original {
        let id = backup::latest_verified(dirs, source_path).ok_or_else(|| anyhow!("no verified backup"))?;
        backup::require_verified(dirs, &id, ctx)?;
    }
    let mut problems = Vec::new();
    let resolved = resolve(dirs, source_path, options, ctx, &mut problems)?;
    let output = resolved.destination.parent().ok_or_else(|| anyhow!("bad output path"))?.to_path_buf();
    fs::create_dir_all(&output)?;
    let staging = output.join(format!(".staging-{job_id}"));
    let temporary = output.join(format!(".build-{job_id}"));
    let unpacked = output.join(format!(".verify-{job_id}"));

    // The library helper signs for itself.
    let signer = if engine.kind == EngineKind::Library { Some(engine) } else { signer.as_ref().ok() };
    let result = run(&resolved, options, engine, signer, job_id, ctx, [&staging, &temporary, &unpacked]);

    // Staging and the unpacked tree are ours; a failed package is kept for inspection.
    for folder in [&staging, &unpacked] {
        if let Err(error) = fsutil::remove_own_dir(folder) {
            ctx.log(format!("Could not remove {}: {error:#}", folder.display()));
        }
    }
    match result {
        Ok(report) => {
            fsutil::remove_own_dir(&temporary)?;
            Ok(report)
        }
        Err(error) => {
            if temporary.exists() {
                let kept = output.join(format!("failed-{job_id}"));
                if fs::rename(&temporary, &kept).is_ok() {
                    ctx.log(format!("Unverified output kept at {}", kept.display()));
                }
            }
            Err(error)
        }
    }
}

fn run(
    resolved: &Resolved,
    options: &Options,
    engine: &Engine,
    signer: Option<&Engine>,
    job_id: &str,
    ctx: &Ctx,
    [staging, temporary, unpacked]: [&PathBuf; 3],
) -> Result<Report> {
    let info = &resolved.info;
    let content_id = info.content_id.clone().unwrap_or_default();
    let passcode = options.passcode();
    let engine_info = engine.info(ctx)?;
    let mut warnings = Vec::new();

    ctx.log("Copying files to a staging folder");
    fsutil::remove_own_dir(staging)?;
    let tree = fsutil::copy_tree(&resolved.root, staging, ctx, |p| !excluded(p))?;

    let mut raw = Vec::new();
    for file in tree.files.iter().filter(|f| !excluded(&f.path)) {
        let lower = file.path.to_ascii_lowercase();
        let module = lower.rsplit('/').next() == Some("eboot.bin")
            || [".elf", ".prx", ".sprx"].iter().any(|e| lower.ends_with(e));
        if module && elf::inspect(&fs::read(fsutil::safe_join(staging, &file.path)?)?).kind == Kind::Elf {
            raw.push(file.path.clone());
        }
    }
    if !raw.is_empty() {
        ctx.log(format!("Fake-signing {} raw module(s) in staging", raw.len()));
        let signer = signer.ok_or_else(|| anyhow!("raw executables need the library helper for fake signing"))?;
        backport::fake_sign(staging, &raw, signer, ctx)?;
    }

    ctx.log("Building the package");
    fs::create_dir_all(temporary)?;
    let built = engine.build(
        &BuildInput {
            source: staging,
            work: temporary,
            content_id: &content_id,
            passcode: &passcode,
            title: &info.title,
            title_id: info.title_id.as_deref(),
            version: &short_version(info.version.as_deref()),
        },
        ctx,
    )?;
    let package = built.package;
    if !package.is_file() || !fsutil::resolve(&package).starts_with(fsutil::resolve(temporary)) {
        bail!("the engine did not produce a package in the build folder");
    }
    warnings.extend(built.warnings);

    ctx.log("Verifying: structure checks and full unpack");
    let checks = engine.verify(&package, &passcode, Some(unpacked), Some(&content_id), ctx)?;

    ctx.log("Comparing unpacked files with the staged files");
    let comparison = compare_unpacked(staging, unpacked, engine, ctx)?;
    if !comparison.mismatched.is_empty() {
        let shown: Vec<&String> = comparison.mismatched.iter().take(10).collect();
        bail!("verification failed for {} file(s): {shown:?}", comparison.mismatched.len());
    }
    if comparison.compared == 0 {
        bail!("verification compared no files");
    }
    warnings.extend(comparison.notes);
    let (compared, not_verified) = (comparison.compared, comparison.not_content_verified);

    ctx.log("Hashing the package");
    let sha256 = fsutil::sha256_file(&package, ctx)?;
    let size = fs::metadata(&package)?.len();
    publish(&package, &resolved.destination, options.overwrite)?;

    let report = Report {
        schema_version: 1,
        app_version: crate::APP_VERSION.into(),
        job_id: job_id.into(),
        title_id: info.title_id.clone().unwrap_or_default(),
        title: info.title.clone(),
        content_id,
        version: info.version.clone().unwrap_or_default(),
        source: options.source,
        source_path: if options.source == Source::Dump {
            resolved.root.to_string_lossy().into_owned()
        } else {
            String::new()
        },
        backup_id: resolved.backup_id.clone(),
        target_sdk: resolved.target_sdk,
        package_path: resolved.destination.to_string_lossy().into_owned(),
        size,
        sha256,
        engine: engine_info,
        checks,
        files_compared: compared,
        not_content_verified: not_verified,
        warnings,
        built_at: fsutil::now(),
        status: "verified".into(),
        console_tested: false,
    };
    fsutil::write_json(&report_path(&resolved.destination), &report)?;
    ctx.log(format!("Package verified: {}", resolved.destination.display()));
    Ok(report)
}

#[derive(Debug, Default)]
pub struct Comparison {
    /// Files proven present with the expected content.
    pub compared: usize,
    pub not_content_verified: Vec<String>,
    /// Differences the engine is known to make, spelled out for the report.
    pub notes: Vec<String>,
    /// Anything unexplained. Non-empty means the package is not verified.
    pub mismatched: Vec<String>,
}

/// Compares an unpacked package with the files that went into it.
pub fn compare_unpacked(staging: &Path, unpacked: &Path, engine: &Engine, ctx: &Ctx) -> Result<Comparison> {
    let mut result = Comparison::default();
    let mut upgraded = Vec::new();
    let mut zeroed = Vec::new();
    let mut padded = Vec::new();
    let staged = fsutil::walk(staging)?;
    for (done, file) in staged.files.iter().filter(|f| !excluded(&f.path)).enumerate() {
        ctx.check()?;
        ctx.progress(done as u64, staged.files.len() as u64, &file.path);
        let expected = fsutil::safe_join(staging, &file.path)?;
        let extracted = fsutil::safe_join(unpacked, &file.path)?;
        if !extracted.is_file() {
            if file.path.starts_with("sce_sys/") {
                result.not_content_verified.push(file.path.clone());
            } else if engine.leaves_out(&file.path) {
                result.notes.push(format!("{} was left out of the package by the engine", file.path));
            } else {
                result.mismatched.push(format!("{} is missing from the package", file.path));
            }
            continue;
        }
        if fsutil::sha256_file(&extracted, ctx)? == fsutil::sha256_file(&expected, ctx)? {
            result.compared += 1;
        } else if engine.upgrades_self_headers() && same_but_self_header(&expected, &extracted, ctx)? {
            upgraded.push(file.path.clone());
            result.compared += 1;
        } else if engine.rewrites_metadata() && file.path.starts_with("sce_sys/") {
            result.notes.push(format!("{} was rewritten by the engine", file.path));
            result.not_content_verified.push(file.path.clone());
        } else if engine.upgrades_self_headers() && same_but_zeroed_solid_blocks(&expected, &extracted, ctx)? {
            zeroed.push(file.path.clone());
            result.compared += 1;
        } else if engine.upgrades_self_headers() && same_but_trailer_padding(&expected, &extracted, ctx)? {
            padded.push(file.path.clone());
            result.compared += 1;
        } else {
            result.mismatched.push(format!("{} differs", file.path));
        }
    }
    if !upgraded.is_empty() {
        result.notes.push(format!(
            "the engine changed the 4-byte SELF header to the current form on {} (all other bytes match)",
            upgraded.join(", ")
        ));
    }
    if !padded.is_empty() {
        result.notes.push(format!(
            "the engine inserted {TRAILER_PADDING} zero bytes into the trailing module list of {} (every byte before and after matches)",
            padded.join(", ")
        ));
    }
    if !zeroed.is_empty() {
        result.notes.push(format!(
            "the engine's unpacker returned zeros for solid non-zero 256 KiB blocks in {} (the package stores the correct byte; every other byte matches)",
            zeroed.join(", ")
        ));
    }
    Ok(result)
}

/// Same length, older header replaced by the current one, every later byte equal.
fn same_but_self_header(before: &Path, after: &Path, ctx: &Ctx) -> Result<bool> {
    let (mut a, mut b) = (fs::File::open(before)?, fs::File::open(after)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = ([0u8; 4], [0u8; 4]);
    if a.read_exact(&mut left).is_err() || b.read_exact(&mut right).is_err() || !elf::is_header_upgrade(&left, &right) {
        return Ok(false);
    }
    let (mut left, mut right) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        ctx.check()?;
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(true);
        }
        if b.read_exact(&mut right[..n]).is_err() || left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

/// Bytes fpkg-cli inserts into the trailing module list of some SELF files.
const TRAILER_PADDING: usize = 8;
/// How close to the end of the file the insertion must be.
const TRAILER_WINDOW: u64 = 64 * 1024;

/// fpkg-cli rewrites the trailing module list of some SELF files: it inserts
/// eight zero bytes at one point and shifts the rest unchanged. The older
/// header magic may also be upgraded. Anything else is a real difference.
fn same_but_trailer_padding(before: &Path, after: &Path, ctx: &Ctx) -> Result<bool> {
    let (mut a, mut b) = (fs::File::open(before)?, fs::File::open(after)?);
    let (len_a, len_b) = (a.metadata()?.len(), b.metadata()?.len());
    if len_b != len_a + TRAILER_PADDING as u64 {
        return Ok(false);
    }
    const BLOCK: usize = 1 << 20;
    let (mut left, mut right) = (vec![0u8; BLOCK], vec![0u8; BLOCK]);
    let mut offset = 0u64;
    let mut first = true;
    // Find the first byte that differs, allowing only the header upgrade.
    let split = loop {
        ctx.check()?;
        let n = read_block(&mut a, &mut left)?;
        if n == 0 {
            return Ok(false);
        }
        if read_block(&mut b, &mut right[..n])? != n {
            return Ok(false);
        }
        if first {
            first = false;
            if !elf::is_self(&left[..n]) || !elf::is_self(&right[..n]) {
                return Ok(false);
            }
            if left[..4] != right[..4] {
                if !elf::is_header_upgrade(&left[..4], &right[..4]) {
                    return Ok(false);
                }
                right[..4].copy_from_slice(&left[..4]);
            }
        }
        if let Some(at) = left[..n].iter().zip(&right[..n]).position(|(x, y)| x != y) {
            break offset + at as u64;
        }
        offset += n as u64;
    };
    if len_a - split > TRAILER_WINDOW {
        return Ok(false);
    }
    // From the split: eight zeros in `after`, then the rest of `before` unchanged.
    use std::io::{Seek, SeekFrom};
    a.seek(SeekFrom::Start(split))?;
    b.seek(SeekFrom::Start(split))?;
    let (mut tail_a, mut tail_b) = (Vec::new(), Vec::new());
    a.read_to_end(&mut tail_a)?;
    b.read_to_end(&mut tail_b)?;
    Ok(tail_b.len() == tail_a.len() + TRAILER_PADDING
        && tail_b[..TRAILER_PADDING].iter().all(|&x| x == 0)
        && tail_b[TRAILER_PADDING..] == tail_a[..])
}

/// Reads `buffer.len()` bytes unless the file ends first.
fn read_block(file: &mut fs::File, buffer: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(filled)
}

/// The engine's unpacker returns zeros for a 256 KiB block that should be one
/// repeated non-zero byte (a known fpkg-cli extractor bug; the package itself
/// stores the byte). Every other byte matches.
fn same_but_zeroed_solid_blocks(before: &Path, after: &Path, ctx: &Ctx) -> Result<bool> {
    const BLOCK: usize = 256 * 1024;
    let (mut a, mut b) = (fs::File::open(before)?, fs::File::open(after)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = (vec![0u8; BLOCK], vec![0u8; BLOCK]);
    loop {
        ctx.check()?;
        let n = read_block(&mut a, &mut left)?;
        if n != read_block(&mut b, &mut right)? {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
        let (want, got) = (&left[..n], &right[..n]);
        if want == got {
            continue;
        }
        let fill = want[0];
        if fill == 0 || got.iter().any(|&byte| byte != 0) || want.iter().any(|&byte| byte != fill) {
            return Ok(false);
        }
    }
}

pub fn report_path(package: &Path) -> PathBuf {
    let mut name = package.as_os_str().to_owned();
    name.push(".json");
    PathBuf::from(name)
}

/// Moves the verified package into place without ever replacing a file unasked.
fn publish(from: &Path, to: &Path, overwrite: bool) -> Result<()> {
    if !overwrite {
        // A hard link fails if the destination exists, closing the check/rename race.
        match fs::hard_link(from, to) {
            Ok(()) => {
                fs::remove_file(from)?;
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                bail!("{} appeared during the build; it was not replaced", to.display())
            }
            // File systems without hard links (exFAT) fall through.
            Err(_) if to.exists() => bail!("{} already exists", to.display()),
            Err(_) => {}
        }
    }
    fs::rename(from, to)?;
    Ok(())
}

/// Re-checks an existing package: hash and the engine's structure checks.
pub fn verify_existing(
    package: &Path,
    passcode: &str,
    expected_sha256: &str,
    engine: Result<Engine>,
    ctx: &Ctx,
) -> Result<Value> {
    ctx.log(format!("Hashing {}", package.display()));
    let sha256 = fsutil::sha256_file(package, ctx)?;
    if !expected_sha256.is_empty() && sha256 != expected_sha256 {
        bail!("the package changed since it was built (SHA-256 {sha256})");
    }
    let engine = engine?;
    let checks = engine.verify(package, passcode, None, None, ctx)?;
    Ok(json!({ "sha256": sha256, "checks": checks }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_names() {
        assert_eq!(short_version(Some("01.002.000")), "01.02");
        assert_eq!(short_version(Some("01.00")), "01.00");
        assert_eq!(short_version(Some("x")), "01.00");
        let mut options = Options::default();
        assert_eq!(package_name(&options, "CID", "01.02").unwrap(), "CID-A0102-V0102.pkg");
        options.file_name = Some("mine".into());
        assert_eq!(package_name(&options, "CID", "01.02").unwrap(), "mine.pkg");
        options.file_name = Some("../mine".into());
        assert!(package_name(&options, "CID", "01.02").is_err());
    }

    #[test]
    fn publish_refuses_to_replace() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        assert!(publish(&from, &to, false).is_err());
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        publish(&from, &to, true).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
    }

    #[test]
    fn module_backups_stay_out_of_the_package() {
        assert!(excluded("sce_module/libc.prx.esbak"));
        assert!(excluded("eboot.bin.bak"));
        assert!(!excluded("sce_module/libc.prx"));
    }

    #[test]
    fn eight_zero_bytes_in_the_trailing_module_list_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let (want, got) = (dir.path().join("want"), dir.path().join("got"));
        let ctx = Ctx::silent();
        // An old-header SELF with a body and a trailing module list.
        let mut source = vec![0x4F, 0x15, 0x3D, 0x1D];
        source.extend((0..5000u32).map(|n| (n * 13 + 1) as u8));
        source.extend_from_slice(&[0, 0, 0, 0]);
        let split = source.len();
        source.extend_from_slice(b"\x16\x00\x08libc:\x02\x00\x00\x09");
        let mut output = source.clone();
        output[..4].copy_from_slice(&[0x54, 0x14, 0xF5, 0xEE]);
        output.splice(split..split, [0u8; 8]);
        fs::write(&want, &source).unwrap();
        fs::write(&got, &output).unwrap();
        assert!(same_but_trailer_padding(&want, &got, &ctx).unwrap());

        // Non-zero inserted bytes are a real difference.
        let mut bad = output.clone();
        bad[split + 3] = 1;
        fs::write(&got, &bad).unwrap();
        assert!(!same_but_trailer_padding(&want, &got, &ctx).unwrap());
        // So is a changed byte after the insertion.
        let mut bad = output.clone();
        *bad.last_mut().unwrap() ^= 1;
        fs::write(&got, &bad).unwrap();
        assert!(!same_but_trailer_padding(&want, &got, &ctx).unwrap());
        // And a changed byte in the body before it.
        let mut bad = output.clone();
        bad[100] ^= 1;
        fs::write(&got, &bad).unwrap();
        assert!(!same_but_trailer_padding(&want, &got, &ctx).unwrap());
        // Files that are not SELF files are never excused.
        let mut plain = source.clone();
        plain[..4].copy_from_slice(b"DATA");
        let mut plain_out = plain.clone();
        plain_out.splice(split..split, [0u8; 8]);
        fs::write(&want, &plain).unwrap();
        fs::write(&got, &plain_out).unwrap();
        assert!(!same_but_trailer_padding(&want, &got, &ctx).unwrap());
    }

    #[test]
    fn solid_non_zero_blocks_read_back_as_zeros() {
        const BLOCK: usize = 256 * 1024;
        let dir = tempfile::tempdir().unwrap();
        let (want, got) = (dir.path().join("want"), dir.path().join("got"));
        let tail: Vec<u8> = (0..1500u32).map(|n| (n * 7 + 3) as u8).collect();
        let mut wanted = vec![0xFFu8; BLOCK];
        wanted.extend_from_slice(&tail);
        let mut gotten = vec![0u8; BLOCK];
        gotten.extend_from_slice(&tail);
        fs::write(&want, &wanted).unwrap();
        fs::write(&got, &gotten).unwrap();
        let ctx = Ctx::silent();
        assert!(same_but_zeroed_solid_blocks(&want, &got, &ctx).unwrap());
        // A real difference after the zeroed block is not excused.
        let mut broken = gotten.clone();
        broken[BLOCK + 10] ^= 1;
        fs::write(&got, &broken).unwrap();
        assert!(!same_but_zeroed_solid_blocks(&want, &got, &ctx).unwrap());
        // A mixed block in the source is not a solid fill.
        let mut mixed = wanted.clone();
        mixed[5] = 0x00;
        fs::write(&want, &mixed).unwrap();
        fs::write(&got, &gotten).unwrap();
        assert!(!same_but_zeroed_solid_blocks(&want, &got, &ctx).unwrap());
    }
}
