//! The `fpkg-cli` adapter, driven against a stand-in script that follows the command
//! contract read from PSVIETHOA FPKG Builder 3.3.0. It proves our side of the
//! contract, not the behaviour of a real release.
#![cfg(unix)]

use ps5pkg_core::app::{App, Spec};
use ps5pkg_core::engine::{Engine, EngineKind};
use ps5pkg_core::fsutil::{self, Ctx, Event};
use ps5pkg_core::workspace::{self, Workspace};
use ps5pkg_core::{backup, elf, package};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const CONTENT_ID: &str = "UP9000-PPSA12345_00-SYNTHETICFIXTURE";

struct Setup {
    _root: TempDir,
    root: PathBuf,
    source: PathBuf,
    ws: Workspace,
}

/// A game whose executable is already fake-signed unless `raw` asks otherwise.
fn setup(raw: bool) -> Setup {
    let temp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(temp.path()).unwrap();
    let source = root.join("dumps/PPSA12345-app");
    fs::create_dir_all(source.join("sce_sys")).unwrap();
    fs::create_dir_all(source.join("data")).unwrap();
    let eboot = if raw { elf::fixtures::elf(4) } else { elf::fixtures::fake_self(4, 0x3100_0000_0000_0002, 0) };
    fs::write(source.join("eboot.bin"), eboot).unwrap();
    fs::write(source.join("data/level.dat"), vec![9u8; 4096]).unwrap();
    let param = format!(
        r#"{{"titleId":"PPSA12345","contentId":"{CONTENT_ID}","contentVersion":"01.000.000","applicationDrmType":"free"}}"#
    );
    fs::write(source.join("sce_sys/param.json"), param).unwrap();
    let (dirs, _) = backup::create(&root.join("library"), &source, &Ctx::silent()).unwrap();
    let ws = workspace::create(&dirs, "backup-001", &Ctx::silent()).unwrap();
    Setup { _root: temp, root, source, ws }
}

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// `behaviour` is shell code run inside `pkg-extract`, to misbehave on purpose.
fn stand_in(dir: &Path, behaviour: &str) -> Engine {
    let log = dir.join("calls.log");
    let body = format!(
        r#"#!/bin/sh
echo "$*" >> '{log}'
command=$1
package=$2
for arg in "$@"; do
  case "$arg" in
    --source=*) source=${{arg#--source=}} ;;
    --output=*) output=${{arg#--output=}} ;;
    --content-id=*) content=${{arg#--content-id=}} ;;
    --passcode=*) passcode=${{arg#--passcode=}} ;;
  esac
done
case "$command" in
  info) echo 'PSVIETHOA FPKG Builder CLI'; echo 'LibProsperoPkg: 9.9.9-standin'; echo 'PS5 debug keys: ready' ;;
  build) echo "building with $passcode"; tar -cf "$output/$content-A0100-V0100.pkg" -C "$source" . ; echo 'WARNING: stand-in warning' ;;
  verify) tar -tf "$package" >/dev/null || {{ echo 'ERROR: broken' >&2; exit 2; }} ;;
  pkg-extract) mkdir -p "$output"; tar -xf "$package" -C "$output"
    # The real tool rewrites param.json while packaging.
    sed 's/"free"/"standard"/' "$output/sce_sys/param.json" > "$output/param.tmp"; mv "$output/param.tmp" "$output/sce_sys/param.json"
    {behaviour} ;;
  pkg-info) echo 'Type: stand-in' ;;
  *) exit 1 ;;
esac
"#,
        log = log.display()
    );
    let path = dir.join("fpkg-cli");
    script(&path, &body);
    Engine::fpkg_cli(&path.to_string_lossy(), None).unwrap()
}

/// A library helper stand-in that only fake-signs, by writing a fake SELF.
fn signer(dir: &Path) -> Engine {
    let signed = dir.join("signed.bin");
    fs::write(&signed, elf::fixtures::fake_self(4, 0x3100_0000_0000_0002, 0)).unwrap();
    let path = dir.join("signer.sh");
    script(
        &path,
        &format!(
            r#"#!/bin/sh
out=$(sed 's/.*"output":"\([^"]*\)".*/\1/')
cp '{}' "$out"
echo '{{"type":"result","ok":true,"data":{{}}}}'
"#,
            signed.display()
        ),
    );
    Engine::at(&path).unwrap()
}

