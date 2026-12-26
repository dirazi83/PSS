//! The two packaging engines, each an isolated process.
//!
//! `Library` is our `ps5pkg-engine` helper: one JSON request on stdin, JSON lines back.
//! `FpkgCli` is a PSVIETHOA `fpkg-cli` that the user installed, always run without the
//! Sony SDK. Its output is human-readable text, so only exit codes and files are trusted.

use crate::fsutil::{self, Ctx};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const HELPER: &str = "ps5pkg-engine.dll";
const CLI_BANNER: &str = "PSVIETHOA FPKG Builder CLI";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    #[default]
    Library,
    FpkgCli,
}

#[derive(Debug, Clone)]
pub struct Engine {
    program: PathBuf,
    args: Vec<OsString>,
    pub path: PathBuf,
    pub kind: EngineKind,
}

pub struct BuildInput<'a> {
    /// A staging copy: engines may write into it.
    pub source: &'a Path,
    /// An empty folder owned by the caller; everything the engine creates stays inside.
    pub work: &'a Path,
    pub content_id: &'a str,
    pub passcode: &'a str,
    pub title: &'a str,
    pub title_id: Option<&'a str>,
    /// `NN.NN`; only the library helper takes it. `fpkg-cli` reads `param.json`.
    pub version: &'a str,
}

pub struct Built {
    pub package: PathBuf,
    pub warnings: Vec<String>,
}

/// GUI apps often start with a minimal PATH, so common install places are checked too.
fn find_dotnet() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "dotnet.exe" } else { "dotnet" };
    let from_path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let known = [
        std::env::var_os("DOTNET_ROOT").map(PathBuf::from),
        Some("/usr/local/share/dotnet".into()),
        Some("/opt/homebrew/opt/dotnet/libexec".into()),
        Some("/usr/share/dotnet".into()),
        Some("/usr/lib/dotnet".into()),
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("dotnet")),
    ];
    from_path.into_iter().chain(known.into_iter().flatten()).map(|d| d.join(exe)).find(|p| p.is_file())
}

fn option(name: &str, value: impl AsRef<std::ffi::OsStr>) -> OsString {
    // The `--name=value` form is unambiguous even when a value starts with '-'.
    let mut text = OsString::from(format!("--{name}="));
    text.push(value);
    text
}

impl Engine {
    /// The library helper: the configured path, else `PS5PKG_ENGINE`, else the usual build locations.
    pub fn locate(configured: &str) -> Result<Engine> {
        let explicit = Some(configured.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("PS5PKG_ENGINE").ok().filter(|s| !s.is_empty()));
        let path = match explicit {
            Some(p) => PathBuf::from(p),
            None => {
                let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
                let candidates = [
                    beside.as_ref().map(|d| d.join("engine").join(HELPER)),
                    beside.as_ref().map(|d| d.join("../Resources/engine").join(HELPER)),
                    // Development builds only, so release binaries carry no build-machine path.
                    #[cfg(debug_assertions)]
                    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/dist").join(HELPER)),
                    #[cfg(not(debug_assertions))]
                    None,
                ];
                candidates.into_iter().flatten().find(|p| p.is_file()).ok_or_else(|| {
                    anyhow!(
                        "the package engine is not built. Run scripts/build-engine.sh, or set its path in Settings."
                    )
                })?
            }
        };
        Engine::at(&path)
    }

    /// The library helper at `path`.
    pub fn at(path: &Path) -> Result<Engine> {
        Engine::open(path, EngineKind::Library)
    }

