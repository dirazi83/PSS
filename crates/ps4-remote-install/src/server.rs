//! Folder HTTP server — serves packages to the console over HTTP/1.1 with
//! Range support, and keeps a byte-counter per-file so a UI can draw a
//! download bar as the PS5 streams a `.pkg` from us.
//!
//! Ported from `playstation_studio/ps4_manager/remote_install.py`
//! (`FolderHttpServer` / `ExploitHost`). Packages are shared one by one as
//! `/p/<hex>.pkg`: flatz' installer unescapes a URL before handing it to
//! `sceHttp`, so spaces / `()` / `{}` / `™` in it would never parse.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    response::Response,
    routing::get,
    Router,
};
use serde::Serialize;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, Mutex};

const CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerEvent {
    /// Server bound and is ready to accept requests.
    Listening { port: u16 },
    /// Per-file byte-progress, emitted every ~1 MB served.
    Progress { rel: String, sent: u64, total: u64 },
    /// A file finished streaming to the console.
    Completed { rel: String },
    /// One raw request line for the UI log.
    Request(String),
}

#[derive(Clone)]
struct AppState {
    root: Option<Arc<PathBuf>>,
    /// Packages the console may fetch, by URL path.
    shared: Arc<std::sync::Mutex<HashMap<String, PathBuf>>>,
    served: Arc<Mutex<HashMap<String, u64>>>,
    last_emit: Arc<Mutex<HashMap<String, u64>>>,
    done: Arc<Mutex<std::collections::HashSet<String>>>,
    events: broadcast::Sender<ServerEvent>,
}

/// One-shot HTTP server. Spawned onto the tokio runtime; call
/// [`FolderHttpServer::shutdown`] to stop.
pub struct FolderHttpServer {
    pub events: broadcast::Receiver<ServerEvent>,
    pub port: u16,
    state: AppState,
    stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<tokio::task::JoinHandle<Result<()>>>,
}

impl FolderHttpServer {
    /// Start serving `directory`, if any, on `port`. Resolves once the TCP listener
    /// is bound; errors inside the accept loop are reported via a future
    /// dropped-receiver.
    pub async fn start(directory: Option<PathBuf>, port: u16) -> Result<Self> {
        if let Some(folder) = directory.as_ref().filter(|folder| !folder.is_dir()) {
            anyhow::bail!("Folder does not exist: {}", folder.display());
        }
        let listener = TcpListener::bind(("0.0.0.0", port)).await?;
        let actual = listener.local_addr()?.port();
        let (events_tx, events_rx) = broadcast::channel::<ServerEvent>(256);
        let state = AppState {
            root: directory.map(Arc::new),
            shared: Default::default(),
            served: Default::default(),
            last_emit: Default::default(),
            done: Default::default(),
            events: events_tx.clone(),
        };
        let app: Router = Router::new()
            // Keep the alias in the path even though axum won't take `.pkg`
            // in the same segment as `{token}`: the fallback picks it up.
            .fallback(get(serve_fallback))
            .with_state(state.clone());
        let _ = events_tx.send(ServerEvent::Listening { port: actual });

        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stop_rx.await;
                })
                .await?;
            Ok(())
        });

        Ok(Self { events: events_rx, port: actual, state, stop_tx: Some(stop_tx), handle: Some(handle) })
    }

    /// Lets the console fetch this one file and returns its URL path, which is the
    /// same every time so a console can resume. Blocks; do not call from async code.
    pub fn share(&self, path: &Path) -> String {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let url = format!("/p/{:016x}.pkg", hasher.finish());
        self.state.served.blocking_lock().remove(&url);
        self.state.last_emit.blocking_lock().remove(&url);
        self.state.done.blocking_lock().remove(&url);
        self.state.shared.lock().unwrap().insert(url.clone(), path.to_owned());
        url
    }

    /// Bytes sent so far for a URL path from [`Self::share`]. Blocks like it.
    pub fn sent(&self, url: &str) -> u64 {
        self.state.served.blocking_lock().get(url).copied().unwrap_or(0)
    }

    /// Ask the server to stop; awaits the task. Idempotent.
    pub async fn shutdown(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.await;
        }
    }
}