fn no_signer() -> anyhow::Result<Engine> {
    Err(anyhow::anyhow!("helper not built"))
}

fn published(setup: &Setup) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(setup.ws.dirs.packages())
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn builds_without_the_sony_sdk_and_verifies_the_contents() {
    let s = setup(false);
    let engine = stand_in(&s.root, "");
    let passcode = "Abcdefgh12345678Abcdefgh12345678";
    let options = package::Options { passcode: passcode.into(), ..Default::default() };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let ctx = Ctx::new(Default::default(), move |e| {
        if let Event::Log(line) = e {
            sink.lock().unwrap().push(line);
        }
    });
    let before = fsutil::walk(&s.ws.files()).unwrap().total;
    let report = package::build(&s.ws.dirs, &s.source, &options, &engine, &no_signer(), "job-1", &ctx).unwrap();
    assert_eq!(report.status, "verified");
    assert_eq!(report.engine["kind"], "fpkg_cli");
    assert_eq!(report.engine["version"], "9.9.9-standin");
    assert_eq!(report.files_compared, 2);
    assert_eq!(report.not_content_verified, ["sce_sys/param.json"]);
    assert!(report.warnings.iter().any(|w| w.contains("stand-in warning")));
    assert!(report.warnings.iter().any(|w| w.contains("rewritten by the engine")));
    assert_eq!(fsutil::walk(&s.ws.files()).unwrap().total, before);

    let calls = fs::read_to_string(s.root.join("calls.log")).unwrap();
    let build = calls.lines().find(|l| l.starts_with("build ")).unwrap();
    for flag in ["--no-sony-sdk", "--backend=builtin", "--keep-ampr", "--keep-dump-leftovers", "--lang=en"] {
        assert!(build.contains(flag), "{flag} missing from: {build}");
    }
    // The temporary folder is on the local disk, outside the output, and cleaned up.
    let temp = build.split_whitespace().find_map(|a| a.strip_prefix("--temp=")).unwrap();
    assert!(Path::new(temp).starts_with(std::env::temp_dir()), "{temp}");
    assert!(!Path::new(temp).exists());
    assert!(!lines.lock().unwrap().iter().any(|l| l.contains(passcode)), "the passcode reached the log");
    package::verify_existing(
        Path::new(&report.package_path),
        passcode,
        &report.sha256,
        Ok(engine.clone()),
        &Ctx::silent(),
    )
    .unwrap();
    assert!(engine.inspect(Path::new(&report.package_path), passcode, &Ctx::silent()).unwrap()["report"].is_array());
}

