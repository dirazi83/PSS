//! Thin wrappers: argument passing only. Logic lives in `ps5pkg-core`.
//! Everything that touches files runs off the UI thread.

use base64::Engine as _;
use ps5pkg_core::app::{AddResult, App, LibraryGame, Settings, Spec};
use ps5pkg_core::db::{LogEntry, Package};
use ps5pkg_core::engine::EngineKind;
use ps5pkg_core::fsutil::Ctx;
use ps5pkg_core::workspace::{self, Change, Compare, Preview, Restore};
use ps5pkg_core::{backport, cleanup, diagnostics, package, scanner, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use studio_core::Studio;
use tauri::{AppHandle, Emitter, State};

type AppState<'a> = State<'a, Arc<App>>;
type Reply<T> = std::result::Result<T, String>;

async fn blocking<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(Arc<App>) -> Result<T> + Send + 'static,
) -> Reply<T> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(app))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn get_settings(app: AppState<'_>) -> Reply<Settings> {
    Ok(app.settings())
}

#[tauri::command]
pub async fn save_settings(app: AppState<'_>, settings: Settings) -> Reply<()> {
    blocking(&app, move |app| app.save_settings(settings)).await
}

#[tauri::command]
pub async fn engine_status(app: AppState<'_>, kind: Option<EngineKind>) -> Reply<Value> {
    blocking(&app, move |app| {
        let status = app.engine_for(kind).and_then(|engine| {
            let info = engine.info(&Ctx::silent())?;
            Ok(json!({ "available": true, "kind": engine.kind, "path": engine.path, "info": info }))
        });
        Ok(status.unwrap_or_else(|e| json!({ "available": false, "error": format!("{e:#}") })))
    })
    .await
}

#[tauri::command]
pub async fn add_folders(app: AppState<'_>, paths: Vec<String>) -> Reply<AddResult> {
    blocking(&app, move |app| {
        let mut all = AddResult::default();
        for path in paths {
            match app.add_folder(Path::new(&path), &app.scan_ctx()) {
                Ok(result) => {
                    all.added.extend(result.added);
                    all.errors.extend(result.errors);
                }
                Err(error) => all.errors.push(format!("{path}: {error:#}")),
            }
        }
        Ok(all)
    })
    .await
}

#[tauri::command]
pub async fn library(app: AppState<'_>) -> Reply<Vec<LibraryGame>> {
    blocking(&app, |app| app.library()).await
}

#[tauri::command]
pub async fn rescan(app: AppState<'_>, game_id: i64) -> Reply<()> {
    blocking(&app, move |app| app.rescan(game_id, &app.scan_ctx()).map(drop)).await
}

#[tauri::command]
pub async fn remove_game(app: AppState<'_>, game_id: i64) -> Reply<()> {
    blocking(&app, move |app| app.db.remove_game(game_id)).await
}

#[tauri::command]
pub async fn game_icon(app: AppState<'_>, game_id: i64) -> Reply<Option<String>> {
    blocking(&app, move |app| {
        let game = app.db.game(game_id)?;
        Ok(scanner::icon(Path::new(&game.info.path))
            .map(|png| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))))
    })
    .await
}

#[tauri::command]
pub async fn workspace_view(app: AppState<'_>, game_id: i64) -> Reply<Value> {
    blocking(&app, move |app| app.workspace_view(game_id)).await
}

#[tauri::command]
pub async fn changes(app: AppState<'_>, game_id: i64, full: bool) -> Reply<Vec<Change>> {
    blocking(&app, move |app| {
        let dirs = app.dirs(&app.db.game(game_id)?);
        workspace::open(&dirs)?.diff(full, &Ctx::silent())
    })
    .await
}

#[tauri::command]
pub async fn compare_file(app: AppState<'_>, game_id: i64, path: String) -> Reply<Compare> {
    blocking(&app, move |app| {
        let dirs = app.dirs(&app.db.game(game_id)?);
        workspace::open(&dirs)?.compare(&path, &Ctx::silent())
    })
    .await
}

/// Analyses the working copy if there is one, otherwise the source (read only).
#[tauri::command]
pub async fn backport_plan(app: AppState<'_>, game_id: i64, target_sdk: u8) -> Reply<Value> {
    blocking(&app, move |app| {
        let game = app.db.game(game_id)?;
        let dirs = app.dirs(&game);
        let (root, from) = if workspace::exists(&dirs) {
            (workspace::open(&dirs)?.files(), "working copy")
        } else {
            (game.info.path.clone().into(), "original folder (read only)")
        };
        Ok(json!({ "from": from, "plan": backport::plan(&root, target_sdk)? }))
    })
    .await
}

#[tauri::command]
pub async fn restore_preview(app: AppState<'_>, game_id: i64, restore: Restore) -> Reply<Preview> {
    blocking(&app, move |app| {
        let dirs = app.dirs(&app.db.game(game_id)?);
        workspace::open(&dirs)?.preview(&restore, &Ctx::silent())
    })
    .await
}