async fn serve_fallback(State(state): State<AppState>, uri: Uri, headers: HeaderMap) -> Response {
    let raw = urlencoding::decode(uri.path()).map(|s| s.into_owned()).unwrap_or_default();
    let shared = state.shared.lock().unwrap().get(&raw).cloned();
    if let Some(path) = shared {
        return serve_file(&state, &path, &raw, &headers, &uri).await;
    }
    let Some(root) = &state.root else { return not_found(&state, &uri) };
    let base = match tokio::fs::canonicalize(&**root).await {
        Ok(b) => b,
        Err(_) => return not_found(&state, &uri),
    };
    let mut candidate = base.clone();
    for part in raw.trim_start_matches('/').split('/') {
        if part == ".." {
            return not_found(&state, &uri);
        }
        if !part.is_empty() {
            candidate.push(part);
        }
    }
    if candidate.is_dir() {
        candidate.push("index.html");
    }
    let Ok(real) = tokio::fs::canonicalize(&candidate).await else {
        return not_found(&state, &uri);
    };
    if !real.starts_with(&base) {
        return not_found(&state, &uri);
    }
    serve_file(&state, &real, &raw, &headers, &uri).await
}

fn not_found(state: &AppState, uri: &Uri) -> Response {
    let _ = state.events.send(ServerEvent::Request(format!("404 {uri}")));
    Response::builder().status(StatusCode::NOT_FOUND).body(Body::from("File not found")).unwrap()
}

async fn serve_file(state: &AppState, path: &Path, rel: &str, headers: &HeaderMap, uri: &Uri) -> Response {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return not_found(state, uri);
    };
    if !meta.is_file() {
        return not_found(state, uri);
    }
    let total = meta.len();
    let ctype = guess_mime(path);

    // Parse Range: bytes=start-end
    let (start, end, partial) = match parse_range(headers, total) {
        Ok(v) => v,
        Err(ParseRangeErr::Unsatisfiable) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header("Content-Range", format!("bytes */{total}"))
                .header("Connection", "close")
                .body(Body::empty())
                .unwrap();
        }
    };
    let length = end - start + 1;
    let _ = state.events.send(ServerEvent::Request(format!(
        "{} {rel} {}-{}/{total}",
        if partial { "GET 206" } else { "GET 200" },
        start,
        end,
    )));

    let mut file = match File::open(path).await {
        Ok(f) => f,
        Err(_) => return not_found(state, uri),
    };
    let _ = file.seek(SeekFrom::Start(start)).await;

    // Stream body with per-chunk progress emission.
    let rel = rel.to_string();
    let events = state.events.clone();
    let served = state.served.clone();
    let last_emit = state.last_emit.clone();
    let done = state.done.clone();
    let stream = async_stream::stream! {
        let mut remaining = length;
        let mut buf = vec![0u8; CHUNK];
        while remaining > 0 {
            let want = CHUNK.min(remaining as usize);
            let n = match file.read(&mut buf[..want]).await {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => break,
            };
            remaining -= n as u64;

            // Progress accounting — mirror the Python every-1MB throttle.
            let mut s = served.lock().await;
            let served_now = *s.get(&rel).unwrap_or(&0) + n as u64;
            s.insert(rel.clone(), served_now);
            drop(s);
            let mut le = last_emit.lock().await;
            let last = *le.get(&rel).unwrap_or(&0);
            let emit_prog = served_now - last >= 1_000_000;
            if emit_prog {
                le.insert(rel.clone(), served_now);
            }
            drop(le);
            if emit_prog {
                let _ = events.send(ServerEvent::Progress {
                    rel: rel.clone(),
                    sent: served_now.min(total),
                    total,
                });
            }
            let mut d = done.lock().await;
            let finished = total > 0 && served_now >= total && !d.contains(&rel);
            if finished {
                d.insert(rel.clone());
            }
            drop(d);
            if finished {
                let _ = events.send(ServerEvent::Progress {
                    rel: rel.clone(),
                    sent: total,
                    total,
                });
                let _ = events.send(ServerEvent::Completed { rel: rel.clone() });
            }

            yield Ok::<_, std::io::Error>(axum::body::Bytes::copy_from_slice(&buf[..n]));
        }
    };

    let body = Body::from_stream(stream);
    let status = if partial { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
    let mut resp = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, HeaderValue::from_str(ctype).unwrap())
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .body(body)
        .unwrap();
    if partial {
        resp.headers_mut()
            .insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")).unwrap());
    } else {
        // Matches the Python behaviour: force the connection closed after a
        // full-file 200 so the console can safely abandon the response
        // mid-stream without desyncing the next request.
        resp.headers_mut().insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    resp
}

