//! Mirrors `src-tauri/src/commands.rs`: thin argument-passing wrappers over
//! `ps5pkg-core`. Every handler is synchronous and runs on a blocking thread.

use base64::Engine as _;
use ps5pkg_core::app::{App, Spec};
use ps5pkg_core::engine::EngineKind;
use ps5pkg_core::fsutil::Ctx;
use ps5pkg_core::workspace::{self, Restore};
use ps5pkg_core::{backport, diagnostics, package, scanner, Result};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

fn get<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T> {
    let value = args.get(key).ok_or_else(|| anyhow::anyhow!("missing argument `{key}`"))?;
    serde_json::from_value(value.clone()).map_err(|e| anyhow::anyhow!("argument `{key}`: {e}"))
}

pub fn run(app: &Arc<App>, command: &str, args: &Value) -> Result<Value> {
    match command {
        "get_settings" => Ok(json!(app.settings())),

        "save_settings" => {
            let settings = get::<ps5pkg_core::app::Settings>(args, "settings")?;
            app.save_settings(settings)?;
            Ok(json!(null))
        }

        "engine_status" => {
            let kind: Option<EngineKind> = get(args, "kind")?;
            let status = app.engine_for(kind).and_then(|engine| {
                let info = engine.info(&Ctx::silent())?;
                Ok(json!({ "available": true, "kind": engine.kind, "path": engine.path, "info": info }))
            });
            Ok(status.unwrap_or_else(|e| json!({ "available": false, "error": format!("{e:#}") })))
        }

        "add_folders" => {
            let paths = get::<Vec<String>>(args, "paths")?;
            let mut all = ps5pkg_core::app::AddResult::default();
            for path in paths {
                match app.add_folder(Path::new(&path), &app.scan_ctx()) {
                    Ok(result) => {
                        all.added.extend(result.added);
                        all.errors.extend(result.errors);
                    }
                    Err(error) => all.errors.push(format!("{path}: {error:#}")),
                }
            }
            Ok(json!(all))
        }

        "library" => Ok(json!(app.library()?)),

        "rescan" => {
            let game_id = get::<i64>(args, "game_id")?;
            app.rescan(game_id, &app.scan_ctx())?;
            Ok(json!(null))
        }

        "remove_game" => {
            let game_id = get::<i64>(args, "game_id")?;
            app.db.remove_game(game_id)?;
            Ok(json!(null))
        }

        "game_icon" => {
            let game_id = get::<i64>(args, "game_id")?;
            let game = app.db.game(game_id)?;
            let icon = scanner::icon(Path::new(&game.info.path))
                .map(|png| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)));
            Ok(json!(icon))
        }

        "workspace_view" => {
            let game_id = get::<i64>(args, "game_id")?;
            Ok(app.workspace_view(game_id)?)
        }

        "changes" => {
            let game_id = get::<i64>(args, "game_id")?;
            let full = get::<bool>(args, "full")?;
            let dirs = app.dirs(&app.db.game(game_id)?);
            Ok(json!(workspace::open(&dirs)?.diff(full, &Ctx::silent())?))
        }

        "compare_file" => {
            let game_id = get::<i64>(args, "game_id")?;
            let path = get::<String>(args, "path")?;
            let dirs = app.dirs(&app.db.game(game_id)?);
            Ok(json!(workspace::open(&dirs)?.compare(&path, &Ctx::silent())?))
        }

        "backport_plan" => {
            let game_id = get::<i64>(args, "game_id")?;
            let target_sdk = get::<u8>(args, "target_sdk")?;
            let game = app.db.game(game_id)?;
            let dirs = app.dirs(&game);
            let (root, from) = if workspace::exists(&dirs) {
                (workspace::open(&dirs)?.files(), "working copy")
            } else {
                (game.info.path.clone().into(), "original folder (read only)")
            };
            Ok(json!({ "from": from, "plan": backport::plan(&root, target_sdk)? }))
        }

        "restore_preview" => {
            let game_id = get::<i64>(args, "game_id")?;
            let restore = get::<Restore>(args, "restore")?;
            let dirs = app.dirs(&app.db.game(game_id)?);
            Ok(json!(workspace::open(&dirs)?.preview(&restore, &Ctx::silent())?))
        }

        "package_preflight" => {
            let game_id = get::<i64>(args, "game_id")?;
            let options = get::<package::Options>(args, "options")?;
            let game = app.db.game(game_id)?;
            Ok(json!(package::preflight(
                &app.dirs(&game),
                Path::new(&game.info.path),
                &options,
                &app.engine_for(options.engine),
                &app.signer(),
                &Ctx::silent(),
            )?))
        }

        "cleanup_preview" => {
            let game_id = get::<i64>(args, "game_id")?;
            Ok(json!(app.cleanup_plan(game_id, None, &Ctx::silent())?))
        }

        "enqueue" => {
            let game_ids = get::<Vec<i64>>(args, "game_ids")?;
            let spec = get::<Spec>(args, "spec")?;
            let ids = game_ids.into_iter().map(|id| app.enqueue(id, spec.clone())).collect::<Result<Vec<_>>>()?;
            Ok(json!(ids))
        }

        "jobs" => {
            let mut jobs = app.db.jobs(200)?;
            // Passcodes stay in the database for retries but are not sent to the browser.
            for job in &mut jobs {
                if let Some(passcode) = job.spec.pointer_mut("/options/passcode") {
                    *passcode = Value::Null;
                }
                if let Some(passcode) = job.spec.get_mut("passcode") {
                    *passcode = Value::Null;
                }
            }
            Ok(json!({ "paused": app.is_paused(), "jobs": jobs }))
        }

        "cancel_job" => {
            let job_id = get::<i64>(args, "job_id")?;
            app.cancel(job_id)?;
            Ok(json!(null))
        }

        "cancel_all_jobs" => Ok(json!(app.cancel_all()?)),

        "reset_settings" => {
            app.save_settings(ps5pkg_core::app::Settings::default())?;
            Ok(json!(null))
        }

        "retry_job" => {
            let job_id = get::<i64>(args, "job_id")?;
            Ok(json!(app.retry(job_id)?))
        }

        "set_paused" => {
            let paused = get::<bool>(args, "paused")?;
            app.set_paused(paused);
            Ok(json!(null))
        }

        "clear_history" => {
            app.db.clear_history()?;
            Ok(json!(null))
        }

        "dashboard" => Ok(app.dashboard()?),

        "logs" => {
            let title_id = get::<String>(args, "title_id")?;
            let operation = get::<String>(args, "operation")?;
            let search = get::<String>(args, "search")?;
            let errors_only = get::<bool>(args, "errors_only")?;
            Ok(json!(app.db.logs(&title_id, &operation, &search, errors_only, 1000)?))
        }

        "packages" => Ok(json!(app.db.packages()?)),

        "set_console_result" => {
            let package_id = get::<i64>(args, "package_id")?;
            let status = get::<String>(args, "status")?;
            let note = get::<String>(args, "note")?;
            if !["not_tested", "works", "fails"].contains(&status.as_str()) {
                return Err(ps5pkg_core::Error::msg("unknown console status"));
            }
            app.db.set_console_status(package_id, &status, &note)?;
            Ok(json!(null))
        }

        "inspect_package" => {
            let package_id = get::<i64>(args, "package_id")?;
            let found = app.db.package(package_id)?;
            let passcode = package::Options::default().passcode();
            Ok(app.engine_of(&found)?.inspect(Path::new(&found.path), &passcode, &Ctx::silent())?)
        }

        "export_report" => {
            let package_id = get::<i64>(args, "package_id")?;
            let destination = get::<String>(args, "destination")?;
            let destination = Path::new(&destination);
            if destination.exists() {
                return Err(ps5pkg_core::Error::msg("that file already exists; choose a new name"));
            }
            ps5pkg_core::fsutil::write_json(destination, &app.db.package(package_id)?.report)?;
            Ok(json!(null))
        }

        "export_diagnostics" => {
            let destination = get::<String>(args, "destination")?;
            diagnostics::export(app, Path::new(&destination))?;
            Ok(json!(null))
        }

        "about" => Ok(json!({
            "version": ps5pkg_core::APP_VERSION,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "data_dir": app.data_dir,
            "engine_limitation": package::ENGINE_LIMITATION,
        })),

        other => Err(anyhow::anyhow!("unknown command `{other}`")),
    }
}
