//! Settings in `~/.playstation_studio/config.json`, the same file and layout the
//! Python app used, so existing settings carry over.

use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Config {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Config {
    /// `PSS_DATA_DIR` overrides the folder.
    pub fn open_default() -> Result<Self> {
        let dir = match std::env::var_os("PSS_DATA_DIR") {
            Some(dir) => dir.into(),
            None => std::env::home_dir().context("no home folder found")?.join(".playstation_studio"),
        };
        Ok(Self::at(dir))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir, lock: Mutex::new(()) }
    }

    fn read(&self) -> Result<Map<String, Value>> {
        let path = self.dir.join("config.json");
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
        };
        match serde_json::from_slice(&text) {
            Ok(Value::Object(map)) => Ok(map),
            // Keep the damaged file: the next save would otherwise erase saved sites and paths.
            _ => {
                fs::copy(&path, self.dir.join("config.damaged.json"))
                    .context("could not back up the damaged settings")?;
                Ok(Map::new())
            }
        }
    }

    pub fn section(&self, name: &str) -> Result<Map<String, Value>> {
        let _guard = self.lock.lock().unwrap();
        Ok(self.read()?.get(name).and_then(Value::as_object).cloned().unwrap_or_default())
    }

    /// Merges `values` into a section; every other key in the file is kept.
    pub fn update(&self, name: &str, values: Map<String, Value>) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut all = self.read()?;
        let section = all.entry(name).or_insert_with(|| Value::Object(Map::new()));
        if !section.is_object() {
            *section = Value::Object(Map::new());
        }
        section.as_object_mut().unwrap().extend(values);

        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("config.tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600); // can hold FTP passwords
        let mut file = options.open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(&all)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, self.dir.join("config.json")).context("could not save settings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_other_settings_and_backs_up_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"ps4":{"folder":"/a","port":9999},"ftp_sites":{"sites":[1]}}"#).unwrap();
        let config = Config::at(dir.path().into());
        config.update("ps4", json!({"folder": "/b"}).as_object().unwrap().clone()).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, json!({"ps4": {"folder": "/b", "port": 9999}, "ftp_sites": {"sites": [1]}}));

        fs::write(&path, "{broken").unwrap();
        config.update("ps4", Map::new()).unwrap();
        assert_eq!(fs::read_to_string(dir.path().join("config.damaged.json")).unwrap(), "{broken");
    }
}
