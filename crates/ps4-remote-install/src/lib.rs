//! PS4/PS5 Remote PKG installer + folder HTTP server.
//!
//! Ported from `playstation_studio/ps4_manager/remote_install.py`. Replaces
//! the Python ThreadingHTTPServer + urllib clients with axum + ureq so this
//! runs inside the Tauri Rust process instead of a sidecar Python interpreter.
//!
//! Three install protocols are supported, matching the Python original:
//!
//! * **PS4 Remote PKG Installer** (flatz) — JSON API on port 12800, with
//!   task-progress polling. Install replies use Python-literal syntax
//!   (hex ints like `0x1A2B`), which [`parse_rpi`] normalises to real JSON.
//! * **PS5 · etaHEN DPI v2** — `POST /upload` form on port 12800.
//! * **PS5 · etaHEN DPI v1** — raw-TCP JSON on port 9090.

pub mod client;
pub mod server;

pub use client::{
    install_dpi_v1, install_dpi_v2, install_ps4_rpi, parse_rpi, pkg_alias_url, InstallEvent, InstallMethod,
    InstallResult, DPI_V1_PORT, DPI_V2_PORT, PS4_API_PORT,
};
pub use server::{FolderHttpServer, ServerEvent};