#[derive(Debug)]
enum ParseRangeErr {
    Unsatisfiable,
}

/// Returns `(start, end_inclusive, partial)`.
fn parse_range(headers: &HeaderMap, total: u64) -> Result<(u64, u64, bool), ParseRangeErr> {
    let Some(v) = headers.get(header::RANGE) else {
        return Ok((0, total.saturating_sub(1), false));
    };
    let Ok(s) = v.to_str() else {
        return Err(ParseRangeErr::Unsatisfiable);
    };
    let Some(rest) = s.strip_prefix("bytes=") else {
        return Err(ParseRangeErr::Unsatisfiable);
    };
    let (first, last) = rest.split_once('-').ok_or(ParseRangeErr::Unsatisfiable)?;
    let (start, end): (u64, u64) = match (first, last) {
        ("", last) => {
            let n: u64 = last.parse().map_err(|_| ParseRangeErr::Unsatisfiable)?;
            (total.saturating_sub(n), total.saturating_sub(1))
        }
        (first, "") => {
            let n: u64 = first.parse().map_err(|_| ParseRangeErr::Unsatisfiable)?;
            (n, total.saturating_sub(1))
        }
        (first, last) => {
            let a: u64 = first.parse().map_err(|_| ParseRangeErr::Unsatisfiable)?;
            let b: u64 = last.parse().map_err(|_| ParseRangeErr::Unsatisfiable)?;
            (a, b.min(total.saturating_sub(1)))
        }
    };
    if start > end || start >= total {
        return Err(ParseRangeErr::Unsatisfiable);
    }
    // silence Bound import warning if cross-crate paths change
    let _ = Bound::<u64>::Unbounded;
    Ok((start, end, true))
}

fn guess_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "pkg" => "application/octet-stream",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "application/javascript",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_range_simple() {
        let mut h = HeaderMap::new();
        h.insert(header::RANGE, "bytes=0-99".parse().unwrap());
        let (s, e, p) = parse_range(&h, 1000).unwrap();
        assert_eq!((s, e, p), (0, 99, true));
    }

    #[test]
    fn parse_range_suffix() {
        let mut h = HeaderMap::new();
        h.insert(header::RANGE, "bytes=-50".parse().unwrap());
        let (s, e, p) = parse_range(&h, 1000).unwrap();
        assert_eq!((s, e, p), (950, 999, true));
    }

    #[test]
    fn parse_range_open_end() {
        let mut h = HeaderMap::new();
        h.insert(header::RANGE, "bytes=500-".parse().unwrap());
        let (s, e, p) = parse_range(&h, 1000).unwrap();
        assert_eq!((s, e, p), (500, 999, true));
    }

    #[test]
    fn parse_range_unsatisfiable() {
        let mut h = HeaderMap::new();
        h.insert(header::RANGE, "bytes=5000-6000".parse().unwrap());
        assert!(matches!(parse_range(&h, 1000), Err(ParseRangeErr::Unsatisfiable)));
    }

    #[test]
    fn parse_range_no_header_returns_full() {
        let h = HeaderMap::new();
        let (s, e, p) = parse_range(&h, 1000).unwrap();
        assert_eq!((s, e, p), (0, 999, false));
    }
}
