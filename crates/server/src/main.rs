//! Headless HTTP server for PS5PKG: the same `ps5pkg-core` the Tauri shell
//! drives, exposed as a JSON API plus an SSE event stream, and serving the
//! built React frontend. Deploy as a single binary (Docker / TrueNAS app).

mod dispatch;
mod snake;

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use ps5pkg_core::app::{App, Emit};
use serde::Deserialize;
use serde_json::{json, Value};
use studio_core::{config::Config, Studio};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Clone)]
struct ServerState {
    app: Arc<App>,
    studio: Arc<Studio>,
    events: broadcast::Sender<(String, String)>,
}

#[derive(Deserialize)]
struct InvokeRequest {
    command: String,
    #[serde(default)]
    args: Value,
}

#[tokio::main]
async fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let data_dir = std::env::var_os("PS5PKG_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./data"));
    let dist = std::env::var_os("PS5PKG_DIST").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("../dist"));
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080);

    let bind: IpAddr = std::env::var("PS5PKG_BIND").ok().and_then(|b| b.parse().ok()).unwrap_or([0, 0, 0, 0].into());

    // Broadcast every UI event (log, queue-changed, scan-progress, progress)
    // to all connected browsers over SSE.
    let (events, _rx) = broadcast::channel::<(String, String)>(512);
    let emit_tx = events.clone();
    let emit: Emit = Arc::new(move |event: &str, payload: Value| {
        let _ = emit_tx.send((event.to_string(), payload.to_string()));
    });

    let app = match App::open(&data_dir, emit) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("failed to open app at {}: {error:#}", data_dir.display());
            std::process::exit(1);
        }
    };

    let studio = Arc::new(Studio::new(Config::open_default().expect("could not find the settings folder")));
    let index = dist.join("index.html");
    let router = Router::new()
        .route("/api/health", get(health))
        .route("/api/invoke", post(invoke))
        .route("/api/events", get(events_handler))
        .fallback_service(ServeDir::new(&dist).fallback(ServeFile::new(index)))
        .with_state(ServerState { app, studio, events });

    let addr = SocketAddr::new(bind, port);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap_or_else(|e| panic!("could not bind {addr}: {e}"));
    tracing::info!("PS5PKG web UI listening on http://{addr} (data dir {})", data_dir.display());
    axum::serve(listener, router).await.expect("server failed");
}

async fn health() -> &'static str {
    "ok"
}

async fn invoke(State(state): State<ServerState>, Json(body): Json<InvokeRequest>) -> Response {
    let app = state.app.clone();
    let command = body.command;
    let args = snake::snake_keys(&body.args);
    let work = move || match command.as_str() {
        "studio" => state.studio.run(args["command"].as_str().unwrap_or_default(), &args["args"], &|event, payload| {
            drop(state.events.send((event.to_string(), payload.to_string())))
        }),
        _ => dispatch::run(&app, &command, &args),
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(Err(error)) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("{error:#}") }))).into_response()
        }
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("{error}") }))).into_response(),
    }
}

async fn events_handler(
    State(state): State<ServerState>,
) -> Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>> {
    let stream = BroadcastStream::new(state.events.subscribe()).map(|item| match item {
        Ok((event, data)) => Ok(SseEvent::default().event(event).data(data)),
        Err(_) => Ok(SseEvent::default().comment("keepalive")),
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
