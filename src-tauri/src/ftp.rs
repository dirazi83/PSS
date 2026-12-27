//! Tauri commands for the FTP Client page. One connection lives in shared
//! state; every operation runs on a blocking thread and holds the connection
//! lock, so the control channel is never used concurrently.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use studio_ftp::{
    chmod, connect, delete, download, list_dir, mkdir, raw, rename, upload, Entry, FtpOptions,
};
use suppaftp::FtpStream;
use tauri::{Emitter, State};

#[derive(Default)]
pub struct FtpState {
    conn: Mutex<Option<FtpStream>>,
    cancel: AtomicBool,
}

/// Run `f` with the live connection, or error if not connected. Blocking.
fn with_conn<T>(state: &FtpState, f: impl FnOnce(&mut FtpStream) -> anyhow::Result<T>) -> Result<T, String> {
    let mut guard = state.conn.lock().unwrap();
    let ftp = guard.as_mut().ok_or("not connected")?;
    f(ftp).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ftp_connect(state: State<'_, Arc<FtpState>>, options: FtpOptions) -> Result<String, String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        let (stream, welcome) = connect(&options).map_err(|e| e.to_string())?;
        *st.conn.lock().unwrap() = Some(stream);
        Ok(welcome)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_disconnect(state: State<'_, Arc<FtpState>>) -> Result<(), String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        if let Some(mut s) = st.conn.lock().unwrap().take() {
            let _ = s.quit();
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ftp_list(state: State<'_, Arc<FtpState>>, path: String) -> Result<Vec<Entry>, String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| list_dir(ftp, &path)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_mkdir(state: State<'_, Arc<FtpState>>, path: String) -> Result<(), String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| mkdir(ftp, &path)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_delete(state: State<'_, Arc<FtpState>>, path: String, is_dir: bool) -> Result<(), String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| delete(ftp, &path, is_dir)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_rename(state: State<'_, Arc<FtpState>>, src: String, dst: String) -> Result<(), String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| rename(ftp, &src, &dst)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_chmod(state: State<'_, Arc<FtpState>>, mode: String, path: String) -> Result<String, String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| chmod(ftp, &mode, &path)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_raw(state: State<'_, Arc<FtpState>>, command: String) -> Result<String, String> {
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || with_conn(&st, |ftp| raw(ftp, &command)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn ftp_cancel(state: State<'_, Arc<FtpState>>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub async fn ftp_download(
    app: tauri::AppHandle,
    state: State<'_, Arc<FtpState>>,
    remote: String,
    local: String,
) -> Result<(), String> {
    let st = Arc::clone(&state);
    st.cancel.store(false, Ordering::Relaxed);
    let name = remote.rsplit('/').next().unwrap_or(&remote).to_string();
    tokio::task::spawn_blocking(move || {
        with_conn(&st, |ftp| {
            download(
                ftp,
                &remote,
                std::path::Path::new(&local),
                |done, total| {
                    let _ = app.emit("ftp:progress", (name.clone(), done, total));
                },
                &|| st.cancel.load(Ordering::Relaxed),
            )
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ftp_upload(
    app: tauri::AppHandle,
    state: State<'_, Arc<FtpState>>,
    local: String,
    remote: String,
) -> Result<(), String> {
    let st = Arc::clone(&state);
    st.cancel.store(false, Ordering::Relaxed);
    let name = remote.rsplit('/').next().unwrap_or(&remote).to_string();
    tokio::task::spawn_blocking(move || {
        with_conn(&st, |ftp| {
            upload(
                ftp,
                std::path::Path::new(&local),
                &remote,
                |done, total| {
                    let _ = app.emit("ftp:progress", (name.clone(), done, total));
                },
                &|| st.cancel.load(Ordering::Relaxed),
            )
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
