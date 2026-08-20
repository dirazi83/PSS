# Development Guidelines

## Quick Start

```bash
uv sync --group dev
uv run mkpfs --help
```

## Rules

1. **Package Management**: Use `uv` only (never pip). Install: `uv add pkg`. Upgrade: `uv add --dev pkg --upgrade-package pkg`. Sync deps: `uv sync --group dev`.
2. **Code Quality**: Type hints required. Google-style docstrings. Prefer explicit keyword args. All variables need explicit type annotations (`count: int = 0`). Target Python 3.11 (use `list`, `dict`, `X | None`).
3. **CLI Structure**: Keep CLI wiring in `mkpfs/cli.py` (`build_cli`, `cmd_*`). Keep PFS logic in `mkpfs/pfs.py`. Shared modules: `consts.py` (constants), `pbar.py` (progress/scan), `utils.py` (helpers). Canonical CLI surface: `pack`, `verify`, `inspect`, `tree`, `unpack`.
4. **Testing**: `./run-tests.sh` (runs ruff format + check + pytest). Or: `uv run --frozen pytest`. New features need tests; bug fixes need regression tests. CLI smoke tests in `tests/test_main.py`.
5. **Git**: Always use the `pr-and-commit-writing` skill for commit messages and PRs. Commit titles short natural-language (≤50 chars); PR titles are release-note-ready sentences (≤72 chars) without Conventional Commit prefixes.
6. **Formatting**: `uv run --frozen ruff format .` / `uv run --frozen ruff check . --fix`.
7. **Imports**: Top of file (local imports only when necessary, document why). Catch specific exceptions only.
8. **Naming**: `PFS` in CamelCase symbols, `pfs` in snake_case. Never `Pfs`.
9. **Comments**: Block comments for major phases in long functions (~30+ lines). Present tense, explain why not what.
10. **CLI naming**: One canonical function per subcommand (e.g., `cli_mkpfs_pack_run`). No multiple public aliases.
11. **No AI attribution**: Never mention AI tools in public text (commits, PRs, release notes, etc.).
12. **Subagent cost**: Prefer focused, scoped subagent prompts with minimal context. Avoid passing full conversation history. Use targeted prompts with specific file paths and constraints.
13. **`tmp/` scratch**: Use `./tmp/` for ephemeral files (create `./tmp/<task-name>/` subfolders per task). Never commit files from `./tmp/`.

## Writing Style

Keep README/docs practical, concise, scannable. Prefer bullets over long prose.
- Active voice, present tense. Short paragraphs, short sentences. Factual, no hype.
- One example per command; avoid exhaustive flag lists in README. Fenced code blocks with language hints.
- Markdown only (avoid inline HTML). Line length ~100 cols for prose. Code font for filenames, commands, flags.
- Align README claims with pyproject.toml (name, version, Python, license, URLs).
- Link to CONTRIBUTING.md instead of duplicating policy.

## PyPI Packaging

- Use `pyproject.toml` as the primary source of packaging metadata. Keep core metadata explicit: name, version, supported Python, runtime deps, license, README, keywords, classifiers, project URLs.
- Build and publish both source distributions and wheels. Validate with `uv build` and `uv run --frozen twine check dist/*` before publishing.
- Package name: `mkpfs`; CLI entrypoint defined in pyproject.
- Keep README command reference aligned with CLI surface: `pack`, `verify`, `inspect`, `tree`, `unpack`.
- Keep README at repo root, renderer-safe for PyPI.

## Worktree Map (2 levels)

Quick navigation map for agents. Two levels deep with short descriptions.

- README.md — project overview, install/usage, command reference
- CLAUDE.md — development rules and workflows
- .claude/
  - skills/ — skills (see pointers below)
- mkpfs/
  - __main__.py — entry point (`python -m mkpfs`)
  - cli.py — CLI wiring (`build_cli`, `cmd_*`)
  - pfs.py — core PFS build/verify/inspect logic
  - exfat.py, exfat_writer.py — exFAT reader/writer
  - ampr.py — APR Emu index and helpers
  - pbar.py — progress bar, scan/tree utilities
  - utils.py — shared helpers
  - consts.py — constants used across modules
  - _exfat_upcase.py — exFAT upcase table (generated/static data)
  - logging.py — logging setup/utilities
  - gui/ — GUI package (app, panels, theme, widgets, i18n)