#[tauri::command]
pub async fn package_preflight(
    app: AppState<'_>,
    game_id: i64,
    options: package::Options,
) -> Reply<package::Preflight> {
    blocking(&app, move |app| {
        let game = app.db.game(game_id)?;
        package::preflight(
            &app.dirs(&game),
            Path::new(&game.info.path),
            &options,
            &app.engine_for(options.engine),
            &app.signer(),
            &Ctx::silent(),
        )
    })
    .await
}

/// Queues the same operation for one or more games.
#[tauri::command]
pub async fn cleanup_preview(app: AppState<'_>, game_id: i64) -> Reply<cleanup::Plan> {
    blocking(&app, move |app| app.cleanup_plan(game_id, None, &Ctx::silent())).await
}

#[tauri::command]
pub async fn enqueue(app: AppState<'_>, game_ids: Vec<i64>, spec: Spec) -> Reply<Vec<i64>> {
    blocking(&app, move |app| game_ids.into_iter().map(|id| app.enqueue(id, spec.clone())).collect()).await
}

#[tauri::command]
pub async fn jobs(app: AppState<'_>) -> Reply<Value> {
    blocking(&app, |app| {
        let mut jobs = app.db.jobs(200)?;
        // Passcodes stay in the database for retries but are not sent to the window.
        for job in &mut jobs {
            if let Some(passcode) = job.spec.pointer_mut("/options/passcode") {
                *passcode = Value::Null;
            }
            if let Some(passcode) = job.spec.get_mut("passcode") {
                *passcode = Value::Null;
            }
        }
        Ok(json!({ "paused": app.is_paused(), "jobs": jobs }))
    })
    .await
}

#[tauri::command]
pub async fn cancel_job(app: AppState<'_>, job_id: i64) -> Reply<()> {
    blocking(&app, move |app| app.cancel(job_id)).await
}

#[tauri::command]
pub async fn cancel_all_jobs(app: AppState<'_>) -> Reply<usize> {
    blocking(&app, |app| app.cancel_all()).await
}

#[tauri::command]
pub async fn reset_settings(app: AppState<'_>) -> Reply<()> {
    blocking(&app, |app| app.save_settings(ps5pkg_core::app::Settings::default())).await
}

#[tauri::command]
pub async fn retry_job(app: AppState<'_>, job_id: i64) -> Reply<i64> {
    blocking(&app, move |app| app.retry(job_id)).await
}

#[tauri::command]
pub async fn set_paused(app: AppState<'_>, paused: bool) -> Reply<()> {
    blocking(&app, move |app| {
        app.set_paused(paused);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn clear_history(app: AppState<'_>) -> Reply<()> {
    blocking(&app, |app| app.db.clear_history()).await
}

#[tauri::command]
pub async fn dashboard(app: AppState<'_>) -> Reply<Value> {
    blocking(&app, |app| app.dashboard()).await
}

#[tauri::command]
pub async fn logs(
    app: AppState<'_>,
    title_id: String,
    operation: String,
    search: String,
    errors_only: bool,
) -> Reply<Vec<LogEntry>> {
    blocking(&app, move |app| app.db.logs(&title_id, &operation, &search, errors_only, 1000)).await
}

#[tauri::command]
pub async fn packages(app: AppState<'_>) -> Reply<Vec<Package>> {
    blocking(&app, |app| app.db.packages()).await
}

#[tauri::command]
pub async fn set_console_result(app: AppState<'_>, package_id: i64, status: String, note: String) -> Reply<()> {
    blocking(&app, move |app| {
        if !["not_tested", "works", "fails"].contains(&status.as_str()) {
            return Err(ps5pkg_core::Error::msg("unknown console status"));
        }
        app.db.set_console_status(package_id, &status, &note)
    })
    .await
}

#[tauri::command]
pub async fn inspect_package(app: AppState<'_>, package_id: i64) -> Reply<Value> {
    blocking(&app, move |app| {
        let found = app.db.package(package_id)?;
        let passcode = package::Options::default().passcode();
        app.engine_of(&found)?.inspect(Path::new(&found.path), &passcode, &Ctx::silent())
    })
    .await
}

#[tauri::command]
pub async fn export_report(app: AppState<'_>, package_id: i64, destination: String) -> Reply<()> {
    blocking(&app, move |app| {
        let destination = Path::new(&destination);
        if destination.exists() {
            return Err(ps5pkg_core::Error::msg("that file already exists; choose a new name"));
        }
        ps5pkg_core::fsutil::write_json(destination, &app.db.package(package_id)?.report)
    })
    .await
}

#[tauri::command]
pub async fn export_diagnostics(app: AppState<'_>, destination: String) -> Reply<()> {
    blocking(&app, move |app| diagnostics::export(&app, Path::new(&destination))).await
}

#[tauri::command]
pub async fn about(app: AppState<'_>) -> Reply<Value> {
    Ok(json!({
        "version": ps5pkg_core::APP_VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "data_dir": app.data_dir,
        "engine_limitation": package::ENGINE_LIMITATION,
    }))
}

#[tauri::command]
pub async fn studio(handle: AppHandle, studio: State<'_, Arc<Studio>>, command: String, args: Value) -> Reply<Value> {
    let studio = studio.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        studio.run(&command, &args, &|event, payload| {
            let _ = handle.emit(event, payload);
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}