#[test]
fn damaged_wrong_or_rejected_output_is_never_published() {
    for (behaviour, expected) in [
        (r#"echo damaged > "$output/data/level.dat""#, "level.dat differs"),
        (r#"rm "$output/data/level.dat""#, "missing from the package"),
        (r#"echo '{"contentId":"UP0000-XXXX00000_00-0000000000000000"}' > "$output/sce_sys/param.json""#, "content ID"),
        (r#"echo 'ERROR: cannot unpack' >&2; exit 2"#, "cannot unpack"),
    ] {
        let s = setup(false);
        let engine = stand_in(&s.root, behaviour);
        let error =
            package::build(&s.ws.dirs, &s.source, &Default::default(), &engine, &no_signer(), "job-x", &Ctx::silent())
                .unwrap_err()
                .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
        assert_eq!(published(&s), ["failed-job-x"], "{expected}");
    }
}

/// A dump as seen in practice: older SELF header and an AMPR module in fakelib/.
fn legacy_dump() -> Setup {
    let s = setup(false);
    let root = s.ws.files();
    let eboot = root.join("eboot.bin");
    let mut data = fs::read(&eboot).unwrap();
    data[..4].copy_from_slice(&[0x4F, 0x15, 0x3D, 0x1D]);
    fs::write(eboot, data).unwrap();
    fs::create_dir_all(root.join("fakelib")).unwrap();
    fs::write(root.join("fakelib/libSceAmpr.sprx"), b"ampr").unwrap();
    fs::write(root.join("fakelib/libSceAgc.sprx"), b"agc").unwrap();
    s
}

const UPGRADE_HEADER: &str = r#"printf '\124\024\365\356' | dd of="$output/eboot.bin" bs=1 conv=notrunc 2>/dev/null
rm -f "$output/fakelib/libSceAmpr.sprx""#;

#[test]
fn accepts_only_the_changes_the_tool_is_known_to_make() {
    let behaviour = UPGRADE_HEADER.to_string();
    let s = legacy_dump();
    let engine = stand_in(&s.root, &behaviour);
    let report =
        package::build(&s.ws.dirs, &s.source, &Default::default(), &engine, &no_signer(), "job-h", &Ctx::silent())
            .unwrap();
    assert_eq!(report.status, "verified");
    assert_eq!(report.files_compared, 3, "{report:?}");
    assert!(report.warnings.iter().any(|w| w.contains("SELF header") && w.contains("eboot.bin")), "{report:?}");
    assert!(report.warnings.iter().any(|w| w.contains("libSceAmpr.sprx was left out")), "{report:?}");

    // One more changed byte, a different new header, or another missing file is still refused.
    for (extra, expected) in [
        (r#"printf 'X' | dd of="$output/eboot.bin" bs=1 seek=200 conv=notrunc 2>/dev/null"#, "eboot.bin differs"),
        (r#"printf 'ABCD' | dd of="$output/eboot.bin" bs=1 conv=notrunc 2>/dev/null"#, "eboot.bin differs"),
        (r#"rm "$output/fakelib/libSceAgc.sprx""#, "libSceAgc.sprx is missing"),
    ] {
        let s = legacy_dump();
        let engine = stand_in(&s.root, &format!("{behaviour}\n    {extra}"));
        let error =
            package::build(&s.ws.dirs, &s.source, &Default::default(), &engine, &no_signer(), "job-n", &Ctx::silent())
                .unwrap_err()
                .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn raw_executables_need_the_signing_helper() {
    let s = setup(true);
    let engine = stand_in(&s.root, "");
    let check = package::preflight(
        &s.ws.dirs,
        &s.source,
        &Default::default(),
        &Ok(engine.clone()),
        &no_signer(),
        &Ctx::silent(),
    )
    .unwrap();
    assert!(check.problems.iter().any(|p| p.contains("fake signing")), "{:?}", check.problems);
    assert_eq!(check.engine_kind, Some(EngineKind::FpkgCli));
    assert!(package::build(&s.ws.dirs, &s.source, &Default::default(), &engine, &no_signer(), "job-r", &Ctx::silent())
        .is_err());
    assert!(published(&s).is_empty());

    let helper = Ok(signer(&s.root));
    let report =
        package::build(&s.ws.dirs, &s.source, &Default::default(), &engine, &helper, "job-s", &Ctx::silent()).unwrap();
    assert_eq!(report.status, "verified");
    // Signing happened in staging only.
    let working = elf::inspect(&fs::read(s.ws.files().join("eboot.bin")).unwrap());
    assert_eq!(working.kind, elf::Kind::Elf);
}

#[test]
fn bulk_job_backports_then_builds_and_stops_when_the_backport_cannot_run() {
    let s = setup(false);
    stand_in(&s.root, "");
    let app = App::open(&s.root.join("appdata"), Arc::new(|_, _| {})).unwrap();
    let mut settings = app.settings();
    settings.fpkg_cli_path = s.root.join("fpkg-cli").to_string_lossy().into_owned();
    app.save_settings(settings).unwrap();

    // One game above the target, one already at it, one that cannot be modified.
    let dumps = s.root.join("bulk");
    for (name, sdk, flags) in [("PPSA11111", 9, 0), ("PPSA22222", 4, 0), ("PPSA33333", 9, 0x2)] {
        let folder = dumps.join(name);
        fs::create_dir_all(folder.join("sce_sys")).unwrap();
        let eboot = elf::fixtures::fake_self(sdk, 0x3100_0000_0000_0002, flags);
        fs::write(folder.join("eboot.bin"), eboot).unwrap();
        let param = format!(
            r#"{{"titleId":"{name}","contentId":"UP9000-{name}_00-SYNTHETICFIXTURE","contentVersion":"01.000.000","applicationDrmType":"free","sdkVersion":"0x0{sdk}00000000000000"}}"#
        );
        fs::write(folder.join("sce_sys/param.json"), param).unwrap();
    }
    let games = app.add_folder(&dumps, &Ctx::silent()).unwrap().added;
    let jobs: Vec<i64> =
        games.iter().map(|g| app.enqueue(*g, Spec::BackportAndBuild { target_sdk: 4 }).unwrap()).collect();
    let started = Instant::now();
    let done: Vec<_> = jobs
        .iter()
        .map(|id| loop {
            let job = app.db.job(*id).unwrap();
            if !matches!(job.status.as_str(), "queued" | "running") {
                break job;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "job {id} did not finish");
            std::thread::sleep(Duration::from_millis(20));
        })
        .collect();
    for job in &done {
        let expected = if job.key == "PPSA33333" { "failed" } else { "completed" };
        assert_eq!(job.status, expected, "{} {:?}", job.key, job.error);
    }
    let mut built: Vec<String> = app.db.packages().unwrap().into_iter().map(|p| p.key).collect();
    built.sort();
    assert_eq!(built, ["PPSA11111", "PPSA22222"]);
}

#[test]
fn cleanup_after_a_build_leaves_only_the_package() {
    cleanup_after(Spec::BackportAndBuild { target_sdk: 4 });
}

/// "Convert to PKG": no backup is made, and the package still unlocks cleanup.
#[test]
fn converting_the_dump_as_it_is_needs_no_backup() {
    let options = package::Options { source: package::Source::Dump, ..Default::default() };
    cleanup_after(Spec::Build { options });
}

fn cleanup_after(build: Spec) {
    let converts = matches!(build, Spec::Build { .. });
    let s = setup(false);
    stand_in(&s.root, "");
    let app = App::open(&s.root.join("appdata"), Arc::new(|_, _| {})).unwrap();
    let mut settings = app.settings();
    settings.fpkg_cli_path = s.root.join("fpkg-cli").to_string_lossy().into_owned();
    app.save_settings(settings).unwrap();
    let game = app.add_folder(&s.source, &Ctx::silent()).unwrap().added[0];
    let run = |spec: Spec| {
        let id = app.enqueue(game, spec).unwrap();
        let started = Instant::now();
        loop {
            let job = app.db.job(id).unwrap();
            if !matches!(job.status.as_str(), "queued" | "running") {
                break job;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "job {id} did not finish");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // Without a verified package nothing is deleted.
    let early = run(Spec::Cleanup);
    assert!(early.error.unwrap().contains("no verified package"));
    let built = run(build);
    assert_eq!(built.status, "completed", "{:?}", built.error);
    assert_eq!(s.source.join("_PS5PKG/Original").exists(), !converts);
    let package = app.db.packages().unwrap().remove(0);

    // A package that changed since the build stops the cleanup.
    let bytes = fs::read(&package.path).unwrap();
    fs::write(&package.path, b"changed").unwrap();
    assert!(run(Spec::Cleanup).error.unwrap().contains("nothing was deleted"));
    assert!(s.source.join("eboot.bin").is_file());
    fs::write(&package.path, &bytes).unwrap();

    let done = run(Spec::Cleanup);
    assert_eq!(done.status, "completed", "{:?}", done.error);
    let left: Vec<PathBuf> = fs::read_dir(&s.source).unwrap().map(|e| e.unwrap().path()).collect();
    let kept = app.db.packages().unwrap().remove(0);
    assert_eq!(left, [PathBuf::from(&kept.path)]);
    assert!(kept.exists && kept.sha256 == package.sha256);
    assert_eq!(fs::read(&kept.path).unwrap(), bytes);
    assert!(app.db.games().unwrap().is_empty());
}

#[test]
fn only_a_real_fpkg_cli_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Engine::fpkg_cli("", None).is_err());
    let other = dir.path().join("something-else");
    script(&other, "#!/bin/sh\n");
    assert!(Engine::fpkg_cli(&other.to_string_lossy(), None).is_err());
    let impostor = dir.path().join("fpkg-cli");
    script(&impostor, "#!/bin/sh\necho hello\n");
    let engine = Engine::fpkg_cli(&impostor.to_string_lossy(), None).unwrap();
    assert!(engine.info(&Ctx::silent()).unwrap_err().to_string().contains("is not PSVIETHOA"));
    assert!(engine.fake_sign(&impostor, &other, &Ctx::silent()).is_err());
}
