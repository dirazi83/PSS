//! Backup-first PS5 backport and packaging logic. No UI code lives here.

pub mod app;
pub mod backport;
pub mod backup;
pub mod cleanup;
pub mod db;
pub mod diagnostics;
pub mod elf;
pub mod engine;
pub mod engine_install;
pub mod fsutil;
pub mod package;
pub mod scanner;
pub mod workspace;

pub use anyhow::{Error, Result};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
