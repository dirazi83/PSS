//! PS4/PS5 remote package installer + folder HTTP server, ported from
//! `playstation_studio/ps4_manager/remote_install.py`. The console is told a URL
//! and downloads the package from [`FolderHttpServer`].
//!
//! Three install protocols are supported:
//!
//! * **PS4 Remote PKG Installer** (flatz) — JSON API on port 12800, with
//!   task-progress polling. Install replies use Python-literal syntax
//!   (hex ints like `0x1A2B`), which [`parse_rpi`] normalises to real JSON.
//! * **PS5 · etaHEN DPI v2** — `POST /upload` form on port 12800.
//! * **PS5 · etaHEN DPI v1** — raw-TCP JSON on port 9090.

pub mod client;
pub mod discover;
pub mod queue;
pub mod server;

pub use client::{check, parse_rpi, InstallMethod};
pub use discover::discover;
pub use queue::Installer;
pub use server::{FolderHttpServer, ServerEvent};
