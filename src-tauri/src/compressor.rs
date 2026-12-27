//! Tauri commands for the PS5 Compressor page. The heavy lifting is done by the
//! external `mkpfs` tool (run as a subprocess); this module builds the command,
//! streams its stderr progress to the UI, and can cancel a running pack.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use studio_compressor::{
    build_pack_args, build_unpack_args, find_game_dirs, resolve_actual_output, GameDir, PackSettings,
};
use tauri::{Emitter, State};

#[derive(Default)]
pub struct CompressorState {
    child: Mutex<Option<Arc<Mutex<Child>>>>,
    cancelled: AtomicBool,
}

/// Where to find `mkpfs`: a Python interpreter plus the folder that contains the
/// `mkpfs` package (added to PYTHONPATH). Both optional; sensible defaults.
fn mkpfs_command(python: &Option<String>, mkpfs_root: &Option<String>) -> Command {
    let mut cmd = Command::new(python.clone().unwrap_or_else(|| "python3".into()));
    cmd.args(["-m", "mkpfs"]);
    let root = mkpfs_root.clone().filter(|r| !r.is_empty()).or_else(|| std::env::var("MKPFS_ROOT").ok());
    if let Some(root) = root {
        cmd.env("PYTHONPATH", root);
    }
    cmd
}

#[tauri::command]
pub async fn compress_scan(roots: Vec<String>, max_depth: Option<usize>) -> Vec<GameDir> {
    let depth = max_depth.unwrap_or(3);
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for root in roots {
            for g in find_game_dirs(std::path::Path::new(&root), depth) {
                if seen.insert(g.source_dir.clone()) {
                    out.push(g);
                }
            }
        }
        out
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub fn compress_cancel(state: State<'_, Arc<CompressorState>>) {
    state.cancelled.store(true, Ordering::Relaxed);
    if let Some(child) = state.child.lock().unwrap().clone() {
        let _ = child.lock().unwrap().kill();
    }
}

/// Pack one game dump. `index` just tags the progress events so a batching UI
/// can tell rows apart. Returns the path mkpfs actually wrote.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn compress_pack(
    app: tauri::AppHandle,
    state: State<'_, Arc<CompressorState>>,
    index: u32,
    source: String,
    output: String,
    settings: PackSettings,
    python: Option<String>,
    mkpfs_root: Option<String>,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    let args = build_pack_args(&source, &output, &settings);
    run(app, st, index, mkpfs_command(&python, &mkpfs_root), args, move || resolve_actual_output(&output)).await
}

#[tauri::command]
pub async fn compress_unpack(
    app: tauri::AppHandle,
    state: State<'_, Arc<CompressorState>>,
    index: u32,
    image: String,
    out_dir: String,
    python: Option<String>,
    mkpfs_root: Option<String>,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    let args = build_unpack_args(&image, &out_dir);
    run(app, st, index, mkpfs_command(&python, &mkpfs_root), args, move || out_dir.clone()).await
}

async fn run(
    app: tauri::AppHandle,
    state: Arc<CompressorState>,
    index: u32,
    mut cmd: Command,
    args: Vec<String>,
    ok_path: impl FnOnce() -> String + Send + 'static,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        state.cancelled.store(false, Ordering::Relaxed);
        cmd.args(&args).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not run mkpfs ({e}). Set the Python path and MkPFS folder in the page."))?;
        let stderr = child.stderr.take().expect("stderr piped");
        let child = Arc::new(Mutex::new(child));
        *state.child.lock().unwrap() = Some(Arc::clone(&child));

        let mut tail: Vec<String> = Vec::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some((percent, phase)) = studio_compressor::parse_progress(&line) {
                let _ = app.emit("compress:progress", (index, percent, phase));
            } else if !line.trim().is_empty() {
                let _ = app.emit("compress:log", (index, line.clone()));
                tail.push(line);
                if tail.len() > 12 {
                    tail.remove(0);
                }
            }
        }
        let status = child.lock().unwrap().wait().map_err(|e| e.to_string())?;
        *state.child.lock().unwrap() = None;

        if state.cancelled.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if !status.success() {
            return Err(if tail.is_empty() { format!("mkpfs exited with {status}") } else { tail.join("\n") });
        }
        Ok(ok_path())
    })
    .await
    .map_err(|e| e.to_string())?
}
