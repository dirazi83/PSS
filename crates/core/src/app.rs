//! Application service: settings, library, and the job queue. Every operation that
//! changes files runs here as a job, one at a time per game.

use crate::backup::{self, GameDirs, Place};
use crate::db::{Db, Game, Job, LogEntry};
use crate::engine::{Engine, EngineKind};
use crate::fsutil::{self, Ctx, Event};
use crate::scanner::GameInfo;
use crate::workspace::{self, Restore};
use crate::{backport, cleanup, package, scanner};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Game folders read at the same time while scanning.
const SCAN_THREADS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Keep each game's work in `<game>/_PS5PKG` instead of the library folder.
    pub work_in_game_folder: bool,
    pub library_dir: String,
    pub parallel_jobs: usize,
    /// Make a new backup before every backport instead of reusing a verified one.
    pub new_backup_each_backport: bool,
    /// The library helper (`ps5pkg-engine.dll`); found automatically when empty.
    pub engine_path: String,
    /// Used by builds that do not name an engine.
    pub packaging_engine: EngineKind,
    pub fpkg_cli_path: String,
    pub scan_depth: usize,
}

impl Default for Settings {
    fn default() -> Self {
        let home =
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        Settings {
            work_in_game_folder: true,
            library_dir: home.join("PS5-Backport").to_string_lossy().into_owned(),
            parallel_jobs: 1,
            new_backup_each_backport: false,
            engine_path: String::new(),
            // The library helper cannot yet verify what it builds, so it is not the default.
            packaging_engine: EngineKind::FpkgCli,
            fpkg_cli_path: String::new(),
            scan_depth: scanner::DEFAULT_DEPTH,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Spec {
    Backup,
    VerifyBackup {
        backup_id: String,
    },
    DiscardPartial {
        name: String,
    },
    CreateWorking {
        backup_id: Option<String>,
    },
    ResetWorking {
        backup_id: String,
    },
    Backport {
        options: backport::Options,
    },
    /// Backport, then package the result. Nothing is built if the backport fails.
    BackportAndBuild {
        target_sdk: u8,
    },
    Overlay {
        folder: String,
    },
    Snapshot {
        label: String,
    },
    Restore {
        restore: Restore,
    },
    Recover,
    ExportOriginal {
        backup_id: String,
        destination: String,
    },
    Build {
        options: package::Options,
    },
    VerifyPackage {
        package_id: i64,
        passcode: String,
    },
    /// Delete the game dump and its work files, keeping the packages.
    Cleanup,
}

impl Spec {
    pub fn kind(&self) -> &'static str {
        match self {
            Spec::Backup => "backup",
            Spec::VerifyBackup { .. } => "verify_backup",
            Spec::DiscardPartial { .. } => "discard_partial",
            Spec::CreateWorking { .. } => "create_working",
            Spec::ResetWorking { .. } => "reset_working",
            Spec::Backport { .. } => "backport",
            Spec::BackportAndBuild { .. } => "backport_and_build",
            Spec::Overlay { .. } => "overlay",
            Spec::Snapshot { .. } => "snapshot",
            Spec::Restore { .. } => "restore",
            Spec::Recover => "recover",
            Spec::ExportOriginal { .. } => "export_original",
            Spec::Build { .. } => "build",
            Spec::VerifyPackage { .. } => "verify_package",
            Spec::Cleanup => "cleanup",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GameStatus {
    pub backup: &'static str,
    pub backport: &'static str,
    pub target_sdk: Option<u8>,
    pub package: &'static str,
    pub needs_recovery: bool,
    /// The game folder is gone, or its drive is not connected.
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryGame {
    #[serde(flatten)]
    pub game: Game,
    pub status: GameStatus,
}

#[derive(Debug, Default, Serialize)]
pub struct AddResult {
    pub added: Vec<i64>,
    pub errors: Vec<String>,
}

#[derive(Default)]
struct Queue {
    paused: bool,
    busy: HashSet<String>,
    running: HashMap<i64, Arc<AtomicBool>>,
}

/// `(event name, payload)` towards the UI.
pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub struct App {
    pub db: Db,
    pub data_dir: PathBuf,
    settings: Mutex<Settings>,
    queue: Mutex<Queue>,
    emit: Emit,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ID alone is not enough: SQLite gives a removed game's ID to the next one added.
fn belongs(package: &crate::db::Package, game: &Game) -> bool {
    package.game_id == game.id && package.key == game.key
}

impl App {
    pub fn open(data_dir: &Path, emit: Emit) -> Result<Arc<App>> {
        fs::create_dir_all(data_dir)?;
        let db = Db::open(&data_dir.join("ps5pkg.db"))?;
        let settings = match db.setting("settings")? {
            Some(text) => serde_json::from_str(&text).context("stored settings are unreadable")?,
            None => Settings::default(),
        };
        let now = fsutil::now();
        // Jobs that were mid-flight when the process stopped.
        for job in db.jobs(1000)?.iter().filter(|j| j.status == "running") {
            db.log(&LogEntry {
                timestamp: now.clone(),
                title_id: job.key.clone(),
                operation_id: format!("job-{}", job.id),
                operation_type: job.kind.clone(),
                status: "interrupted".into(),
                message: "Interrupted: the application stopped while this job was running".into(),
                ..Default::default()
            })?;
        }
        db.interrupt_running(&now)?;
        // Queued jobs from an earlier session wait for the user to resume the queue.
        let paused = db.count_jobs("queued")? > 0;
        Ok(Arc::new(App {
            db,
            data_dir: data_dir.to_path_buf(),
            settings: Mutex::new(settings),
            queue: Mutex::new(Queue { paused, ..Default::default() }),
            emit,
        }))
    }

    /// A context that tells the window how far a scan has got.
    pub fn scan_ctx(&self) -> Ctx {
        let emit = self.emit.clone();
        Ctx::new(Default::default(), move |event| {
            if let Event::Progress { done, total, current } = event {
                emit("scan-progress", json!({ "done": done, "total": total, "current": current }));
            }
        })
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn save_settings(&self, mut settings: Settings) -> Result<()> {
        let library = PathBuf::from(settings.library_dir.trim());
        if !library.is_absolute() {
            bail!("the library folder must be a full path");
        }
        for game in self.db.games()? {
            if !settings.work_in_game_folder && fsutil::overlaps(&library, Path::new(&game.info.path)) {
                bail!("the library folder cannot contain, or sit inside, the game folder {}", game.info.path);
            }
        }
        let current = self.settings();
        let moved =
            settings.library_dir != current.library_dir || settings.work_in_game_folder != current.work_in_game_folder;
        if moved && !lock(&self.queue).running.is_empty() {
            bail!("wait for running jobs before changing where work is kept");
        }
        settings.parallel_jobs = settings.parallel_jobs.clamp(1, 4);
        settings.scan_depth = settings.scan_depth.clamp(1, 12);
        self.db.set_setting("settings", &serde_json::to_string(&settings)?)?;
        *lock(&self.settings) = settings;
        Ok(())
    }

    /// A packaging engine: the one asked for, else the one chosen in Settings.
    pub fn engine_for(&self, kind: Option<EngineKind>) -> Result<Engine> {
        let settings = self.settings();
        match kind.unwrap_or(settings.packaging_engine) {
            EngineKind::Library => Engine::locate(&settings.engine_path),
            EngineKind::FpkgCli => {
                Engine::fpkg_cli(&settings.fpkg_cli_path, crate::engine_install::installed(&self.data_dir))
            }
        }
    }

    /// The library helper, the only engine that fake-signs files.
    pub fn signer(&self) -> Result<Engine> {
        Engine::locate(&self.settings().engine_path)
    }

    /// The kind of engine that built a package, so the same one re-reads it.
    pub fn engine_of(&self, package: &crate::db::Package) -> Result<Engine> {
        let kind = serde_json::from_value(package.report["engine"]["kind"].clone()).unwrap_or(EngineKind::Library);
        self.engine_for(Some(kind))
    }

    pub fn place(&self) -> Place {
        let settings = self.settings();
        if settings.work_in_game_folder {
            Place::GameFolder
        } else {
            Place::Library(settings.library_dir.into())
        }
    }

    pub fn dirs(&self, game: &Game) -> GameDirs {
        self.place().dirs(&game.key, Path::new(&game.info.path))
    }

    /// Discovers games under `folder` with a quick scan: a full one lists every file, which
    /// takes minutes per game on a network share. "Rescan" does the full scan. Reads only.
    pub fn add_folder(&self, folder: &Path, ctx: &Ctx) -> Result<AddResult> {
        let settings = self.settings();
        let folder = fsutil::canonicalize(folder).with_context(|| format!("{}", folder.display()))?;
        // Only a central library can contain, or be mistaken for, game folders.
        let library = (!settings.work_in_game_folder).then(|| PathBuf::from(&settings.library_dir));
        if library.as_ref().is_some_and(|l| fsutil::resolve(&folder).starts_with(fsutil::resolve(l))) {
            bail!("that folder is inside the library; choose the original game folder");
        }
        if folder.components().any(|c| c.as_os_str() == fsutil::WORK_DIR) {
            bail!("that folder is a work folder; choose the original game folder");
        }
        let found = scanner::discover(&folder, settings.scan_depth);
        if found.is_empty() {
            bail!("no game folder found (looked for eboot.bin or sce_sys/param.json)");
        }
        let found: Vec<&PathBuf> =
            found.iter().filter(|p| !library.as_ref().is_some_and(|l| fsutil::overlaps(p, l))).collect();
        // A quick scan must not throw away what a full scan of the same version took minutes to read.
        let measured: HashMap<String, GameInfo> =
            self.db.games()?.into_iter().filter(|g| g.info.measured).map(|g| (g.info.path.clone(), g.info)).collect();
        // Folders on a network share are slow one at a time, so several are read at once.
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let outcomes = Mutex::new(Vec::new());
        thread::scope(|scope| {
            for _ in 0..SCAN_THREADS.min(found.len()) {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(path) = found.get(index) else { break };
                    if ctx.cancelled() {
                        break;
                    }
                    let outcome = scanner::analyze_quick(path, ctx)
                        .map(|info| match measured.get(&info.path) {
                            Some(old) if old.version == info.version && old.sdk_major == info.sdk_major => GameInfo {
                                measured: true,
                                size: old.size,
                                file_count: old.file_count,
                                executables: old.executables.clone(),
                                ..info
                            },
                            _ => info,
                        })
                        .and_then(|info| self.db.upsert_game(&backup::game_key(&info), &info, &fsutil::now()))
                        .map_err(|error| format!("{}: {error:#}", path.display()));
                    lock(&outcomes).push((index, outcome));
                    let finished = done.fetch_add(1, Ordering::SeqCst) + 1;
                    ctx.progress(finished as u64, found.len() as u64, &path.to_string_lossy());
                });
            }
        });
        ctx.check()?;
        let mut outcomes = outcomes.into_inner().unwrap_or_else(|e| e.into_inner());
        outcomes.sort_by_key(|(index, _)| *index);
        let mut result = AddResult::default();
        for (_, outcome) in outcomes {
            match outcome {
                Ok(id) => result.added.push(id),
                Err(error) => result.errors.push(error),
            }
        }
        Ok(result)
    }

    pub fn rescan(&self, game_id: i64, ctx: &Ctx) -> Result<Game> {
        let game = self.db.game(game_id)?;
        let info = scanner::analyze(Path::new(&game.info.path), ctx)?;
        self.db.upsert_game(&backup::game_key(&info), &info, &fsutil::now())?;
        self.db.game(game_id)
    }

    /// Status from manifests on disk. Does not re-hash anything.
    pub fn status(&self, game: &Game, packages: &[crate::db::Package]) -> GameStatus {
        let dirs = self.dirs(game);
        let source = Path::new(&game.info.path);
        let backup = if backup::latest_verified(&dirs, source).is_some() {
            "verified"
        } else if !backup::partials(&dirs).is_empty() {
            "interrupted"
        } else if !backup::list(&dirs).is_empty() {
            "unverified"
        } else {
            "none"
        };
        // A working copy belongs to the folder its backup was made from.
        let ws = workspace::open(&dirs)
            .ok()
            .filter(|w| backup::load(&dirs, &w.state.backup_id).is_ok_and(|m| Path::new(&m.source_path) == source));
        let mark = ws.as_ref().and_then(|w| w.state.backport.as_ref());
        GameStatus {
            backup,
            backport: match mark {
                Some(m) if m.partial => "partial",
                Some(_) => "backported",
                None => "none",
            },
            target_sdk: mark.map(|m| m.target_sdk),
            package: if packages.iter().any(|p| belongs(p, game) && p.exists) { "verified" } else { "none" },
            needs_recovery: backup == "interrupted" || ws.is_some_and(|w| w.unresolved().is_some()),
            missing: !source.is_dir(),
        }
    }

    pub fn library(&self) -> Result<Vec<LibraryGame>> {
        let packages = self.db.packages()?;
        Ok(self
            .db
            .games()?
            .into_iter()
            .map(|game| LibraryGame { status: self.status(&game, &packages), game })
            .collect())
    }

    /// Everything the UI shows about one game's library folder.
    pub fn workspace_view(&self, game_id: i64) -> Result<Value> {
        let game = self.db.game(game_id)?;
        let dirs = self.dirs(&game);
        let packages: Vec<_> = self.db.packages()?.into_iter().filter(|p| belongs(p, &game)).collect();
        let status = self.status(&game, &packages);
        let (working, working_error) = match workspace::exists(&dirs).then(|| workspace::open(&dirs)) {
            None => (Value::Null, None),
            Some(Err(error)) => (Value::Null, Some(format!("{error:#}"))),
            Some(Ok(ws)) => {
                let source_matches =
                    backup::load(&dirs, &ws.state.backup_id).is_ok_and(|m| m.source_path == game.info.path);
                let working = json!({
                    "backup_id": ws.state.backup_id,
                    "created_at": ws.state.created_at,
                    "operations": ws.state.operations,
                    "backport": ws.state.backport,
                    "unresolved": ws.unresolved(),
                    "source_matches": source_matches,
                    "path": ws.files(),
                });
                (working, None)
            }
        };
        let mut reports: Vec<Value> = fs::read_dir(dirs.backport())
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| {
                        let mut report: Value = fsutil::read_json(&e.path().join("backport-report.json")).ok()?;
                        report["folder"] = json!(e.path());
                        Some(report)
                    })
                    .collect()
            })
            .unwrap_or_default();
        reports.sort_by(|a, b| b["operation_id"].as_str().cmp(&a["operation_id"].as_str()));
        Ok(json!({
            "game": game,
            "status": status,
            "root": dirs.root,
            "backups": backup::list(&dirs),
            "partials": backup::partials(&dirs),
            "working": working,
            "working_error": working_error,
            "snapshots": workspace::snapshots(&dirs),
            "reports": reports,
            "packages": packages,
        }))
    }

    /// Packages of this game that were verified when built from this folder.
    fn packages_of(&self, game: &Game) -> Result<Vec<crate::db::Package>> {
        let dirs = self.dirs(game);
        Ok(self
            .db
            .packages()?
            .into_iter()
            .filter(|p| belongs(p, game) && p.exists && p.report["status"] == "verified")
            .filter(|p| {
                p.report["source_path"].as_str() == Some(game.info.path.as_str())
                    || p.report["backup_id"]
                        .as_str()
                        .is_some_and(|id| backup::load(&dirs, id).is_ok_and(|m| m.source_path == game.info.path))
            })
            .collect())
    }

    /// What deleting everything but the packages would do. Reads only.
    pub fn cleanup_plan(&self, game_id: i64, current_job: Option<i64>, ctx: &Ctx) -> Result<cleanup::Plan> {
        let game = self.db.game(game_id)?;
        let dirs = self.dirs(&game);
        let source = Path::new(&game.info.path);
        let packages = self.packages_of(&game)?;
        let paths: Vec<PathBuf> = packages.iter().map(|p| PathBuf::from(&p.path)).collect();
        let mut plan = cleanup::plan(source, &dirs.root, &paths, ctx)?;
        if packages.is_empty() {
            plan.problems.push("there is no verified package built from this folder".into());
        }
        let busy = self.db.jobs(1000)?.iter().any(|j| {
            j.game_id == game_id && Some(j.id) != current_job && matches!(j.status.as_str(), "queued" | "running")
        });
        if busy {
            plan.problems.push("other jobs for this game are queued or running".into());
        }
        let in_library = matches!(self.place(), Place::Library(_));
        for other in self.db.games()?.iter().filter(|g| g.id != game_id) {
            if fsutil::overlaps(Path::new(&other.info.path), source) {
                plan.problems.push(format!("another game in the library shares this folder: {}", other.info.path));
            } else if in_library && other.key == game.key {
                plan.problems.push(format!("{} also uses the work folder of {}", other.info.path, other.key));
            }
        }
        // Nothing this application or its tools need may be inside the folder.
        let settings = self.settings();
        let mut needed = vec![self.data_dir.clone()];
        needed.extend(std::env::current_exe().ok());
        needed.extend(
            [settings.fpkg_cli_path, settings.engine_path].into_iter().filter(|p| !p.is_empty()).map(PathBuf::from),
        );
        if in_library {
            needed.push(settings.library_dir.into());
        }
        for path in needed {
            if fsutil::resolve(&path).starts_with(fsutil::resolve(source)) {
                plan.problems.push(format!("{} is inside the game folder", path.display()));
            }
        }
        Ok(plan)
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.queue).paused
    }

    pub fn set_paused(self: &Arc<Self>, paused: bool) {
        lock(&self.queue).paused = paused;
        (self.emit)("queue-changed", Value::Null);
        self.pump();
    }

    pub fn enqueue(self: &Arc<Self>, game_id: i64, spec: Spec) -> Result<i64> {
        let game = self.db.game(game_id)?;
        // Passcodes are needed to run the job; diagnostics redact them.
        let id = self.db.add_job(game.id, &game.key, spec.kind(), &serde_json::to_value(&spec)?, &fsutil::now())?;
        (self.emit)("queue-changed", Value::Null);
        self.pump();
        Ok(id)
    }

    pub fn cancel(self: &Arc<Self>, job_id: i64) -> Result<()> {
        if !self.db.cancel_queued(job_id, &fsutil::now())? {
            match lock(&self.queue).running.get(&job_id) {
                Some(flag) => flag.store(true, Ordering::SeqCst),
                None => bail!("that job is not queued or running"),
            }
        }
        (self.emit)("queue-changed", Value::Null);
        Ok(())
    }

    /// Cancels every queued job and asks every running one to stop.
    pub fn cancel_all(self: &Arc<Self>) -> Result<usize> {
        let now = fsutil::now();
        let mut count = 0;
        for job in self.db.queued()? {
            count += usize::from(self.db.cancel_queued(job.id, &now)?);
        }
        for flag in lock(&self.queue).running.values() {
            flag.store(true, Ordering::SeqCst);
            count += 1;
        }
        (self.emit)("queue-changed", Value::Null);
        Ok(count)
    }

    pub fn retry(self: &Arc<Self>, job_id: i64) -> Result<i64> {
        let job = self.db.job(job_id)?;
        if !matches!(job.status.as_str(), "failed" | "cancelled" | "interrupted") {
            bail!("only failed, cancelled or interrupted jobs can be retried");
        }
        self.enqueue(job.game_id, serde_json::from_value(job.spec)?)
    }

    /// Starts queued jobs while there is capacity. Jobs for a busy game wait.
    fn pump(self: &Arc<Self>) {
        loop {
            let limit = self.settings().parallel_jobs;
            let next = {
                let mut queue = lock(&self.queue);
                if queue.paused || queue.running.len() >= limit {
                    return;
                }
                let Ok(jobs) = self.db.queued() else { return };
                let Some(job) = jobs.into_iter().find(|j| !queue.busy.contains(&j.key)) else { return };
                if self.db.start_job(job.id, &fsutil::now()).is_err() {
                    return;
                }
                let cancel = Arc::new(AtomicBool::new(false));
                queue.busy.insert(job.key.clone());
                queue.running.insert(job.id, cancel.clone());
                (job, cancel)
            };
            let app = self.clone();
            thread::spawn(move || {
                let (job, cancel) = next;
                app.run_job(&job, cancel);
                {
                    let mut queue = lock(&app.queue);
                    queue.busy.remove(&job.key);
                    queue.running.remove(&job.id);
                }
                (app.emit)("queue-changed", Value::Null);
                app.pump();
            });
        }
    }

    fn run_job(self: &Arc<Self>, job: &Job, cancel: Arc<AtomicBool>) {
        let game = self.db.game(job.game_id);
        let dirs = game.as_ref().ok().map(|g| self.dirs(g));
        let source = game.as_ref().map(|g| g.info.path.clone()).unwrap_or_default();
        let destination = dirs.as_ref().map(|d| d.root.to_string_lossy().into_owned()).unwrap_or_default();
        let record = {
            let app = self.clone();
            let (key, id, kind) = (job.key.clone(), job.id, job.kind.clone());
            // No log file when the game folder is away: nothing must be created in its place.
            // A cleanup must not write into the folder it empties.
            let log_file = dirs
                .as_ref()
                .filter(|_| job.kind != "cleanup")
                .filter(|_| Path::new(&source).is_dir() || matches!(self.place(), Place::Library(_)))
                .map(|d| d.logs().join("operations.log"));
            Arc::new(move |status: &str, message: &str| {
                let entry = LogEntry {
                    timestamp: fsutil::now(),
                    title_id: key.clone(),
                    operation_id: format!("job-{id}"),
                    operation_type: kind.clone(),
                    source: source.clone(),
                    destination: destination.clone(),
                    status: status.into(),
                    message: message.into(),
                };
                if let Err(error) = app.db.log(&entry) {
                    tracing::error!("could not store log entry: {error:#}");
                }
                if let (Some(log_file), Ok(line)) = (&log_file, serde_json::to_string(&entry)) {
                    let written = log_file
                        .parent()
                        .map_or(Ok(()), fs::create_dir_all)
                        .and_then(|()| OpenOptions::new().create(true).append(true).open(log_file))
                        .and_then(|mut f| writeln!(f, "{line}"));
                    if let Err(error) = written {
                        tracing::warn!("could not write {}: {error}", log_file.display());
                    }
                }
                tracing::info!(job = id, title = %key, status, "{message}");
                (app.emit)("log", serde_json::to_value(&entry).unwrap_or_default());
            })
        };
        let ctx = {
            let (record, app, id) = (record.clone(), self.clone(), job.id);
            let last = Mutex::new(Instant::now() - Duration::from_secs(1));
            Ctx::new(cancel.clone(), move |event| match event {
                Event::Log(message) => record("running", &message),
                Event::Progress { done, total, current } => {
                    let mut last = lock(&last);
                    if last.elapsed() >= Duration::from_millis(150) || done >= total {
                        *last = Instant::now();
                        (app.emit)(
                            "progress",
                            json!({ "job_id": id, "done": done, "total": total, "current": current }),
                        );
                    }
                }
            })
        };
        (self.emit)("queue-changed", Value::Null);
        record("started", &format!("{} started", job.kind));

        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let game = game?;
            let spec: Spec = serde_json::from_value(job.spec.clone())?;
            let dirs = self.dirs(&game);
            let _lock = lock_game(&dirs, Path::new(&game.info.path))?;
            self.execute(&game, &dirs, spec, job.id, &ctx)
        }))
        .unwrap_or_else(|_| Err(anyhow!("internal error: the job crashed")));