    /// `fpkg-cli`: the one the user chose, else the downloaded recommended one.
    pub fn fpkg_cli(configured: &str, downloaded: Option<PathBuf>) -> Result<Engine> {
        let configured = configured.trim();
        if configured.is_empty() {
            let path = downloaded
                .ok_or_else(|| anyhow!("the package engine is not downloaded yet; it downloads on the first build"))?;
            return Engine::open(&path, EngineKind::FpkgCli);
        }
        let path = Path::new(configured);
        if !path.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("fpkg-cli")) {
            bail!("choose the file named fpkg-cli (the command-line tool, not the app)");
        }
        Engine::open(path, EngineKind::FpkgCli)
    }

    fn open(path: &Path, kind: EngineKind) -> Result<Engine> {
        if !path.is_file() {
            bail!("package engine not found at {}", path.display());
        }
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")) {
            let dotnet = find_dotnet().ok_or_else(|| anyhow!("the .NET 10 runtime (dotnet) was not found"))?;
            Ok(Engine { program: dotnet, args: vec![path.as_os_str().to_owned()], path: path.to_path_buf(), kind })
        } else {
            Ok(Engine { program: path.to_path_buf(), args: Vec::new(), path: path.to_path_buf(), kind })
        }
    }

    /// Files this engine's library always leaves out of a package (documented in the
    /// 3.3.0 source and seen in a real build).
    pub fn leaves_out(&self, path: &str) -> bool {
        self.kind == EngineKind::FpkgCli
            && ["fakelib/libSceAmpr.sprx", "fakelib/libScePlayGo.sprx", "ampr_emu.index"]
                .iter()
                .any(|p| path.eq_ignore_ascii_case(p))
    }

    /// True when the engine rewrites the older SELF header to the current one.
    pub fn upgrades_self_headers(&self) -> bool {
        self.kind == EngineKind::FpkgCli
    }

    /// True when the engine edits `sce_sys` files (for example `param.json`) while packaging.
    pub fn rewrites_metadata(&self) -> bool {
        self.kind == EngineKind::FpkgCli
    }

    pub fn info(&self, ctx: &Ctx) -> Result<Value> {
        match self.kind {
            EngineKind::Library => {
                let mut info = self.call("info", &json!({}), ctx)?;
                info["kind"] = json!(self.kind);
                Ok(info)
            }
            EngineKind::FpkgCli => {
                // Silent: this is a status check, not part of an operation's log.
                let quiet = Ctx::new(ctx.cancel.clone(), |_| {});
                let lines = self.cli("info", vec!["info".into()], "", &quiet)?;
                if !lines.iter().any(|l| l.starts_with(CLI_BANNER)) {
                    bail!("{} is not PSVIETHOA fpkg-cli", self.path.display());
                }
                if lines.iter().any(|l| l.contains("keys: MISSING")) {
                    bail!("fpkg-cli reports that its PS5 debug keys are missing");
                }
                let version = lines.iter().find_map(|l| l.strip_prefix("LibProsperoPkg: "));
                Ok(json!({
                    "kind": self.kind, "engine": "fpkg-cli, built-in engine", "version": version,
                    "path": self.path,
                }))
            }
        }
    }

    pub fn build(&self, input: &BuildInput, ctx: &Ctx) -> Result<Built> {
        match self.kind {
            EngineKind::Library => {
                let result = self.call(
                    "build",
                    &json!({
                        "source": input.source, "output_dir": input.work, "content_id": input.content_id,
                        "passcode": input.passcode, "title": input.title, "title_id": input.title_id,
                        "version": input.version,
                    }),
                    ctx,
                )?;
                let package =
                    result["package"].as_str().ok_or_else(|| anyhow!("the engine returned no package path"))?;
                let warnings = result["warnings"].as_array().into_iter().flatten();
                Ok(Built {
                    package: package.into(),
                    warnings: warnings.filter_map(|w| w.as_str().map(str::to_string)).collect(),
                })
            }
            EngineKind::FpkgCli => {
                let output = input.work.join("out");
                std::fs::create_dir_all(&output)?;
                // The tool links source folders into its temporary folder. Network shares
                // cannot hold those links, so it goes on the local disk.
                let scratch = std::env::temp_dir().join(fsutil::new_id("ps5pkg-fpkg"));
                std::fs::create_dir(&scratch)?;
                let args = vec![
                    "build".into(),
                    // Never the Sony SDK, and never its compressor DLL (the Windows default).
                    "--no-sony-sdk".into(),
                    "--backend=builtin".into(),
                    // Keep every staged file, so the unpacked package can be compared with staging.
                    "--keep-ampr".into(),
                    "--keep-dump-leftovers".into(),
                    option("source", input.source),
                    option("output", &output),
                    option("temp", &scratch),
                    option("content-id", input.content_id),
                    option("passcode", input.passcode),
                ];
                let outcome = self.cli("build", args, input.passcode, ctx);
                if let Err(error) = fsutil::remove_own_dir(&scratch) {
                    ctx.log(format!("Could not remove {}: {error:#}", scratch.display()));
                }
                let lines = outcome?;
                let mut packages: Vec<PathBuf> = fsutil::walk(&output)?
                    .files
                    .iter()
                    .filter(|f| f.path.to_ascii_lowercase().ends_with(".pkg"))
                    .map(|f| output.join(&f.path))
                    .collect();
                let (Some(package), true) = (packages.pop(), packages.is_empty()) else {
                    bail!("fpkg-cli did not leave exactly one package in its output folder");
                };
                Ok(Built { package, warnings: lines.into_iter().filter(|l| l.starts_with("WARNING:")).collect() })
            }
        }
    }

    /// Checks a package and, with `extract_to`, unpacks it there. Returns the checks;
    /// any failure is an error.
    pub fn verify(
        &self,
        package: &Path,
        passcode: &str,
        extract_to: Option<&Path>,
        content_id: Option<&str>,
        ctx: &Ctx,
    ) -> Result<Value> {
        match self.kind {
            EngineKind::Library => {
                let mut request =
                    json!({ "package": package, "passcode": passcode, "expected_content_id": content_id });
                if let Some(folder) = extract_to {
                    request["extract_to"] = json!(folder);
                }
                let result = self.call("verify", &request, ctx)?;
                if result["accepted"] != true {
                    bail!("the package failed validation: {}", result["checks"]);
                }
                Ok(result["checks"].clone())
            }
            EngineKind::FpkgCli => {
                let check = vec!["verify".into(), package.into(), option("passcode", passcode)];
                let lines = self.cli("verify", check, passcode, ctx)?;
                if let Some(folder) = extract_to {
                    let args = vec![
                        "pkg-extract".into(),
                        package.into(),
                        option("output", folder),
                        option("passcode", passcode),
                    ];
                    self.cli("pkg-extract", args, passcode, ctx)?;
                    if let Some(expected) = content_id {
                        let param: Value = fsutil::read_json(&folder.join("sce_sys/param.json"))
                            .context("the unpacked package has no readable param.json")?;
                        if param["contentId"] != expected {
                            bail!("the package carries content ID {}, expected {expected}", param["contentId"]);
                        }
                    }
                }
                Ok(json!([{ "name": "fpkg-cli verify", "status": "pass", "detail": lines.join("\n") }]))
            }
        }
    }

    pub fn inspect(&self, package: &Path, passcode: &str, ctx: &Ctx) -> Result<Value> {
        match self.kind {
            EngineKind::Library => self.call("inspect", &json!({ "package": package }), ctx),
            EngineKind::FpkgCli => {
                let args = vec!["pkg-info".into(), package.into(), option("passcode", passcode)];
                Ok(json!({ "report": self.cli("pkg-info", args, passcode, ctx)? }))
            }
        }
    }

    pub fn fake_sign(&self, input: &Path, output: &Path, ctx: &Ctx) -> Result<()> {
        if self.kind != EngineKind::Library {
            bail!("fpkg-cli cannot fake-sign files; build the library helper for that");
        }
        self.call("fakesign", &json!({ "input": input, "output": output }), ctx).map(drop)
    }

    /// Runs the process, handing over each stdout line. Cancelling kills it.
    fn spawn(
        &self,
        args: &[OsString],
        input: Option<Vec<u8>>,
        ctx: &Ctx,
        mut line: impl FnMut(String),
    ) -> Result<(ExitStatus, String)> {
        ctx.check()?;
        let mut child = command(&self.program)
            .args(&self.args)
            .args(args)
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", self.program.display()))?;
        if let (Some(mut stdin), Some(data)) = (child.stdin.take(), input) {
            // A helper that exits early closes the pipe; its output explains why.
            let _ = stdin.write_all(&data);
        }
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            for text in BufReader::new(stdout).lines().map_while(Result::ok) {
                if send.send(text).is_err() {
                    break;
                }
            }
        });
        let errors = thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stderr.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        loop {
            if ctx.cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                bail!("cancelled");
            }
            match receive.recv_timeout(Duration::from_millis(100)) {
                Ok(text) => line(text),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok((child.wait()?, errors.join().unwrap_or_default()))
    }

    /// One JSON command to the library helper.
    fn call(&self, command: &str, request: &Value, ctx: &Ctx) -> Result<Value> {
        let mut result = None;
        let (status, stderr) =
            self.spawn(
                &[command.into()],
                Some(serde_json::to_vec(request)?),
                ctx,
                |line| match serde_json::from_str::<Value>(&line) {
                    Ok(message) if message["type"] == "result" => result = Some(message),
                    Ok(message) if message["type"] == "log" => ctx.log(message["message"].as_str().unwrap_or_default()),
                    _ => ctx.log(line),
                },
            )?;
        match result {
            Some(message) if message["ok"] == true && status.success() => Ok(message["data"].clone()),
            Some(message) => bail!("engine {command} failed: {}", message["error"].as_str().unwrap_or("unknown error")),
            None => bail!("engine {command} ended without a result ({status}): {}", tail(stderr.lines())),
        }
    }

    /// One `fpkg-cli` command. Exit codes: 0 success, 1 bad arguments, 2 failed, 3 cancelled.
    fn cli(&self, command: &str, mut args: Vec<OsString>, passcode: &str, ctx: &Ctx) -> Result<Vec<String>> {
        args.push("--lang=en".into());
        // A passcode of the user's own must not reach the logs.
        let secret = Some(passcode).filter(|p| !p.is_empty() && p.bytes().any(|b| b != b'0'));
        let clean = |text: String| match secret {
            Some(secret) => text.replace(secret, "<passcode>"),
            None => text,
        };
        let mut lines = Vec::new();
        let (status, stderr) = self.spawn(&args, None, ctx, |line| {
            let line = clean(line);
            ctx.log(line.clone());
            lines.push(line);
        })?;
        let errors: Vec<String> = stderr.lines().filter(|l| !l.trim().is_empty()).map(|l| clean(l.into())).collect();
        for error in &errors {
            ctx.log(error.clone());
        }
        if !status.success() {
            if blocked_by_macos(&status) {
                bail!(
                    "macOS stopped fpkg-cli before it ran, most likely because it is a quarantined download. \
                     Approve it yourself first (see \"Use your own fpkg-cli\" in the README)."
                );
            }
            let shown = if errors.is_empty() { &lines } else { &errors };
            bail!("fpkg-cli {command} failed ({status}): {}", tail(shown.iter().map(String::as_str)));
        }
        Ok(lines)
    }
}

/// A child process that does not open a console window on Windows.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// Gatekeeper ends an unapproved download with SIGKILL.
fn blocked_by_macos(status: &ExitStatus) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(9)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = status;
        false
    }
}

/// The last few lines, for an error message.
fn tail<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let all: Vec<&str> = lines.collect();
    all[all.len().saturating_sub(8)..].join(" | ")
}
