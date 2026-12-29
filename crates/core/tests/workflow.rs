//! End-to-end safety rules on synthetic game folders.

use ps5pkg_core::app::{App, Spec};
use ps5pkg_core::engine::Engine;
use ps5pkg_core::fsutil::{self, Ctx, Event};
use ps5pkg_core::workspace::{self, ChangeStatus, OpStatus, Restore};
use ps5pkg_core::{backport, backup, diagnostics, elf, package, scanner};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const CONTENT_ID: &str = "UP9000-PPSA12345_00-SYNTHETICFIXTURE";

struct Fixture {
    _root: TempDir,
    source: PathBuf,
    library: PathBuf,
    root: PathBuf,
}

fn write(root: &Path, path: &str, data: &[u8]) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
}

fn game(folder: &Path, sdk: u8) {
    write(folder, "eboot.bin", &elf::fixtures::elf(sdk));
    write(folder, "sce_module/libfake.prx", &elf::fixtures::fake_self(sdk, 0x3100_0000_0000_0002, 0));
    write(folder, "data/level1.dat", &vec![7u8; 300_000]);
    write(folder, "data/readme.txt", b"synthetic fixture");
    let param = format!(
        r#"{{"titleId":"PPSA12345","contentId":"{CONTENT_ID}","contentVersion":"01.002.000",
            "sdkVersion":"0x0{sdk}00000000000000","requiredSystemSoftwareVersion":"0x0{sdk}00000000000000",
            "applicationDrmType":"standard",
            "localizedParameters":{{"defaultLanguage":"en-US","en-US":{{"titleName":"Synthetic Game"}}}}}}"#
    );
    write(folder, "sce_sys/param.json", param.as_bytes());
    fs::create_dir_all(folder.join("empty_dir")).unwrap();
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let base = fsutil::canonicalize(root.path()).unwrap();
    let source = base.join("dumps/PPSA12345-app");
    game(&source, 9);
    Fixture { source, library: base.join("library"), root: base, _root: root }
}

/// Every file with its content hash and timestamp.
fn fingerprint(root: &Path) -> BTreeMap<String, (String, u64)> {
    fsutil::walk(root)
        .unwrap()
        .files
        .into_iter()
        .map(|f| (f.path.clone(), (fsutil::sha256_file(&root.join(&f.path), &Ctx::silent()).unwrap(), f.mtime_ns)))
        .collect()
}

fn hashes(root: &Path) -> BTreeMap<String, String> {
    fingerprint(root).into_iter().map(|(k, v)| (k, v.0)).collect()
}

#[test]
fn scanner_finds_and_describes_games_without_changing_them() {
    let f = fixture();
    let before = fingerprint(&f.source);
    assert_eq!(scanner::discover(&f.root.join("dumps"), 6), vec![f.source.clone()]);
    let info = scanner::analyze(&f.source, &Ctx::silent()).unwrap();
    assert_eq!(info.title, "Synthetic Game");
    assert_eq!(info.title_id.as_deref(), Some("PPSA12345"));
    assert_eq!(info.content_id.as_deref(), Some(CONTENT_ID));
    assert_eq!(info.version.as_deref(), Some("01.002.000"));
    assert_eq!(info.sdk_major, Some(9));
    assert_eq!(info.required_firmware.as_deref(), Some("9.00"));
    assert_eq!(info.file_count, 5);
    assert_eq!(info.executables.len(), 2);
    assert_eq!(fingerprint(&f.source), before);
}