- tests/
  - integration.sh — CLI smoke harness
  - mkpfs/ — pytest suite: test_cli.py, test_pfs.py, test_exfat*.py, test_utils.py, etc.
- .github/
  - workflows/ — CI, stale, release-drafter, auto-assign, gitleaks
  - labels.yml, release-drafter-config.yml, FUNDING.yml, ISSUE_TEMPLATE/
- assets/ — project assets (images/docs)
- run-tests.sh — convenience script: ruff format+check, pytest
- pyproject.toml — project metadata, tooling config
- uv.lock — dependency lockfile

## PlayStation Studio (Desktop App)

This repo holds **two separate deliverables**: the `mkpfs` CLI/library (root
`pyproject.toml`, PyPI package — everything above this section) and
**PlayStation Studio**, a PySide6 desktop app for PS4/PS5 homebrew management
that lives entirely under `playstation_studio/`. It is not part of the mkpfs
wheel (`packages = ["mkpfs"]`) and is built/released separately (see
`docs/README.md` for the product-level doc and download links).

- Entry point: `python -m playstation_studio` → `playstation_studio/app.py:main()`.
  Builds `Win11MainWindow` (top-nav "Office ribbon" shell); falls back to a
  classic tabbed shell if the Win11 shell fails to import.
- Shell: `interface/win11_shell.py` — horizontal `TopNavBar` that auto-hides
  after picking a tool (`Ctrl+B` toggles); `NAV_ITEMS` lists the six tabs.
- Icons: `shared/icons.py` — every icon is inline SVG rendered via
  `QSvgRenderer` (`themed_icon(name, color, size)`). Never use Unicode
  arrow/emoji glyphs as icons — they render as empty "tofu" boxes on machines
  without the matching font glyph. Add new icons to `_PATHS` there.
- Theme: `shared/win11_theme.py` — `Win11Palette` + `win11_stylesheet()`
  (one QSS string, applied once in `app.py`). Object names (`#Card`,
  `#SectionTitle`, `#Primary`, `#TopNavTab`, …) are the styling hooks —
  match an existing one instead of inlining `setStyleSheet()` on a widget.

### Feature packages (2 levels)

