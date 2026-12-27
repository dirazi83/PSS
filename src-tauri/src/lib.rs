mod commands;
mod compressor;
mod exploit_host;
mod ftp;

use ps5pkg_core::app::App;
use std::path::PathBuf;
use std::sync::Arc;
use studio_core::{config::Config, Studio};
use tauri::{Emitter, Manager};

/// Portable mode keeps settings and the database beside the executable: create a
/// file named `portable.txt` there, or set `PS5PKG_DATA_DIR`.
fn data_dir(handle: &tauri::AppHandle) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(dir) = std::env::var_os("PS5PKG_DATA_DIR") {
        return Ok(dir.into());
    }
    if let Some(folder) = std::env::current_exe()?.parent() {
        if folder.join("portable.txt").is_file() {
            return Ok(folder.join("data"));
        }
    }
    Ok(handle.path().app_data_dir()?)
}

pub fn run() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|tauri_app| {
            let handle = tauri_app.handle().clone();
            let dir = data_dir(&handle)?;
            let app = App::open(
                &dir,
                Arc::new(move |event, payload| {
                    if let Err(error) = handle.emit(event, payload) {
                        tracing::warn!("could not send {event} to the window: {error}");
                    }
                }),
            )?;
            tauri_app.manage(app);
            tauri_app.manage(Arc::new(Studio::new(Config::open_default()?)));
            tauri_app.manage(exploit_host::ExploitHostState::default());
            tauri_app.manage(std::sync::Arc::new(ftp::FtpState::default()));
            tauri_app.manage(std::sync::Arc::new(compressor::CompressorState::default()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::engine_status,
            commands::add_folders,
            commands::library,
            commands::rescan,
            commands::remove_game,
            commands::game_icon,
            commands::workspace_view,
            commands::changes,
            commands::compare_file,
            commands::backport_plan,
            commands::restore_preview,
            commands::package_preflight,
            commands::cleanup_preview,
            commands::enqueue,
            commands::jobs,
            commands::cancel_job,
            commands::retry_job,
            commands::cancel_all_jobs,
            commands::reset_settings,
            commands::set_paused,
            commands::clear_history,
            commands::dashboard,
            commands::logs,
            commands::packages,
            commands::set_console_result,
            commands::inspect_package,
            commands::export_diagnostics,
            commands::export_report,
            commands::about,
            commands::studio,
            exploit_host::eh_discover_hosts,
            exploit_host::eh_check_bundle_update,
            exploit_host::eh_download_bundle,
            exploit_host::eh_download_autoloader,
            exploit_host::eh_dns_start,
            exploit_host::eh_dns_stop,
            exploit_host::eh_dns_load_records,
            exploit_host::eh_dns_compile_records,
            exploit_host::eh_http_start,
            exploit_host::eh_http_stop,
            exploit_host::eh_install,
            exploit_host::eh_pkg_alias_url,
            ftp::ftp_connect,
            ftp::ftp_disconnect,
            ftp::ftp_list,
            ftp::ftp_mkdir,
            ftp::ftp_delete,
            ftp::ftp_rename,
            ftp::ftp_chmod,
            ftp::ftp_raw,
            ftp::ftp_cancel,
            ftp::ftp_download,
            ftp::ftp_upload,
            compressor::compress_scan,
            compressor::compress_pack,
            compressor::compress_unpack,
            compressor::compress_cancel,
        ])
        .run(tauri::generate_context!())
        .expect("the application could not start");
}