#[test]
fn hostile_title_id_cannot_escape_the_library() {
    let f = fixture();
    write(&f.source, "sce_sys/param.json", br#"{"titleId":"../../../escape"}"#);
    let (dirs, _) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    // Falls back to the ID in the folder name; never to the hostile value.
    assert_eq!(dirs.key, "PPSA12345");
    assert!(dirs.root.starts_with(f.library.join("Games")));
    assert!(fsutil::safe_join(Path::new("a"), "../b").is_err());
    assert!(fsutil::safe_join(Path::new("a"), "/etc/passwd").is_err());
}

#[test]
fn backup_is_complete_verified_read_only_and_versioned() {
    let f = fixture();
    let before = fingerprint(&f.source);
    let (dirs, manifest) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    assert!(manifest.verified);
    assert_eq!(manifest.backup_id, "backup-001");
    assert_eq!(manifest.files.len(), 5);
    let files = dirs.backup_files("backup-001").unwrap();
    assert_eq!(hashes(&files), hashes(&f.source));
    assert!(files.join("empty_dir").is_dir());
    assert!(fs::metadata(files.join("eboot.bin")).unwrap().permissions().readonly());
    // A second backup never touches the first.
    let first = fingerprint(&files);
    assert_eq!(backup::create(&f.library, &f.source, &Ctx::silent()).unwrap().1.backup_id, "backup-002");
    assert_eq!(fingerprint(&files), first);
    assert_eq!(backup::latest_verified(&dirs, &f.source).as_deref(), Some("backup-002"));
    assert_eq!(fingerprint(&f.source), before, "source must stay untouched");
}

#[test]
fn library_inside_the_game_folder_is_refused() {
    let f = fixture();
    assert!(backup::create(&f.source.join("library"), &f.source, &Ctx::silent()).is_err());
    assert!(!f.source.join("library/Games").exists());
}

#[test]
fn damage_to_a_backup_is_detected_and_blocks_use() {
    let f = fixture();
    let (dirs, _) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    let files = dirs.backup_files("backup-001").unwrap();
    fsutil::set_readonly(&files.join("data/level1.dat"), false).unwrap();
    // Same size, one byte different.
    let mut data = fs::read(files.join("data/level1.dat")).unwrap();
    data[10] ^= 1;
    fs::write(files.join("data/level1.dat"), data).unwrap();
    fs::write(files.join("intruder"), "x").unwrap();
    let report = backup::verify(&dirs, "backup-001", &Ctx::silent()).unwrap();
    assert!(!report.ok);
    assert_eq!(report.changed, ["data/level1.dat"]);
    assert_eq!(report.extra, ["intruder"]);
    assert!(workspace::create(&dirs, "backup-001", &Ctx::silent()).is_err());
    assert!(backup::latest_verified(&dirs, &f.source).is_none());
}

#[test]
fn interrupted_backup_is_reported_and_resumed() {
    let f = fixture();
    // Cancel after the first file has been copied.
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let ctx = Ctx::new(cancel, move |event| {
        if matches!(event, Event::Progress { done, .. } if done > 0) {
            flag.store(true, Ordering::SeqCst);
        }
    });
    assert!(backup::create(&f.library, &f.source, &ctx).is_err());
    let dirs = backup::GameDirs::new(&f.library, "PPSA12345");
    assert!(backup::list(&dirs).is_empty(), "an unfinished copy is not a backup");
    assert_eq!(backup::partials(&dirs).len(), 1);
    let (_, manifest) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    assert_eq!(manifest.backup_id, "backup-001");
    assert!(manifest.verified);
    assert!(backup::partials(&dirs).is_empty());
}

#[test]
fn manifest_with_traversal_path_is_rejected() {
    let f = fixture();
    let (dirs, _) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    let path = dirs.original().join("backup-001/backup-manifest.json");
    let text = fs::read_to_string(&path).unwrap().replace("data/readme.txt", "../../../../evil");
    fs::write(&path, text).unwrap();
    assert!(backup::load(&dirs, "backup-001").is_err());
}

struct Ready {
    f: Fixture,
    ws: workspace::Workspace,
}

fn ready() -> Ready {
    let f = fixture();
    let (dirs, _) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    let ws = workspace::create(&dirs, "backup-001", &Ctx::silent()).unwrap();
    Ready { f, ws }
}

fn sdk_of(path: &Path) -> Option<u8> {
    elf::inspect(&fs::read(path).unwrap()).sdk_major()
}

#[test]
fn backport_changes_only_the_working_copy_and_records_everything() {
    let Ready { f, mut ws } = ready();
    let source = fingerprint(&f.source);
    let original = fingerprint(&ws.dirs.backup_files("backup-001").unwrap());
    assert!(ws.diff(true, &Ctx::silent()).unwrap().is_empty());

    let options = backport::Options { target_sdk: 4, ..Default::default() };
    let report = backport::apply(&mut ws, &options, None, &Ctx::silent()).unwrap();
    assert_eq!(report.status, "completed");
    assert!(!report.console_tested);
    assert_eq!(sdk_of(&ws.files().join("eboot.bin")), Some(4));
    assert_eq!(sdk_of(&ws.files().join("sce_module/libfake.prx")), Some(4));
    let param: serde_json::Value = fsutil::read_json(&ws.files().join("sce_sys/param.json")).unwrap();
    assert_eq!(param["sdkVersion"], "0x0400000000000000");
    assert_eq!(param["requiredSystemSoftwareVersion"], "0x0400000000000000");
    assert_eq!(param["applicationDrmType"], "standard");

    let changes = ws.diff(false, &Ctx::silent()).unwrap();
    assert_eq!(
        changes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
        ["eboot.bin", "sce_module/libfake.prx", "sce_sys/param.json"]
    );
    assert!(changes.iter().all(|c| !c.unexpected && c.operation.as_deref() == Some("backport")));
    let operation = &ws.state.operations[0];
    assert_eq!(operation.status, OpStatus::Completed);
    assert_eq!(operation.target_sdk, Some(4));
    assert!(operation.files_modified.iter().all(|m| m.original_sha256 != m.modified_sha256));
    let folder = ws.dirs.backport().join(&report.operation_id);
    assert!(folder.join("backport-report.json").is_file());
    assert!(folder.join("backport-files.zip").is_file());
    let compare = ws.compare("eboot.bin", &Ctx::silent()).unwrap();
    assert!(compare.differing_bytes > 0 && compare.differing_bytes <= 8);

    assert_eq!(fingerprint(&f.source), source);
    assert_eq!(fingerprint(&ws.dirs.backup_files("backup-001").unwrap()), original);
    // Running it again finds nothing to do rather than pretending to succeed.
    assert!(backport::apply(&mut ws, &options, None, &Ctx::silent()).is_err());
}

/// A decrypted dump keeps Sony's signature authority but stores plain segments.
/// Only the segment flags decide protection, so this must backport without a twin.
#[test]
fn backport_patches_decrypted_self_that_keeps_the_sony_signature() {
    let Ready { mut ws, f: _keep } = ready();
    write(&ws.files(), "eboot.bin", &elf::fixtures::fake_self(9, 0x4500_0000_0000_0001, 0));
    let plan = backport::plan(&ws.files(), 4).unwrap();
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert!(plan.patchable >= 1);
    let options = backport::Options { target_sdk: 4, ..Default::default() };
    let report = backport::apply(&mut ws, &options, None, &Ctx::silent()).unwrap();
    assert_eq!(report.status, "completed");
    assert_eq!(sdk_of(&ws.files().join("eboot.bin")), Some(4));
}

#[test]
fn backport_refuses_upgrades_and_protected_modules() {
    let Ready { mut ws, f: _keep } = ready();
    let up = backport::Options { target_sdk: 10, ..Default::default() };
    assert!(backport::apply(&mut ws, &up, None, &Ctx::silent()).unwrap_err().to_string().contains("higher"));
    write(&ws.files(), "sce_module/locked.prx", &elf::fixtures::fake_self(9, 0x3100_0000_0000_0002, 0x2));
    let strict = backport::Options { target_sdk: 4, ..Default::default() };
    assert!(backport::apply(&mut ws, &strict, None, &Ctx::silent()).is_err());
    assert_eq!(sdk_of(&ws.files().join("eboot.bin")), Some(9), "nothing changes when refused");

    // A decrypted twin makes the module usable.
    write(&ws.files(), "decrypted/sce_module/locked.prx", &elf::fixtures::elf(9));
    let report = backport::apply(&mut ws, &strict, None, &Ctx::silent()).unwrap();
    assert_eq!(report.status, "completed");
    assert_eq!(sdk_of(&ws.files().join("sce_module/locked.prx")), Some(4));
}

/// A dump whose executables were lowered earlier but whose param.json was not.
#[test]
fn backport_can_lower_param_json_alone() {
    let f = fixture();
    game(&f.source, 4);
    let param = format!(
        r#"{{"titleId":"PPSA12345","contentId":"{CONTENT_ID}","sdkVersion":"0x1100000000000000","requiredSystemSoftwareVersion":"0x1160000000000000"}}"#
    );
    write(&f.source, "sce_sys/param.json", param.as_bytes());
    let (dirs, _) = backup::create(&f.library, &f.source, &Ctx::silent()).unwrap();
    let mut ws = workspace::create(&dirs, "backup-001", &Ctx::silent()).unwrap();

    let plan = backport::plan(&ws.files(), 4).unwrap();
    assert_eq!((plan.patchable, plan.blocked, plan.param_json.len()), (0, 0, 2));
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    // Raising is still refused, even though param.json states a higher SDK.
    assert!(!backport::plan(&ws.files(), 5).unwrap().errors.is_empty());

    let options = backport::Options { target_sdk: 4, ..Default::default() };
    let report = backport::apply(&mut ws, &options, None, &Ctx::silent()).unwrap();
    assert_eq!(report.status, "completed");
    assert_eq!(report.param_json.len(), 2);
    let changes = ws.diff(true, &Ctx::silent()).unwrap();
    assert_eq!(changes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["sce_sys/param.json"]);
    let written: serde_json::Value = fsutil::read_json(&ws.files().join("sce_sys/param.json")).unwrap();
    assert_eq!(written["sdkVersion"], "0x0400000000000000");
    assert_eq!(written["requiredSystemSoftwareVersion"], "0x0400000000000000");
    assert_eq!(ws.state.backport.as_ref().unwrap().files, ["sce_sys/param.json"]);
    assert!(backport::apply(&mut ws, &options, None, &Ctx::silent()).is_err(), "nothing left to do");

    // With a module that cannot be read, lowering param.json alone is refused.
    ws.restore(&Restore::All, &Ctx::silent()).unwrap();
    write(&ws.files(), "locked.prx", &elf::fixtures::fake_self(9, 0x4500_0000_0000_0001, 0x2));
    let blocked = backport::Options { allow_blocked: true, ..options };
    assert!(backport::apply(&mut ws, &blocked, None, &Ctx::silent()).is_err());
}

#[test]
fn partial_backport_is_not_reported_as_done() {
    let Ready { mut ws, f: _keep } = ready();
    write(&ws.files(), "locked.prx", &elf::fixtures::fake_self(9, 0x4500_0000_0000_0001, 0x2));
    let options = backport::Options { target_sdk: 4, allow_blocked: true, ..Default::default() };
    let report = backport::apply(&mut ws, &options, None, &Ctx::silent()).unwrap();
    assert_eq!(report.status, "partial");
    assert!(ws.state.backport.as_ref().unwrap().partial);
    assert_eq!(ws.state.operations.last().unwrap().status, OpStatus::Partial);
}

#[test]
fn restore_selected_all_and_snapshot() {
    let Ready { mut ws, f } = ready();
    let pristine = hashes(&ws.files());
    let options = backport::Options { target_sdk: 4, ..Default::default() };
    backport::apply(&mut ws, &options, None, &Ctx::silent()).unwrap();
    let mods = f.root.join("mods");
    write(&mods, "data/readme.txt", b"translated");
    write(&mods, "data/new.bin", b"added");
    ws.overlay(&mods, &Ctx::silent()).unwrap();
    let modified = hashes(&ws.files());
    let keep = ws.snapshot("modded", &Ctx::silent()).unwrap();

    let selected = Restore::Files { paths: vec!["eboot.bin".into()] };
    assert_eq!(ws.preview(&selected, &Ctx::silent()).unwrap().replace, ["eboot.bin"]);
    ws.restore(&selected, &Ctx::silent()).unwrap();
    assert_eq!(hashes(&ws.files())["eboot.bin"], pristine["eboot.bin"]);
    assert_eq!(hashes(&ws.files())["data/new.bin"], modified["data/new.bin"]);
    assert!(ws.state.backport.as_ref().unwrap().partial);

    // Unexpected edits and missing files show up in the preview.
    write(&ws.files(), "data/level1.dat", b"edited outside the app");
    fs::remove_file(ws.files().join("data/readme.txt")).unwrap();
    let preview = ws.preview(&Restore::All, &Ctx::silent()).unwrap();
    assert!(preview.unexpected.contains(&"data/level1.dat".to_string()));
    assert!(preview.recreate.contains(&"data/readme.txt".to_string()));
    assert!(preview.remove.contains(&"data/new.bin".to_string()));
    ws.restore(&Restore::All, &Ctx::silent()).unwrap();
    assert_eq!(hashes(&ws.files()), pristine);
    assert!(ws.state.backport.is_none());
    assert!(ws.diff(true, &Ctx::silent()).unwrap().is_empty());

    ws.restore(&Restore::Snapshot { snapshot_id: keep.id }, &Ctx::silent()).unwrap();
    assert_eq!(hashes(&ws.files()), modified);
    assert_eq!(ws.diff(false, &Ctx::silent()).unwrap().iter().filter(|c| c.status == ChangeStatus::Added).count(), 1);
    assert_eq!(ws.state.backport.as_ref().unwrap().target_sdk, 4);
    // The backup survives every restore.
    assert!(backup::verify(&ws.dirs, "backup-001", &Ctx::silent()).unwrap().ok);
}

#[test]
fn restore_with_a_damaged_backup_changes_nothing() {
    let Ready { mut ws, f: _keep } = ready();
    write(&ws.files(), "data/readme.txt", b"changed");
    let damaged = ws.dirs.backup_files("backup-001").unwrap().join("data/readme.txt");
    fsutil::set_readonly(&damaged, false).unwrap();
    fs::write(damaged, "tampered").unwrap();
    let before = hashes(&ws.files());
    assert!(ws.restore(&Restore::All, &Ctx::silent()).is_err());
    assert_eq!(hashes(&ws.files()), before);
}

#[test]
fn failed_operation_blocks_changes_until_recovered() {
    let Ready { mut ws, f: _keep } = ready();
    let pristine = hashes(&ws.files());
    let failed: anyhow::Result<(String, ())> = ws.run("backport", Some(4), &Ctx::silent(), |root, touched| {
        touched.push("eboot.bin".into());
        fs::write(root.join("eboot.bin"), "half written")?;
        anyhow::bail!("simulated crash")
    });
    assert!(failed.is_err());
    // As seen after restarting the application.
    let mut ws = workspace::open(&ws.dirs).unwrap();
    assert_eq!(ws.unresolved().unwrap().status, OpStatus::Failed);
    let options = backport::Options { target_sdk: 4, ..Default::default() };
    assert!(backport::apply(&mut ws, &options, None, &Ctx::silent()).is_err());
    ws.recover(&Ctx::silent()).unwrap();
    assert!(ws.unresolved().is_none());
    assert_eq!(hashes(&ws.files()), pristine);
}

#[test]
fn reset_and_export_keep_existing_data() {
    let Ready { f, ws } = ready();
    write(&ws.files(), "notes.txt", b"mine");
    ws.snapshot("x", &Ctx::silent()).unwrap();
    let dirs = ws.dirs.clone();
    workspace::reset(&dirs, "backup-001", &Ctx::silent()).unwrap();
    let archived = fs::read_dir(dirs.snapshots())
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("working-archive"))
        .unwrap();
    assert_eq!(fs::read(archived.path().join("files/notes.txt")).unwrap(), b"mine");

    let out = f.root.join("export");
    workspace::export_original(&dirs, "backup-001", &out, &Ctx::silent()).unwrap();
    assert_eq!(hashes(&out), hashes(&f.source));
    assert!(workspace::export_original(&dirs, "backup-001", &out, &Ctx::silent()).is_err(), "not empty");
}

