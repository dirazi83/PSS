//! PlayStation Studio features. No UI code lives here.

pub mod config;
pub mod pkg;
pub mod rename;

pub use anyhow::{Error, Result};

use base64::Engine as _;
use ps5pkg_ps4_remote_install::{check, discover, InstallMethod, Installer};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|e| Error::msg(format!("{key}: {e}")))
}

fn console(args: &Value) -> Result<(InstallMethod, SocketAddr)> {
    let method: InstallMethod = arg(args, "method")?;
    let ip = arg::<String>(args, "ip")?.trim().parse::<IpAddr>();
    let ip = ip.map_err(|_| Error::msg("Enter the console's IP address, for example 192.168.1.20."))?;
    Ok((method, SocketAddr::new(ip, method.port())))
}

pub struct Studio {
    config: config::Config,
    /// The scan allowed to run; starting another one, or 0, stops it.
    scan: AtomicU64,
    installer: Installer,
}

impl Studio {
    pub fn new(config: config::Config) -> Self {
        Self { config, scan: AtomicU64::new(0), installer: Installer::default() }
    }

    /// The one command table behind both the desktop app and the web server. Blocks.
    pub fn run(&self, command: &str, args: &Value, emit: &dyn Fn(&str, Value)) -> Result<Value> {
        Ok(match command {
            "config_get" => json!(self.config.section(&arg::<String>(args, "section")?)?),
            "config_set" => {
                self.config.update(&arg::<String>(args, "section")?, arg::<Map<String, Value>>(args, "values")?)?;
                Value::Null
            }
            "pkg_scan" => {
                let (id, paths) = (arg::<u64>(args, "id")?, arg::<Vec<PathBuf>>(args, "paths")?);
                self.scan.store(id, Ordering::Relaxed);
                let mut packages = Vec::new();
                let result = pkg::scan(
                    &paths,
                    || self.scan.load(Ordering::Relaxed) != id,
                    |info| {
                        packages.push(info);
                        emit("pkg-scan", json!({ "id": id, "found": packages.len() }));
                    },
                );
                json!({ "packages": packages, "skipped": result.skipped, "cancelled": result.cancelled })
            }
            "pkg_scan_cancel" => {
                self.scan.store(0, Ordering::Relaxed);
                Value::Null
            }
            "pkg_cover" => json!(pkg::cover(Path::new(&arg::<String>(args, "path")?))
                .map(|png| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))),
            "rename_plan" => json!(rename::plan(
                &arg::<Vec<pkg::PkgInfo>>(args, "packages")?,
                &arg::<String>(args, "template")?,
                arg(args, "dashes")?
            )),
            "rename_apply" => json!(rename::apply(&arg::<Vec<rename::Rename>>(args, "items")?)),
            "csv_export" => {
                rename::write_csv(
                    Path::new(&arg::<String>(args, "destination")?),
                    &arg::<Vec<Vec<String>>>(args, "rows")?,
                )?;
                Value::Null
            }
            "console_detect" => json!(discover()?),
            "install_check" => {
                check(console(args)?.1)?;
                Value::Null
            }
            "install" => {
                let (method, address) = console(args)?;
                json!(self.installer.run(method, address, &arg::<Vec<PathBuf>>(args, "paths")?, &|update| {
                    emit("pkg-install", json!(update))
                })?)
            }
            "install_stop" => {
                self.installer.stop();
                Value::Null
            }
            other => anyhow::bail!("unknown command `{other}`"),
        })
    }
}
