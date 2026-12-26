//! A ZIP of logs and manifests for troubleshooting. No game files, no passcodes,
//! and the home folder is written as `~`.

use crate::app::App;
use crate::fsutil;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

fn redact(value: &mut Value, home: &str) {
    match value {
        Value::String(s) if home.len() > 1 => *s = s.replace(home, "~"),
        Value::Array(items) => items.iter_mut().for_each(|v| redact(v, home)),
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "passcode" {
                    *v = json!("<redacted>");
                } else {
                    redact(v, home);
                }
            }
        }
        _ => {}
    }
}

pub fn export(app: &App, destination: &Path) -> Result<()> {
    if destination.exists() {
        bail!("{} already exists", destination.display());
    }
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let settings = app.settings();
    let engine = app.engine_for(None).map(|e| e.path.display().to_string()).unwrap_or_else(|e| format!("{e:#}"));
    let mut documents: Vec<(String, Value)> = vec![
        (
            "info.json".into(),
            json!({
                "app_version": crate::APP_VERSION, "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
                "created_at": fsutil::now(), "engine": engine,
            }),
        ),
        ("settings.json".into(), serde_json::to_value(&settings)?),
        ("jobs.json".into(), serde_json::to_value(app.db.jobs(2000)?)?),
        ("logs.json".into(), serde_json::to_value(app.db.logs("", "", "", false, 20_000)?)?),
        ("packages.json".into(), serde_json::to_value(app.db.packages()?)?),
    ];
    let mut seen = BTreeSet::new();
    for game in app.db.games()? {
        let root = app.dirs(&game).root;
        if !seen.insert(root.clone()) {
            continue;
        }
        for entry in WalkDir::new(&root).max_depth(4).into_iter().flatten() {
            let name = entry.file_name().to_string_lossy();
            let relative = entry.path().strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
            let in_files = relative.split('/').any(|p| p == "files");
            let wanted = matches!(
                name.as_ref(),
                "state.json" | "snapshot.json" | "backup-manifest.json" | "backport-report.json"
            );
            if entry.file_type().is_file() && wanted && !in_files {
                let label = format!("games/{}-{}/{relative}", game.key, game.id);
                match fsutil::read_json::<Value>(entry.path()) {
                    Ok(value) => documents.push((label, value)),
                    Err(error) => documents.push((format!("{label}.error"), json!(format!("{error:#}")))),
                }
            }
        }
    }
    fsutil::replace_with(destination, |temp| {
        let mut zip = zip::ZipWriter::new(File::create_new(temp)?);
        for (name, mut value) in documents {
            redact(&mut value, &home);
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(&serde_json::to_vec_pretty(&value)?)?;
        }
        zip.finish()?;
        Ok(())
    })?;
    fs::metadata(destination)?;
    Ok(())
}