        if let (Ok(_), "cleanup", Some(dirs)) = (&outcome, job.kind.as_str(), &dirs) {
            // Possible only now that the lock is released.
            let _ = fs::remove_file(dirs.root.join(".lock"));
            let _ = fs::remove_dir(&dirs.root);
        }
        let (status, result, error) = match outcome {
            Ok(value) => ("completed", Some(value), None),
            Err(error) if cancel.load(Ordering::SeqCst) => ("cancelled", None, Some(format!("{error:#}"))),
            Err(error) => ("failed", None, Some(format!("{error:#}"))),
        };
        record(status, error.as_deref().unwrap_or("finished"));
        if let Err(db_error) = self.db.finish_job(job.id, status, result.as_ref(), error.as_deref(), &fsutil::now()) {
            tracing::error!("could not record job result: {db_error:#}");
        }
    }

    fn execute(&self, game: &Game, dirs: &GameDirs, spec: Spec, job_id: i64, ctx: &Ctx) -> Result<Value> {
        let settings = self.settings();
        let place = self.place();
        let source = PathBuf::from(&game.info.path);
        // Operations on the working copy must match the game it was made from.
        let open = || -> Result<workspace::Workspace> {
            let ws = workspace::open(dirs)?;
            let manifest = backup::load(dirs, &ws.state.backup_id)?;
            let same_folder = Path::new(&manifest.source_path) == source;
            // A folder moved or remounted elsewhere is still the same game when
            // the title id matches; the absolute path alone would refuse it.
            let same_game =
                !manifest.title_id.is_empty() && game.info.title_id.as_deref() == Some(manifest.title_id.as_str());
            if !same_folder && !same_game {
                bail!(
                    "the working copy for {} was made from {}, not {}; reset it from a backup of this folder first",
                    dirs.key,
                    manifest.source_path,
                    source.display()
                );
            }
            Ok(ws)
        };
        let ensure_backup = |force_new: bool| -> Result<String> {
            match backup::latest_verified(dirs, &source).filter(|_| !force_new) {
                Some(id) => Ok(id),
                None => Ok(backup::create_in(&place, &source, ctx)?.1.backup_id),
            }
        };
        // The working copy, backed up and verified, ready to be backported.
        let prepare = || -> Result<workspace::Workspace> {
            let backup_id = ensure_backup(settings.new_backup_each_backport)?;
            let ws = if workspace::exists(dirs) { open()? } else { workspace::create(dirs, &backup_id, ctx)? };
            if settings.new_backup_each_backport && ws.state.backup_id != backup_id {
                bail!(
                    "a new backup ({backup_id}) was made but the working copy is based on {}; reset the working copy",
                    ws.state.backup_id
                );
            }
            backup::require_verified(dirs, &ws.state.backup_id, ctx)?;
            Ok(ws)
        };
        let build = |options: &package::Options| -> Result<Value> {
            if options.source == package::Source::Working {
                open()?;
            }
            if options.engine.unwrap_or(settings.packaging_engine) == EngineKind::FpkgCli
                && settings.fpkg_cli_path.trim().is_empty()
            {
                crate::engine_install::install(&self.data_dir, ctx)?;
            }
            let engine = self.engine_for(options.engine)?;
            let report =
                package::build(dirs, &source, options, &engine, &self.signer(), &format!("job-{job_id}"), ctx)?;
            self.db.add_package(game.id, &game.key, &report)?;
            Ok(serde_json::to_value(report)?)
        };
        Ok(match spec {
            Spec::Backup => {
                let (made, manifest) = backup::create_in(&place, &source, ctx)?;
                if made.key != dirs.key {
                    bail!("the folder's title ID changed to {}; rescan the game", made.key);
                }
                json!({ "backup_id": manifest.backup_id, "files": manifest.files.len(), "bytes": manifest.total_bytes })
            }
            Spec::VerifyBackup { backup_id } => {
                let report = backup::verify(dirs, &backup_id, ctx)?;
                if !report.ok {
                    bail!(
                        "verification failed: missing {:?}, changed {:?}, unexpected {:?}",
                        report.missing,
                        report.changed,
                        report.extra
                    );
                }
                serde_json::to_value(report)?
            }
            Spec::DiscardPartial { name } => {
                backup::discard_partial(dirs, &name)?;
                json!({ "discarded": name })
            }
            Spec::CreateWorking { backup_id } => {
                let id = match backup_id {
                    Some(id) => id,
                    None => ensure_backup(false)?,
                };
                json!({ "backup_id": workspace::create(dirs, &id, ctx)?.state.backup_id })
            }
            Spec::ResetWorking { backup_id } => {
                json!({ "backup_id": workspace::reset(dirs, &backup_id, ctx)?.state.backup_id })
            }
            Spec::Backport { options } => {
                let mut ws = prepare()?;
                let engine = if options.fake_sign { Some(self.signer()?) } else { None };
                serde_json::to_value(backport::apply(&mut ws, &options, engine.as_ref(), ctx)?)?
            }
            Spec::BackportAndBuild { target_sdk } => {
                let mut ws = prepare()?;
                if backport::plan(&ws.files(), target_sdk)?.already_low_enough() {
                    ctx.log(format!("Already at SDK {target_sdk} or lower; building without a backport"));
                } else {
                    let options = backport::Options { target_sdk, ..Default::default() };
                    backport::apply(&mut ws, &options, None, ctx)?;
                }
                build(&package::Options::default())?
            }
            Spec::Overlay { folder } => {
                let mut ws = open()?;
                backup::require_verified(dirs, &ws.state.backup_id, ctx)?;
                json!({ "operation_id": ws.overlay(Path::new(&folder), ctx)? })
            }
            Spec::Snapshot { label } => json!({ "snapshot_id": open()?.snapshot(&label, ctx)?.id }),
            Spec::Restore { restore } => json!({ "operation_id": open()?.restore(&restore, ctx)? }),
            Spec::Recover => json!({ "operation_id": open()?.recover(ctx)? }),
            Spec::ExportOriginal { backup_id, destination } => {
                if fsutil::overlaps(Path::new(&destination), &source) {
                    bail!("export to a folder outside the original game folder");
                }
                workspace::export_original(dirs, &backup_id, Path::new(&destination), ctx)?;
                json!({ "destination": destination })
            }
            Spec::Build { options } => build(&options)?,
            Spec::Cleanup => {
                let plan = self.cleanup_plan(game.id, Some(job_id), ctx)?;
                if !plan.problems.is_empty() {
                    bail!(plan.problems.join("; "));
                }
                let packages = self.packages_of(game)?;
                let resolved: Vec<PathBuf> = packages.iter().map(|p| fsutil::resolve(Path::new(&p.path))).collect();
                // Nothing is deleted unless every package still reads back as it was built.
                for package in &packages {
                    ctx.log(format!("Checking {}", package.path));
                    if fsutil::sha256_file(Path::new(&package.path), ctx)? != package.sha256 {
                        bail!("{} has changed since it was built; nothing was deleted", package.path);
                    }
                }
                cleanup::move_packages(&plan, |from, to| {
                    for (package, _) in packages.iter().zip(&resolved).filter(|(_, path)| *path == from) {
                        self.db.move_package(package.id, &to.to_string_lossy())?;
                    }
                    ctx.log(format!("Moved the package to {}", to.display()));
                    Ok(())
                })?;
                cleanup::delete(&plan, ctx)?;
                self.db.remove_game(game.id)?;
                for path in &plan.keep {
                    ctx.log(format!("Kept {}", path.display()));
                }
                ctx.log(format!("Deleted {} files; the game was removed from the library", plan.files));
                json!({ "deleted": plan.files, "bytes": plan.bytes, "kept": plan.keep })
            }
            Spec::VerifyPackage { package_id, passcode } => {
                let found = self.db.package(package_id)?;
                let passcode = package::Options { passcode, ..Default::default() }.passcode();
                package::verify_existing(Path::new(&found.path), &passcode, &found.sha256, self.engine_of(&found), ctx)?
            }
        })
    }
}

/// Stops a second application instance from working on the same game.
fn lock_game(dirs: &GameDirs, source: &Path) -> Result<File> {
    // A work folder inside the game must not be recreated while the game (or share) is away.
    if dirs.root.starts_with(source) && !source.is_dir() {
        bail!("the game folder is not reachable: {}", source.display());
    }
    fs::create_dir_all(&dirs.root)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(dirs.root.join(".lock"))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => bail!("another instance of the application is working on {}", dirs.key),
        // Some network shares have no file locks; jobs in this instance are still one per game.
        Err(TryLockError::Error(error)) => tracing::warn!("no file lock in {}: {error}", dirs.root.display()),
    }
    Ok(file)
}
