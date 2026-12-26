//! Deletes a game dump and its work files, keeping the packages. This cannot be
//! undone and runs only when the user asks for it.

use crate::fsutil::{self, Ctx};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub game_folder: PathBuf,
    pub work_folder: PathBuf,
    /// Files that would be deleted.
    pub files: usize,
    pub bytes: u64,
    /// Every package that stays, at its path after the cleanup.
    pub keep: Vec<PathBuf>,
    /// Verified packages to move out of the folders being emptied.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Reasons nothing may be deleted.
    pub problems: Vec<String>,
    #[serde(skip)]
    delete: Vec<PathBuf>,
    #[serde(skip)]
    folders: Vec<PathBuf>,
}

fn is_package(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // `._name` files are macOS metadata left on network shares, not packages.
    !name.starts_with("._") && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pkg"))
}

fn home() -> Option<PathBuf> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable).map(|h| fsutil::resolve(Path::new(&h)))
}

/// Reads only. `verified` are the packages that justify the cleanup.
pub fn plan(game: &Path, work: &Path, verified: &[PathBuf], ctx: &Ctx) -> Result<Plan> {
    let game = fsutil::resolve(game);
    let work = fsutil::resolve(work);
    let mut plan = Plan { game_folder: game.clone(), work_folder: work.clone(), ..Default::default() };
    // A drive, share or volume root, or a folder holding the home folder, is never emptied.
    if game.parent().is_none_or(|p| p == Path::new("/Volumes")) || home().is_some_and(|h| h.starts_with(&game)) {
        plan.problems.push(format!("{} is a drive, volume or home folder", game.display()));
        return Ok(plan);
    }
    if !game.join("eboot.bin").is_file() {
        plan.problems.push("the game folder has no eboot.bin, so it does not look like a game dump".into());
        return Ok(plan);
    }

    let mut roots = vec![game.clone()];
    if !work.starts_with(&game) && work.is_dir() {
        roots.push(work.clone());
    }
    let mut kept = Vec::new();
    for root in &roots {
        for entry in WalkDir::new(root).min_depth(1).sort_by_file_name() {
            ctx.check()?;
            let entry = entry.with_context(|| format!("reading {}", root.display()))?;
            let path = entry.path();
            if entry.file_type().is_dir() {
                plan.folders.push(path.to_path_buf());
                continue;
            }
            // The job lock is held while this runs and is removed afterwards.
            if path == work.join(".lock") {
                continue;
            }
            if entry.file_type().is_file() && is_package(path) {
                kept.push(path.to_path_buf());
                continue;
            }
            if !path.starts_with(&work)
                && path.ends_with("sce_sys/param.json")
                && path != game.join("sce_sys/param.json")
            {
                plan.problems.push(format!("another game folder lies inside: {}", path.display()));
            }
            plan.bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            plan.delete.push(path.to_path_buf());
        }
    }
    // What a retry needs to recognise the folder goes last: manifests, then eboot.bin.
    let eboot = game.join("eboot.bin");
    plan.delete.sort_by_key(|path| match path {
        p if *p == eboot => 2,
        p if p.starts_with(&work) && p.ends_with("backup-manifest.json") => 1,
        _ => 0,
    });
    plan.files = plan.delete.len();

    let verified: Vec<PathBuf> = verified.iter().map(|p| fsutil::resolve(p)).collect();
    let mut taken = kept.clone();
    for package in &verified {
        if !package.starts_with(&game) || package.parent() == Some(game.as_path()) {
            continue;
        }
        let stem = package.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut target = game.join(package.file_name().unwrap_or_default());
        let mut number = 2;
        while taken.contains(&target) || target.exists() {
            target = game.join(format!("{stem} ({number}).pkg"));
            number += 1;
        }
        taken.push(target.clone());
        plan.moves.push((package.clone(), target));
    }
    for package in kept.into_iter().chain(verified) {
        let after = plan.moves.iter().find(|m| m.0 == package).map_or(package, |m| m.1.clone());
        if !plan.keep.contains(&after) {
            plan.keep.push(after);
        }
    }
    Ok(plan)
}

