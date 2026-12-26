//! SQLite store for the library, jobs, logs and packages. Backups and working
//! copies are described by their own manifests and do not depend on this file.

use crate::package::Report;
use crate::scanner::GameInfo;
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// Applied in order; `user_version` records how many have run. Never edit one.
const MIGRATIONS: &[&str] = &["
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE games (
    id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, key TEXT NOT NULL,
    info TEXT NOT NULL, added_at TEXT NOT NULL, scanned_at TEXT NOT NULL);
CREATE TABLE jobs (
    id INTEGER PRIMARY KEY, game_id INTEGER NOT NULL, key TEXT NOT NULL, kind TEXT NOT NULL,
    spec TEXT NOT NULL, status TEXT NOT NULL, message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL, started_at TEXT, finished_at TEXT, result TEXT, error TEXT);
CREATE TABLE logs (
    id INTEGER PRIMARY KEY, timestamp TEXT NOT NULL, title_id TEXT NOT NULL, operation_id TEXT NOT NULL,
    operation_type TEXT NOT NULL, source TEXT NOT NULL, destination TEXT NOT NULL,
    status TEXT NOT NULL, message TEXT NOT NULL);
CREATE TABLE packages (
    id INTEGER PRIMARY KEY, game_id INTEGER NOT NULL, key TEXT NOT NULL, path TEXT NOT NULL,
    size INTEGER NOT NULL, sha256 TEXT NOT NULL, built_at TEXT NOT NULL, report TEXT NOT NULL,
    console_status TEXT NOT NULL DEFAULT 'not_tested', console_note TEXT NOT NULL DEFAULT '');
"];

#[derive(Debug, Clone, Serialize)]
pub struct Game {
    pub id: i64,
    pub key: String,
    pub added_at: String,
    pub scanned_at: String,
    pub info: GameInfo,
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: i64,
    pub game_id: i64,
    pub key: String,
    pub kind: String,
    pub spec: Value,
    pub status: String,
    pub message: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub result: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub title_id: String,
    pub operation_id: String,
    pub operation_type: String,
    pub source: String,
    pub destination: String,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Package {
    pub id: i64,
    pub game_id: i64,
    pub key: String,
    pub path: String,
    pub size: i64,
    pub sha256: String,
    pub built_at: String,
    pub report: Value,
    pub console_status: String,
    pub console_note: String,
    /// Whether the file is still on disk.
    pub exists: bool,
}

pub struct Db(Mutex<Connection>);

fn json(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn game_row(row: &Row) -> rusqlite::Result<(i64, String, String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
}

fn job_row(row: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        game_id: row.get(1)?,
        key: row.get(2)?,
        kind: row.get(3)?,
        spec: json(row.get(4)?),
        status: row.get(5)?,
        message: row.get(6)?,
        created_at: row.get(7)?,
        started_at: row.get(8)?,
        finished_at: row.get(9)?,
        result: row.get::<_, Option<String>>(10)?.map(json),
        error: row.get(11)?,
    })
}

const JOB: &str =
    "SELECT id,game_id,key,kind,spec,status,message,created_at,started_at,finished_at,result,error FROM jobs";
const GAME: &str = "SELECT id,key,added_at,scanned_at,info FROM games";

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let done: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if done > MIGRATIONS.len() as i64 {
            return Err(anyhow!("the database was created by a newer version of this application"));
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(done as usize) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", index as i64 + 1)?;
            transaction.commit()?;
        }
        Ok(Db(Mutex::new(connection)))
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic elsewhere cannot leave SQLite itself inconsistent.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.lock().query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            [key, value],
        )?;
        Ok(())
    }

    pub fn upsert_game(&self, key: &str, info: &GameInfo, now: &str) -> Result<i64> {
        Ok(self.lock().query_row(
            "INSERT INTO games(path,key,info,added_at,scanned_at) VALUES(?1,?2,?3,?4,?4)
             ON CONFLICT(path) DO UPDATE SET key=?2, info=?3, scanned_at=?4 RETURNING id",
            params![info.path, key, serde_json::to_string(info)?, now],
            |r| r.get(0),
        )?)
    }

    pub fn games(&self) -> Result<Vec<Game>> {
        let connection = self.lock();
        let mut statement = connection.prepare(&format!("{GAME} ORDER BY key, id"))?;
        let rows = statement.query_map([], game_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, key, added_at, scanned_at, info)| {
                Ok(Game { id, key, added_at, scanned_at, info: serde_json::from_str(&info)? })
            })
            .collect()
    }

    pub fn game(&self, id: i64) -> Result<Game> {
        let row = self.lock().query_row(&format!("{GAME} WHERE id=?1"), [id], game_row).optional()?;
        let (id, key, added_at, scanned_at, info) =
            row.ok_or_else(|| anyhow!("that game is no longer in the library"))?;
        Ok(Game { id, key, added_at, scanned_at, info: serde_json::from_str(&info)? })
    }

    /// Removes only the library entry; no files are touched.
    pub fn remove_game(&self, id: i64) -> Result<()> {
        self.lock().execute("DELETE FROM games WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn add_job(&self, game_id: i64, key: &str, kind: &str, spec: &Value, now: &str) -> Result<i64> {
        let connection = self.lock();
        connection.execute(
            "INSERT INTO jobs(game_id,key,kind,spec,status,created_at) VALUES(?1,?2,?3,?4,'queued',?5)",
            params![game_id, key, kind, spec.to_string(), now],
        )?;
        Ok(connection.last_insert_rowid())
    }

    pub fn job(&self, id: i64) -> Result<Job> {
        Ok(self.lock().query_row(&format!("{JOB} WHERE id=?1"), [id], job_row)?)
    }

    pub fn jobs(&self, limit: usize) -> Result<Vec<Job>> {
        let connection = self.lock();
        let mut statement = connection.prepare(&format!("{JOB} ORDER BY id DESC LIMIT ?1"))?;
        let rows = statement.query_map([limit as i64], job_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn queued(&self) -> Result<Vec<Job>> {
        let connection = self.lock();
        let mut statement = connection.prepare(&format!("{JOB} WHERE status='queued' ORDER BY id"))?;
        let rows = statement.query_map([], job_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn count_jobs(&self, status: &str) -> Result<i64> {
        Ok(self.lock().query_row("SELECT COUNT(*) FROM jobs WHERE status=?1", [status], |r| r.get(0))?)
    }

    pub fn start_job(&self, id: i64, now: &str) -> Result<()> {
        self.lock().execute("UPDATE jobs SET status='running', started_at=?2 WHERE id=?1", params![id, now])?;
        Ok(())
    }

    pub fn finish_job(
        &self,
        id: i64,
        status: &str,
        result: Option<&Value>,
        error: Option<&str>,
        now: &str,
    ) -> Result<()> {
        self.lock().execute(
            "UPDATE jobs SET status=?2, result=?3, error=?4, finished_at=?5 WHERE id=?1",
            params![id, status, result.map(Value::to_string), error, now],
        )?;
        Ok(())
    }

    /// Cancels a job that has not started. Returns false when it already has.
    pub fn cancel_queued(&self, id: i64, now: &str) -> Result<bool> {
        Ok(self.lock().execute(
            "UPDATE jobs SET status='cancelled', finished_at=?2 WHERE id=?1 AND status='queued'",
            params![id, now],
        )? == 1)
    }

    /// Jobs left `running` by a crash or forced exit.
    pub fn interrupt_running(&self, now: &str) -> Result<usize> {
        Ok(self.lock().execute(
            "UPDATE jobs SET status='interrupted', finished_at=?1, error='the application stopped while this job was running' WHERE status='running'",
            [now],
        )?)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.lock().execute("DELETE FROM jobs WHERE status NOT IN ('queued','running')", [])?;
        Ok(())
    }

    pub fn log(&self, entry: &LogEntry) -> Result<()> {
        self.lock().execute(
            "INSERT INTO logs(timestamp,title_id,operation_id,operation_type,source,destination,status,message)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                entry.timestamp,
                entry.title_id,
                entry.operation_id,
                entry.operation_type,
                entry.source,
                entry.destination,
                entry.status,
                entry.message
            ],
        )?;
        Ok(())
    }

    /// Newest first. Empty filters match everything.
    pub fn logs(
        &self,
        title_id: &str,
        operation: &str,
        search: &str,
        errors_only: bool,
        limit: usize,
    ) -> Result<Vec<LogEntry>> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT timestamp,title_id,operation_id,operation_type,source,destination,status,message FROM logs
             WHERE (?1='' OR title_id=?1) AND (?2='' OR operation_type=?2)
               AND (?3='' OR instr(lower(message||' '||operation_id||' '||source), lower(?3))>0)
               AND (?4=0 OR status IN ('failed','interrupted'))
             ORDER BY id DESC LIMIT ?5",
        )?;
        let rows = statement
            .query_map(params![title_id, operation, search, errors_only, limit as i64], |r| {
                Ok(LogEntry {
                    timestamp: r.get(0)?,
                    title_id: r.get(1)?,
                    operation_id: r.get(2)?,
                    operation_type: r.get(3)?,
                    source: r.get(4)?,
                    destination: r.get(5)?,
                    status: r.get(6)?,
                    message: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// One row per file on disk: rebuilding to the same path replaces the record.
    pub fn add_package(&self, game_id: i64, key: &str, report: &Report) -> Result<()> {
        let connection = self.lock();
        connection.execute("DELETE FROM packages WHERE path=?1", [&report.package_path])?;
        connection.execute(
            "INSERT INTO packages(game_id,key,path,size,sha256,built_at,report) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                game_id,
                key,
                report.package_path,
                report.size as i64,
                report.sha256,
                report.built_at,
                serde_json::to_string(report)?
            ],
        )?;
        Ok(())
    }

    pub fn move_package(&self, id: i64, path: &str) -> Result<()> {
        self.lock().execute("UPDATE packages SET path=?2 WHERE id=?1", params![id, path])?;
        Ok(())
    }

    pub fn packages(&self) -> Result<Vec<Package>> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id,game_id,key,path,size,sha256,built_at,report,console_status,console_note FROM packages ORDER BY id DESC",
        )?;
        let rows = statement
            .query_map([], |r| {
                let path: String = r.get(3)?;
                Ok(Package {
                    id: r.get(0)?,
                    game_id: r.get(1)?,
                    key: r.get(2)?,
                    exists: Path::new(&path).is_file(),
                    path,
                    size: r.get(4)?,
                    sha256: r.get(5)?,
                    built_at: r.get(6)?,
                    report: json(r.get(7)?),
                    console_status: r.get(8)?,
                    console_note: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn package(&self, id: i64) -> Result<Package> {
        self.packages()?.into_iter().find(|p| p.id == id).ok_or_else(|| anyhow!("package not found"))
    }

    pub fn set_console_status(&self, id: i64, status: &str, note: &str) -> Result<()> {
        self.lock()
            .execute("UPDATE packages SET console_status=?2, console_note=?3 WHERE id=?1", params![id, status, note])?;
        Ok(())
    }
}