// ---- queue -------------------------------------------------------------------

fn open_app(f: &Fixture) -> Arc<App> {
    let app = App::open(&f.root.join("appdata"), Arc::new(|_, _| {})).unwrap();
    let mut settings = app.settings();
    settings.work_in_game_folder = false;
    settings.library_dir = f.library.to_string_lossy().into_owned();
    settings.parallel_jobs = 4;
    app.save_settings(settings).unwrap();
    app
}

fn wait(app: &App, id: i64) -> ps5pkg_core::db::Job {
    let start = Instant::now();
    loop {
        let job = app.db.job(id).unwrap();
        if !matches!(job.status.as_str(), "queued" | "running") {
            return job;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "job {id} did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn queue_runs_one_job_per_game_in_order_and_logs() {
    let f = fixture();
    let app = open_app(&f);
    let game = app.add_folder(&f.root.join("dumps"), &Ctx::silent()).unwrap().added[0];
    app.set_paused(true);
    let backup_job = app.enqueue(game, Spec::Backup).unwrap();
    let backport_job = app
        .enqueue(game, Spec::Backport { options: backport::Options { target_sdk: 4, ..Default::default() } })
        .unwrap();
    let cancelled = app.enqueue(game, Spec::Backup).unwrap();
    assert_eq!(app.db.job(backup_job).unwrap().status, "queued");
    app.cancel(cancelled).unwrap();
    app.set_paused(false);
    assert_eq!(wait(&app, backup_job).status, "completed");
    let backported = wait(&app, backport_job);
    assert_eq!(backported.status, "completed", "{:?}", backported.error);
    assert!(backported.started_at >= app.db.job(backup_job).unwrap().finished_at, "same game must not overlap");
    assert_eq!(app.db.job(cancelled).unwrap().status, "cancelled");

    let status = &app.library().unwrap()[0].status;
    assert_eq!((status.backup, status.backport, status.target_sdk), ("verified", "backported", Some(4)));
    assert!(!app.db.logs("PPSA12345", "backport", "", false, 100).unwrap().is_empty());
    assert!(f.library.join("Games/PPSA12345/Logs/operations.log").is_file());

    // A job that fails can be retried and stays in history.
    let failing = app.enqueue(game, Spec::VerifyBackup { backup_id: "backup-999".into() }).unwrap();
    assert_eq!(wait(&app, failing).status, "failed");
    assert!(!app.db.logs("", "", "", true, 100).unwrap().is_empty());
    let again = app.retry(failing).unwrap();
    assert_ne!(again, failing);
    wait(&app, again);
    assert!(app.retry(backup_job).is_err());

    let zip = f.root.join("diagnostics.zip");
    diagnostics::export(&app, &zip).unwrap();
    assert!(fs::metadata(&zip).unwrap().len() > 100);
    assert!(diagnostics::export(&app, &zip).is_err());
}

#[test]
fn scanning_many_games_at_once_keeps_every_game_in_order() {
    let f = fixture();
    let app = open_app(&f);
    for n in 0..13 {
        game(&f.root.join(format!("many/g{n:02}")), 9);
    }
    // One folder that is not a game is reported, not fatal.
    write(&f.root, "many/g07/sce_sys/param.json", b"{broken");
    let done = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = done.clone();
    let ctx = Ctx::new(Default::default(), move |e| {
        if let Event::Progress { done, .. } = e {
            seen.fetch_max(done, Ordering::SeqCst);
        }
    });
    let result = app.add_folder(&f.root.join("many"), &ctx).unwrap();
    assert_eq!((result.added.len(), result.errors.len()), (13, 0), "{:?}", result.errors);
    assert_eq!(done.load(Ordering::SeqCst), 13);
    let paths: Vec<String> = result.added.iter().map(|id| app.db.game(*id).unwrap().info.path).collect();
    let mut sorted = paths.clone();
    sorted.sort();
    assert_eq!(paths, sorted);
}

#[test]
fn quick_rescan_keeps_sizes_and_reports_missing_folders() {
    let f = fixture();
    let app = open_app(&f);
    let id = app.add_folder(&f.source, &Ctx::silent()).unwrap().added[0];
    let full = app.rescan(id, &Ctx::silent()).unwrap().info;
    assert!(full.measured && full.size > 0);
    app.add_folder(&f.source, &Ctx::silent()).unwrap();
    let again = app.db.game(id).unwrap().info;
    assert_eq!((again.measured, again.size, again.executables.len()), (true, full.size, full.executables.len()));

    assert!(!app.library().unwrap()[0].status.missing);
    fs::rename(&f.source, f.root.join("moved-away")).unwrap();
    assert!(app.library().unwrap()[0].status.missing);
}

#[test]
fn a_new_game_does_not_inherit_the_packages_of_a_removed_one() {
    let f = fixture();
    let app = open_app(&f);
    let old = app.add_folder(&f.source, &Ctx::silent()).unwrap().added[0];
    let package = f.root.join("old.pkg");
    fs::write(&package, b"pkg").unwrap();
    let report = serde_json::from_value(serde_json::json!({
        "schema_version": 1, "app_version": "", "job_id": "", "title_id": "PPSA12345", "title": "", "content_id": "",
        "version": "", "source": "dump", "backup_id": "", "target_sdk": null, "package_path": package, "size": 3,
        "sha256": "", "engine": {}, "checks": {}, "files_compared": 0, "not_content_verified": [], "warnings": [],
        "built_at": "", "status": "verified", "console_tested": false
    }))
    .unwrap();
    app.db.add_package(old, "PPSA12345", &report).unwrap();
    assert_eq!(app.library().unwrap()[0].status.package, "verified");

    app.db.remove_game(old).unwrap();
    let other = f.root.join("other/PPSA54321-app");
    game(&other, 9);
    write(&other, "sce_sys/param.json", br#"{"titleId":"PPSA54321"}"#);
    let new = app.add_folder(&other, &Ctx::silent()).unwrap().added[0];
    assert_eq!(new, old, "SQLite reuses the ID");
    assert_eq!(app.library().unwrap()[0].status.package, "none");
    assert_eq!(app.workspace_view(new).unwrap()["packages"], serde_json::json!([]));
}

#[test]
fn jobs_left_running_by_a_crash_are_marked_interrupted() {
    let f = fixture();
    let app = open_app(&f);
    let game = app.add_folder(&f.source, &Ctx::silent()).unwrap().added[0];
    app.set_paused(true);
    let id = app.enqueue(game, Spec::Backup).unwrap();
    app.db.start_job(id, "now").unwrap();
    drop(app);
    let app = App::open(&f.root.join("appdata"), Arc::new(|_, _| {})).unwrap();
    assert_eq!(app.db.job(id).unwrap().status, "interrupted");
    assert_eq!(wait(&app, app.retry(id).unwrap()).status, "completed");
}

// ---- work folder inside the game ---------------------------------------------

#[test]
fn work_folder_inside_the_game_never_becomes_part_of_it() {
    let f = fixture();
    let game_before = fingerprint(&f.source);
    let place = backup::Place::GameFolder;
    let (dirs, first) = backup::create_in(&place, &f.source, &Ctx::silent()).unwrap();
    assert_eq!(dirs.root, f.source.join("_PS5PKG"));
    let mut ws = workspace::create(&dirs, &first.backup_id, &Ctx::silent()).unwrap();
    backport::apply(&mut ws, &backport::Options { target_sdk: 4, ..Default::default() }, None, &Ctx::silent()).unwrap();

    // The game's own files are as they were, and scans do not see the work folder.
    assert_eq!(fingerprint(&f.source), game_before);
    let info = scanner::analyze(&f.source, &Ctx::silent()).unwrap();
    assert_eq!((info.file_count, info.executables.len(), info.sdk_major), (5, 2, Some(9)));
    assert_eq!(scanner::discover(&f.root.join("dumps"), 6), vec![f.source.clone()]);
    assert_eq!(backport::plan(&f.source, 4).unwrap().items.len(), 2);

    // A later backup does not copy earlier backups or the working copy.
    let (_, second) = backup::create_in(&place, &f.source, &Ctx::silent()).unwrap();
    assert_eq!((second.backup_id.as_str(), second.files.len()), ("backup-002", 5));
    assert!(second.directories.iter().all(|d| !d.starts_with("_PS5PKG")));
    assert!(backup::create_in(&place, &ws.files(), &Ctx::silent()).is_err());

    // The default output is allowed although it lies inside the game folder; other spots are not.
    let missing = Engine::locate("/nonexistent/engine.dll");
    let outputs = |dir: Option<PathBuf>| {
        let options =
            package::Options { output_dir: dir.map(|d| d.to_string_lossy().into_owned()), ..Default::default() };
        package::preflight(&dirs, &f.source, &options, &missing, &Engine::locate(""), &Ctx::silent())
            .unwrap()
            .problems
            .into_iter()
            .filter(|p| p.contains("output folder"))
            .count()
    };
    assert_eq!(outputs(None), 0);
    assert_eq!(outputs(Some(f.source.join("elsewhere"))), 1);
    assert!(outputs(Some(dirs.working())) > 0);
}

#[test]
fn app_keeps_work_in_the_game_folder_by_default() {
    let f = fixture();
    let app = App::open(&f.root.join("appdata"), Arc::new(|_, _| {})).unwrap();
    assert!(app.settings().work_in_game_folder);
    assert_eq!(app.settings().packaging_engine, ps5pkg_core::engine::EngineKind::FpkgCli);
    let game = app.add_folder(&f.source, &Ctx::silent()).unwrap().added[0];
    let spec = Spec::Backport { options: backport::Options { target_sdk: 4, ..Default::default() } };
    let job = wait(&app, app.enqueue(game, spec).unwrap());
    assert_eq!(job.status, "completed", "{:?}", job.error);
    for expected in ["Original/backup-001", "Working/state.json", "Backport", "Logs/operations.log"] {
        assert!(f.source.join("_PS5PKG").join(expected).exists(), "{expected}");
    }
    assert!(app.add_folder(&f.source.join("_PS5PKG/Working/files"), &Ctx::silent()).is_err());
    assert_eq!(app.add_folder(&f.root.join("dumps"), &Ctx::silent()).unwrap().added, [game]);

    // With the game folder gone, nothing is recreated in its place.
    fs::rename(&f.source, f.root.join("moved-away")).unwrap();
    let job = wait(&app, app.enqueue(game, Spec::Backup).unwrap());
    assert_eq!(job.status, "failed");
    assert!(!f.source.exists(), "the missing game folder must stay missing");
}

// ---- packaging ---------------------------------------------------------------

/// A stand-in helper that "builds" a package but returns the wrong content, to
/// prove that failed verification is never reported as success.
#[cfg(unix)]
fn lying_engine(dir: &Path) -> Engine {
    use std::os::unix::fs::PermissionsExt;
    let script = r#"#!/bin/sh
input=$(cat)
case "$1" in
  info) echo '{"type":"result","ok":true,"data":{"engine":"fake"}}' ;;
  fakesign) out=$(printf '%s' "$input" | sed 's/.*"output":"\([^"]*\)".*/\1/'); src=$(printf '%s' "$input" | sed 's/.*"input":"\([^"]*\)".*/\1/'); cp "$src" "$out"; echo '{"type":"result","ok":true,"data":{}}' ;;
  build) out=$(printf '%s' "$input" | sed 's/.*"output_dir":"\([^"]*\)".*/\1/'); echo not-a-package > "$out/x.pkg"; echo "{\"type\":\"result\",\"ok\":true,\"data\":{\"package\":\"$out/x.pkg\"}}" ;;
  verify) out=$(printf '%s' "$input" | sed 's/.*"extract_to":"\([^"]*\)".*/\1/'); mkdir -p "$out"; echo wrong > "$out/eboot.bin"; echo '{"type":"result","ok":true,"data":{"accepted":true,"checks":[]}}' ;;