/// Moves the verified packages to the game folder. Run before `delete`.
pub fn move_packages(plan: &Plan, mut moved: impl FnMut(&Path, &Path) -> Result<()>) -> Result<()> {
    for (from, to) in &plan.moves {
        if to.exists() {
            bail!("{} already exists", to.display());
        }
        fs::rename(from, to).with_context(|| format!("moving {} to {}", from.display(), to.display()))?;
        moved(from, to)?;
    }
    Ok(())
}

pub fn delete(plan: &Plan, ctx: &Ctx) -> Result<()> {
    if !plan.problems.is_empty() {
        bail!(plan.problems.join("; "));
    }
    // Backups are marked read-only, and so are some dumps.
    for folder in &plan.folders {
        let _ = fsutil::set_readonly(folder, false);
    }
    for (done, path) in plan.delete.iter().enumerate() {
        ctx.check()?;
        ctx.progress(done as u64, plan.files as u64, &path.to_string_lossy());
        let link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        if !link {
            let _ = fsutil::set_readonly(path, false);
        }
        // A Windows link to a folder is removed as a folder; its target is never entered.
        fs::remove_file(path)
            .or_else(|error| if link { fs::remove_dir(path) } else { Err(error) })
            .with_context(|| format!("deleting {}", path.display()))?;
    }
    // Deepest first. A folder that still holds a package stays.
    let mut folders = plan.folders.clone();
    folders.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
    for folder in folders {
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, path: &str) -> PathBuf {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, path).unwrap();
        file
    }

    #[test]
    fn keeps_packages_and_deletes_the_rest_including_read_only_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = fsutil::canonicalize(temp.path()).unwrap();
        let game = root.join("dumps/game");
        let work = game.join(fsutil::WORK_DIR);
        put(&game, "eboot.bin");
        put(&game, "sce_sys/param.json");
        put(&game, "data/level.dat");
        let backup = put(&work, "Original/backup-001/files/eboot.bin");
        fsutil::set_readonly(&backup, true).unwrap();
        put(&work, "Original/backup-001/backup-manifest.json");
        let package = put(&work, "Packages/game.pkg");
        let other = put(&work, "Packages/failed-job-1/out/old.pkg");
        let taken = put(&game, "game.pkg");
        put(&work, "Packages/._game.pkg");
        let outside = put(&root, "outside/keep.txt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("outside"), game.join("link")).unwrap();

        let plan = plan(&game, &work, std::slice::from_ref(&package), &Ctx::silent()).unwrap();
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(plan.delete.last(), Some(&game.join("eboot.bin")));
        move_packages(&plan, |_, _| Ok(())).unwrap();
        delete(&plan, &Ctx::silent()).unwrap();

        let left: Vec<PathBuf> = WalkDir::new(&game)
            .into_iter()
            .flatten()
            .filter(|e| !e.file_type().is_dir())
            .map(|e| e.into_path())
            .collect();
        let moved = game.join("game (2).pkg");
        assert_eq!(left.len(), 3, "{left:?}");
        for path in [&moved, &taken, &other] {
            assert!(left.contains(path) && plan.keep.contains(path), "{}", path.display());
        }
        assert!(outside.is_file(), "a link was followed");
    }

    #[test]
    fn refuses_folders_that_are_not_one_game() {
        let temp = tempfile::tempdir().unwrap();
        let game = fsutil::canonicalize(temp.path()).unwrap().join("game");
        let work = game.join(fsutil::WORK_DIR);
        let file = put(&game, "notes.txt");
        let check = |game: &Path| plan(game, &work, &[], &Ctx::silent()).unwrap();
        assert!(check(&game).problems[0].contains("eboot.bin"));
        put(&game, "eboot.bin");
        put(&game, "other/sce_sys/param.json");
        let nested = check(&game);
        assert!(nested.problems[0].contains("another game"));
        assert!(delete(&nested, &Ctx::silent()).is_err());
        assert!(file.is_file());
        if let Some(home) = home() {
            assert!(check(&home).problems[0].contains("home folder"));
        }
    }
}