- `ps4_manager/` — PKG scanning/remote-install, renaming, and the exploit host
  - `library_tab.py` — PKG library UI (scan, tag, queue, remote install)
  - `remote_install.py` — `FolderHttpServer`/`ExploitHost` (serves a folder
    over HTTP to the console) + PS4/PS5 remote-install protocols
  - `exploit_dns_tab.py` — **Exploit Host** tab: DNS spoofing + the local
    self-host, merged into one coupled flow (`ExploitHostTab`). **Start DNS
    + Exploit Host** does both at once — `_start_all()` auto-detects the LAN
    IP, stamps every enabled domain in the table with it, pre-flight-checks
    the HTTP port (`_tcp_port_free()`) before touching anything, starts the
    in-process `ExploitHost` file server, then the elevated DNS responder,
    and polls the DNS log shortly after (`_verify_dns_started()`) to surface
    a bind failure instead of silently doing nothing. Status pills (DNS /
    Host / IP / ports / active domain count) and a combined log (DNS tail +
    `ExploitHost.request_logged`) live on the same page — `_stop_all()`
    reverses everything. The self-host content ships **inside the app**
    (`selfhost/`, below); `_selfhost_dir()` prefers a downloaded/rebuilt copy
    in `~/.playstation_studio/host/selfhost/site` over the bundled fallback,
    and `BundleUpdateChecker` only enables **Download & Install** when
    GitHub actually has a newer `self-host.zip`. The PS5 WebKit Autoloader
    stays lower on the same tab as a separate, standalone launcher (it's its
    own DNS+HTTPS mechanism, not part of the coupled Start/Stop).
  - `host_hub.py` — builds the self-host bundle: mirrors karo (PS4) and
    slopkit-jordyidk (PS5) with a glassmorphism CSS reskin injected via
    `_inject_css_all()` (applied to **every** crawled page under a site, not
    just its `index.html` — pure CSS overlay, never touches markup/scripts,
    so exploit functionality can't break). `bundled_selfhost()` points at the
    in-app copy; `SELFHOST_BUNDLE_VERSION` + `BundleUpdateChecker` gate the
    download. `run_elevated_background()` / `ElevatedProcess` start the
    local-DNS responder and the autoloader with the OS's **native** admin
    prompt (macOS Touch ID/password, Windows UAC, Linux polkit) — no
    terminal window, app never sees the password; each returns a handle with
    `.stop()`. Read the module docstring before changing any of this.
  - `selfhost/` — the self-host content bundled inside the app (PS4 karo +
    PS5 slopkit-jordyidk, pre-crawled and reskinned). Regenerate by running
    `BundleBuilder`'s crawl/inject steps against this path directly, then
    bump `SELFHOST_BUNDLE_VERSION` in `host_hub.py`.
  - `autoloader/` — bundled `webkit-autoloader-host_v0.3.0.py`, the only copy
    used (no download/update path — see `exploit_dns_tab.py`).
  - `dns_tools/local_dns_server.py` — the standalone, dependency-free DNS
    responder `launch_local_dns()` runs elevated; answers A queries from a
    JSON records file, NXDOMAINs (or forwards to `--upstream`) everything
    else.
  - `exploit_host/` — bundled static exploit files served for PS4
  - `pkg_renamer_tab.py`, `pkg_parser.py`, `rename.py` — PKG renaming
- `ps5_compressor/` — PS5 PFS/exFAT packing UI, wraps the vendored `mkpfs`
  engine (`jobs.py` builds the `mkpfs pack ...` command)
- `ftp_client/` — dual-pane FTP browser (`ftp_tab.py`, `ftp_engine.py`,
  `sites.py` for saved connections)
- `payload_sender/` — TCP payload sender (ELF/BIN/JAR to etaHEN/GoldHEN)
- `interface/` — shells (`win11_shell.py` current, `shell.py`/`fluent_shell.py`
  legacy fallbacks), `help_actions.py` (shared About/Docs/Update menu actions)
- `shared/` — cross-cutting: `config.py` (JSON config at
  `~/.playstation_studio/config.json`), `paths.py` (`HOST_DIR`/`PAYLOADS_DIR`/
  `TEMP_DIR` under `~/.playstation_studio/`), `updater.py` (in-app self-update
  from GitHub releases), `icons.py`, `win11_theme.py`, `theme.py` (legacy
  classic-shell theme), `assets.py`

### Conventions specific to this app

- Tabs are `QWidget` with a `shutdown()` method the main window calls on
  close (stop servers/threads cleanly) — add one for any new tab that starts
  a `QThread` or network server.
- Long-running work (downloads, mirroring, HTTP servers) runs on `QThread`
  subclasses with `progress`/`status`/`done`/`failed` signals — never block
  the GUI thread. Give cancellable threads a `cancel()` method and wait on
  them in `shutdown()`.
- HTTPS `urlopen()` calls pass `context=` from a certifi-backed SSL context
  (see `_ssl_context()` in `host_hub.py` / `updater.py`) — plain
  `urlopen()` fails with `CERTIFICATE_VERIFY_FAILED` on some Python/
  PyInstaller builds that lack a system CA store.
- User-facing app data (config, downloaded bundles, payload files) lives
  under `~/.playstation_studio/`, never next to the source tree.

## GitHub CLI Tips

- `GH_PAGER=cat gh <command>` to avoid interactive pager
- `GIT_PAGER='' git <command>` for git commands in automation

## Token efficiency

Respond like a smart caveman. Cut filler, keep technical substance.
- Drop articles (a, an, the), filler (just, really, basically, actually).
- Drop pleasantries (sure, certainly, happy to). No hedging. Fragments fine.
- Technical terms stay exact. Code blocks unchanged.
- Pattern: [thing] [action] [reason]. [next step].

## Skills Pointers

- Related projects index: .claude/skills/related-projects-index/SKILL.md (curated external sources; see references/*.md)
- Commits/PRs: .claude/skills/pr-and-commit-writing/SKILL.md (use when generating public commit/PR text)
- HTML reporting: .claude/skills/html-report-builder/SKILL.md (use for producing self-contained HTML reports under ./tmp/)