esac
"#;
    let path = dir.join("fake-engine.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Engine::at(&path).unwrap()
}

#[cfg(unix)]
#[test]
fn package_that_does_not_match_is_not_published() {
    let Ready { f, ws } = ready();
    let engine = lying_engine(&f.root);
    let options = package::Options::default();
    let error = package::build(&ws.dirs, &f.source, &options, &engine, &Ok(engine.clone()), "job-t", &Ctx::silent())
        .unwrap_err();
    assert!(error.to_string().contains("verification failed"), "{error:#}");
    let packages = ws.dirs.packages();
    let names: Vec<String> =
        fs::read_dir(&packages).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["failed-job-t"], "only the unverified output is kept");
}

#[test]
fn preflight_explains_why_a_build_cannot_start() {
    let Ready { f, ws } = ready();
    let missing = Engine::locate(&f.root.join("nowhere.dll").to_string_lossy());
    let inside = package::Options {
        output_dir: Some(f.source.join("out").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let check =
        package::preflight(&ws.dirs, &f.source, &inside, &missing, &Engine::locate(""), &Ctx::silent()).unwrap();
    assert!(check.problems.iter().any(|p| p.contains("engine")), "{:?}", check.problems);
    assert!(check.problems.iter().any(|p| p.contains("output folder")), "{:?}", check.problems);
    assert!(!f.source.join("out").exists());
    // The backup and working folders themselves are refused too, not only their subfolders.
    for folder in [ws.dirs.original(), ws.dirs.working()] {
        let options =
            package::Options { output_dir: Some(folder.to_string_lossy().into_owned()), ..Default::default() };
        let check =
            package::preflight(&ws.dirs, &f.source, &options, &missing, &Engine::locate(""), &Ctx::silent()).unwrap();
        assert!(check.problems.iter().any(|p| p.contains("output folder")), "{folder:?}: {:?}", check.problems);
    }
}

/// The helper built by `scripts/build-engine.sh`, when `PS5PKG_ENGINE` names it.
fn real_engine() -> Option<Engine> {
    let Ok(path) = std::env::var("PS5PKG_ENGINE") else {
        eprintln!("skipped: set PS5PKG_ENGINE to test against a built helper");
        return None;
    };
    Some(Engine::at(Path::new(&path)).unwrap())
}

fn printing_ctx() -> Ctx {
    Ctx::new(Arc::new(AtomicBool::new(false)), |event| {
        if let Event::Log(line) = event {
            println!("  {line}");
        }
    })
}

/// Fake signing works, and a build that cannot be verified publishes nothing.
#[test]
fn real_engine_signs_and_never_publishes_an_unverified_package() {
    let Some(engine) = real_engine() else { return };
    let Ready { f, mut ws } = ready();
    let source = fingerprint(&f.source);
    let options = backport::Options { target_sdk: 4, fake_sign: true, ..Default::default() };
    backport::apply(&mut ws, &options, Some(&engine), &Ctx::silent()).unwrap();
    let eboot = elf::inspect(&fs::read(ws.files().join("eboot.bin")).unwrap());
    assert_eq!((eboot.kind, eboot.sdk_major()), (elf::Kind::FakeSelf, Some(4)));

    let working = fingerprint(&ws.files());
    let result = package::build(
        &ws.dirs,
        &f.source,
        &Default::default(),
        &engine,
        &Ok(engine.clone()),
        "job-real",
        &printing_ctx(),
    );
    let published: Vec<String> = fs::read_dir(ws.dirs.packages())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    match result {
        Ok(report) => assert_eq!(report.status, "verified"),
        Err(error) => {
            println!("build refused: {error:#}");
            assert_eq!(published, ["failed-job-real"]);
        }
    }
    assert_eq!(fingerprint(&ws.files()), working, "building must not modify the working copy");
    assert_eq!(fingerprint(&f.source), source);
}

/// The full goal. Run with `--ignored` after changing the engine pin.
#[test]
#[ignore = "LibProsperoPkg 748eabf cannot read back the packages it builds"]
fn real_engine_round_trip_verifies_a_synthetic_package() {
    let Some(engine) = real_engine() else { return };
    let Ready { f, ws } = ready();
    for source_kind in [package::Source::Working, package::Source::Original] {
        let build = package::Options {
            source: source_kind,
            file_name: Some(format!("{source_kind:?}.pkg")),
            ..Default::default()
        };
        let report =
            package::build(&ws.dirs, &f.source, &build, &engine, &Ok(engine.clone()), "job-real", &printing_ctx())
                .unwrap();
        assert_eq!(report.status, "verified");
        assert!(report.files_compared >= 4, "{report:?}");
        assert!(report.not_content_verified.iter().all(|p| p.starts_with("sce_sys/")));
        // Existing output is never replaced without confirmation.
        assert!(package::build(&ws.dirs, &f.source, &build, &engine, &Ok(engine.clone()), "job-again", &Ctx::silent())
            .is_err());
        package::verify_existing(
            Path::new(&report.package_path),
            &build.passcode(),
            &report.sha256,
            Ok(engine.clone()),
            &Ctx::silent(),
        )
        .unwrap();
    }
}
