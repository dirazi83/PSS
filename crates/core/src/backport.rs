//! Lowers the SDK version of a working copy's executables. Success means the files
//! were rewritten as described, never that the game runs on a console.

use crate::elf::{self, Kind, SDK_PAIRS};
use crate::engine::Engine;
use crate::fsutil::{self, Ctx};
use crate::scanner;
use crate::workspace::{BackportMark, Workspace};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Options {
    pub target_sdk: u8,
    /// Folder of replacement libraries supplied by the user.
    #[serde(default)]
    pub fakelib: Option<String>,
    #[serde(default)]
    pub fake_sign: bool,
    /// Continue although some modules cannot be modified; the result is partial.
    #[serde(default)]
    pub allow_blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Patch,
    ReplaceAndPatch,
    Skip,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub path: String,
    pub kind: Kind,
    pub action: Action,
    pub sdk_major: Option<u8>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub target_sdk: u8,
    pub original_sdk: Option<u8>,
    pub items: Vec<Item>,
    pub patchable: usize,
    pub blocked: usize,
    /// Fields of `sce_sys/param.json` that would be lowered.
    pub param_json: Vec<String>,
    /// Reasons the backport cannot run at all.
    pub errors: Vec<String>,
}

impl Plan {
    /// The game is known to be at or below the target and nothing would change.
    pub fn already_low_enough(&self) -> bool {
        self.original_sdk.is_some_and(|sdk| sdk <= self.target_sdk)
            && self.patchable == 0
            && self.blocked == 0
            && self.param_json.is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportItem {
    pub path: String,
    pub action: Action,
    pub old_sdk: Option<u8>,
    pub new_sdk: Option<u8>,
    pub before_sha256: String,
    pub after_sha256: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub app_version: String,
    pub title_id: String,
    pub operation_id: String,
    pub backup_id: String,
    pub target_sdk: u8,
    pub status: String,
    pub items: Vec<ReportItem>,
    pub param_json: Vec<String>,
    pub fakelib_files: Vec<String>,
    pub created_at: String,
    /// Always false: this program cannot test on hardware.
    pub console_tested: bool,
}

/// Read-only analysis of what a backport of `root` would do.
pub fn plan(root: &Path, target_sdk: u8) -> Result<Plan> {
    let mut items = Vec::new();
    let mut eboot_sdk = None;
    for file in fsutil::walk(root)?.files.iter().filter(|f| scanner::is_module_path(&f.path)) {
        let module = elf::inspect_file(&fsutil::safe_join(root, &file.path)?)?;
        let sdk = module.sdk_major();
        if file.path == "eboot.bin" {
            eboot_sdk = sdk;
        }
        let (action, sdk_major, note) = match (module.kind, sdk) {
            (Kind::Elf | Kind::FakeSelf, Some(major)) if major > target_sdk => (Action::Patch, sdk, None),
            (Kind::Elf | Kind::FakeSelf, Some(major)) => (Action::Skip, sdk, Some(format!("already at SDK {major}"))),
            (Kind::Elf | Kind::FakeSelf, None) => (Action::Skip, None, module.note),
            (Kind::ProtectedSelf, _) => {
                let twin = fsutil::safe_join(&root.join("decrypted"), &file.path)?;
                let decrypted = twin.is_file().then(|| elf::inspect_file(&twin)).transpose()?;
                match decrypted.filter(|m| m.patchable()) {
                    Some(m) => (Action::ReplaceAndPatch, m.sdk_major(), Some("uses decrypted/<same path>".into())),
                    None => (Action::Blocked, None, module.note),
                }
            }
            (Kind::Other, _) => (Action::Skip, None, module.note),
        };
        items.push(Item { path: file.path.clone(), kind: module.kind, action, sdk_major, note });
    }
    let patchable = items.iter().filter(|i| matches!(i.action, Action::Patch | Action::ReplaceAndPatch)).count();
    let blocked = items.iter().filter(|i| i.action == Action::Blocked).count();
    let original_sdk = eboot_sdk
        .or_else(|| items.iter().find(|i| i.path == "eboot.bin").and_then(|i| i.sdk_major))
        .or_else(|| items.iter().filter_map(|i| i.sdk_major).max());
    let mut errors = Vec::new();
    if !SDK_PAIRS.iter().any(|p| p.0 == target_sdk) {
        errors.push(format!("target SDK {target_sdk} is not supported (1 to 10)"));
    }
    if original_sdk.is_some_and(|o| target_sdk > o) {
        errors.push(format!(
            "target SDK {target_sdk} is higher than the game's own SDK {}",
            original_sdk.unwrap_or_default()
        ));
    }
    if !items.iter().any(|i| i.path == "eboot.bin") {
        errors.push("no eboot.bin at the folder root".into());
    }
    let param = root.join("sce_sys/param.json");
    // An unreadable param.json is reported by `apply`, which has to write it.
    let param_json = if param.is_file() {
        lower_param_json(&param, target_sdk).map(|p| p.0).unwrap_or_default()
    } else {
        Vec::new()
    };
    // With every executable already low enough, lowering param.json alone is still a backport.
    // Blocked executables rule that out: their real SDK is unknown.
    if patchable == 0 && errors.is_empty() && (blocked > 0 || param_json.is_empty()) {
        errors.push(if blocked > 0 {
            let reasons: Vec<String> = items
                .iter()
                .filter(|i| i.action == Action::Blocked)
                .map(|i| match i.note.as_deref() {
                    Some(note) => format!("{} ({note})", i.path),
                    None => i.path.clone(),
                })
                .collect();
            format!(
                "no module can be modified; this dump needs decrypted or fake-signed executables. Blocked: {}",
                reasons.join(", ")
            )
        } else {
            format!("nothing to backport: no module is above SDK {target_sdk}")
        });
    }
    Ok(Plan { target_sdk, original_sdk, items, patchable, blocked, param_json, errors })
}

fn lower_param_json(path: &Path, target: u8) -> Result<(Vec<String>, Option<Vec<u8>>)> {
    let mut param: Value = fsutil::read_json(path)?;
    let mut changes = Vec::new();
    for key in ["sdkVersion", "requiredSystemSoftwareVersion"] {
        let Some(current) = param.get(key).and_then(Value::as_str) else { continue };
        if scanner::parse_version_word(current).is_some_and(|(major, _)| major > target) {
            let lowered = format!("0x{}{}{}", target / 10, target % 10, "0".repeat(14));
            changes.push(format!("{key}: {current} -> {lowered}"));
            param[key] = Value::String(lowered);
        }
    }
    let data = (!changes.is_empty()).then(|| serde_json::to_vec_pretty(&param)).transpose()?;
    Ok((changes, data))
}

/// Replaces each listed file with the engine's fake-signed version of it.
pub(crate) fn fake_sign(root: &Path, paths: &[String], engine: &Engine, ctx: &Ctx) -> Result<()> {
    for path in paths {
        let file = fsutil::safe_join(root, path)?;
        fsutil::replace_with(&file, |temp| {
            engine.fake_sign(&file, temp, ctx)?;
            if !temp.is_file() {
                bail!("the engine produced no output for {path}");
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub fn apply(workspace: &mut Workspace, options: &Options, engine: Option<&Engine>, ctx: &Ctx) -> Result<Report> {
    let target = options.target_sdk;
    let plan = plan(&workspace.files(), target)?;
    if !plan.errors.is_empty() {
        bail!(plan.errors.join("; "));
    }
    if plan.blocked > 0 && !options.allow_blocked {
        let list: Vec<&str> =
            plan.items.iter().filter(|i| i.action == Action::Blocked).map(|i| i.path.as_str()).collect();
        bail!("{} module(s) cannot be modified: {}", plan.blocked, list.join(", "));
    }
    if options.fake_sign && engine.is_none() {
        bail!("fake signing needs the package engine, which is not available");
    }
    let fakelib = match options.fakelib.as_deref().filter(|s| !s.is_empty()) {
        Some(folder) => {
            let folder = Path::new(folder);
            if fsutil::overlaps(folder, &workspace.dirs.root) {
                bail!("the fakelib folder must be outside this game's library folder");
            }
            let tree = fsutil::walk(folder)?;
            if tree.files.is_empty() {
                bail!("the fakelib folder is empty");
            }
            Some((folder.to_path_buf(), tree))
        }
        None => None,
    };

    let (operation_id, (items, param_changes, fakelib_files)) =
        workspace.run("backport", Some(target), ctx, |root, touched| {
            let mut items = Vec::new();
            let mut to_sign = Vec::new();
            let todo = plan.items.iter().filter(|i| matches!(i.action, Action::Patch | Action::ReplaceAndPatch));
            for (done, item) in todo.enumerate() {
                ctx.check()?;
                ctx.progress(done as u64, plan.patchable as u64, &item.path);
                let file = fsutil::safe_join(root, &item.path)?;
                let before = fsutil::sha256_file(&file, ctx)?;
                let source = match item.action {
                    Action::ReplaceAndPatch => fsutil::safe_join(&root.join("decrypted"), &item.path)?,
                    _ => file.clone(),
                };
                let mut data = fs::read(&source)?;
                let old = elf::inspect(&data).sdk_major();
                let changed = elf::patch(&mut data, target).with_context(|| item.path.clone())?;
                // A replacement is the change by itself: its ELF may already sit at or
                // below the target even though the protected original told us nothing.
                if changed == 0 && item.action == Action::Patch {
                    bail!("{}: nothing was changed although the plan expected it", item.path);
                }
                touched.push(item.path.clone());
                fsutil::atomic_write(&file, &data)?;
                let written = elf::inspect(&fs::read(&file)?);
                let new_sdk = written.sdk_major();
                if !new_sdk.is_some_and(|major| major <= target) {
                    bail!("{}: verification failed, SDK reads {new_sdk:?}", item.path);
                }
                if options.fake_sign && written.kind == Kind::Elf {
                    to_sign.push(item.path.clone());
                }
                ctx.log(format!("{}: SDK {} -> {}", item.path, old.unwrap_or_default(), new_sdk.unwrap_or_default()));
                items.push(ReportItem {
                    path: item.path.clone(),
                    action: item.action,
                    old_sdk: old,
                    new_sdk,
                    before_sha256: before,
                    after_sha256: String::new(),
                    note: (written.kind == Kind::FakeSelf).then(|| {
                        "patched inside the fake SELF; its stored digest no longer matches (effect on a console is untested)".into()
                    }),
                });
            }
            if let (false, Some(engine)) = (to_sign.is_empty(), engine) {
                ctx.log(format!("Fake-signing {} module(s)", to_sign.len()));
                fake_sign(root, &to_sign, engine, ctx)?;
                for path in &to_sign {
                    let signed = elf::inspect(&fs::read(fsutil::safe_join(root, path)?)?);
                    if signed.kind != Kind::FakeSelf || signed.sdk_major() != Some(target) {
                        bail!("{path}: the signed module did not verify");
                    }
                }
            }
            for item in &mut items {
                item.after_sha256 = fsutil::sha256_file(&fsutil::safe_join(root, &item.path)?, ctx)?;
            }
            for skipped in plan.items.iter().filter(|i| matches!(i.action, Action::Skip | Action::Blocked)) {
                let hash = fsutil::sha256_file(&fsutil::safe_join(root, &skipped.path)?, ctx)?;
                items.push(ReportItem {
                    path: skipped.path.clone(),
                    action: skipped.action,
                    old_sdk: skipped.sdk_major,
                    new_sdk: skipped.sdk_major,
                    before_sha256: hash.clone(),
                    after_sha256: hash,
                    note: skipped.note.clone(),
                });
            }

            let mut param_changes = Vec::new();
            let param = root.join("sce_sys/param.json");
            if param.is_file() {
                let (changes, data) = lower_param_json(&param, target)?;
                if let Some(data) = data {
                    touched.push("sce_sys/param.json".into());
                    fsutil::atomic_write(&param, &data)?;
                }
                param_changes = changes;
            }

            let mut fakelib_files = Vec::new();
            if let Some((folder, tree)) = &fakelib {
                for entry in &tree.files {
                    ctx.check()?;
                    let path = format!("fakelib/{}", entry.path);
                    touched.push(path.clone());
                    fsutil::atomic_copy(&fsutil::safe_join(folder, &entry.path)?, &fsutil::safe_join(root, &path)?)?;
                    ctx.log(format!("Added {path}"));
                    fakelib_files.push(path);
                }
            }
            Ok((items, param_changes, fakelib_files))
        })?;

    let partial = plan.blocked > 0;
    let changed: Vec<String> = workspace
        .state
        .operations
        .last()
        .map(|o| o.files_modified.iter().map(|f| f.path.clone()).collect())
        .unwrap_or_default();
    workspace.finish_backport(BackportMark {
        operation_id: operation_id.clone(),
        target_sdk: target,
        partial,
        files: changed.clone(),
    })?;

    let report = Report {
        schema_version: 1,
        app_version: crate::APP_VERSION.into(),
        title_id: workspace.state.title_id.clone(),
        operation_id: operation_id.clone(),
        backup_id: workspace.state.backup_id.clone(),
        target_sdk: target,
        status: if partial { "partial" } else { "completed" }.into(),
        items,
        param_json: param_changes,
        fakelib_files,
        created_at: fsutil::now(),
        console_tested: false,
    };
    let folder = workspace.dirs.backport().join(&operation_id);
    fsutil::write_json(&folder.join("backport-report.json"), &report)?;
    export_zip(&workspace.files(), &changed, &folder.join("backport-files.zip"), ctx)?;
    Ok(report)
}

/// The changed files with their relative paths, for copying over a game by hand.
fn export_zip(root: &Path, paths: &[String], destination: &Path, ctx: &Ctx) -> Result<()> {
    fsutil::replace_with(destination, |temp| {
        let mut zip = zip::ZipWriter::new(File::create_new(temp)?);
        let options = SimpleFileOptions::default().large_file(true);
        for path in paths {
            ctx.check()?;
            let source = fsutil::safe_join(root, path)?;
            if source.is_file() {
                zip.start_file(path.as_str(), options)?;
                std::io::copy(&mut File::open(source)?, &mut zip)?;
            }
        }
        zip.finish()?.flush()?;
        Ok(())
    })
}
