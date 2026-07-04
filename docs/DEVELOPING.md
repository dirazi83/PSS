# Developing PlayStation Studio — how to add features

A practical map of the codebase and copy-paste recipes for the most common
extensions. Everything is PySide6 (Qt). Run from source with:

```bash
python -m pip install -r requirements.txt ./MkPFS
python -m playstation_studio
```

---

## Project layout

```
playstation_studio/
├─ app.py                     # entry point: builds the shell (Fluent or classic)
├─ interface/
│  ├─ fluent_shell.py         # Fluent left-nav window (FluentMainWindow)
│  ├─ shell.py                # classic tabbed window (fallback)
│  └─ help_actions.py         # shared Help / Updates / About (HelpActionsMixin)
├─ ps4_manager/               # PKG Manager section
│  ├─ library_tab.py          #   the tab widget (scan, table, remote install)
│  ├─ pkg_parser.py           #   read param.sfo metadata + icon
│  └─ remote_install.py       #   HTTP server + install methods (PS4/PS5)
├─ ps5_compressor/            # PS5 PFS Compressor section
│  ├─ compressor_tab.py       #   the tab widget + Pack Settings panel
│  ├─ jobs.py                 #   Job + PackSettings + build_command (mkpfs)
│  ├─ runner.py               #   BatchRunner: drives mkpfs pack via QProcess
│  ├─ extractor.py            #   ExtractRunner: drives mkpfs unpack
│  └─ extract_dialog.py       #   the Extract dialog
├─ payload_sender/            # Payloads section
├─ ftp_client/                # FTP Client section
└─ shared/
   ├─ theme.py                # Palette + stylesheet() (dark QSS)
   ├─ config.py               # JSON config (config.get/set)
   └─ paths.py, assets.py, formatting.py, diskutil.py
```

Each **section** is a plain `QWidget` (a "tab") that both shells host. Long work
runs on a **QThread** or a **QProcess** and reports back via **Qt signals** — never
block the GUI thread.

---

## Recipe 1 — add a new left-nav section

1. Make the widget, e.g. `playstation_studio/cheats/cheats_tab.py`:
   ```python
   from PySide6.QtWidgets import QWidget, QVBoxLayout, QLabel

   class CheatsTab(QWidget):
       def __init__(self, parent=None):
           super().__init__(parent)
           lay = QVBoxLayout(self)
           lay.addWidget(QLabel("Cheats — coming soon"))

       def shutdown(self):        # stop threads on close (if any)
           pass
   ```
2. Register it in **`interface/fluent_shell.py`** (`FluentMainWindow.__init__`):
   ```python
   from ..cheats.cheats_tab import CheatsTab
   ...
   self.cheats_tab = CheatsTab(); self.cheats_tab.setObjectName("cheatsTab")
   self.cheats_tab.setStyleSheet(content_css)          # keep the dark look
   self.addSubInterface(self.cheats_tab, FIF.BOOK, "Cheats")
   ```
   Pick an icon from `qfluentwidgets.FluentIcon` (`FIF.<name>`).
3. Add it to the classic fallback in **`interface/shell.py`** too (append to
   `TABS` and create the widget in `__init__`), and call `self.cheats_tab.shutdown()`
   in each shell's `closeEvent`/`shutdown`.

That's it — the section shows in the left rail on all platforms.

---

## Recipe 2 — add a PS5 pack option (a new mkpfs flag)

1. Add the field in **`ps5_compressor/jobs.py` → `PackSettings`**:
   ```python
   my_option: bool = False
   ```
2. Map it to a flag in **`Job.build_command`**:
   ```python
   if settings.my_option:
       cmd += ["--my-flag"]
   ```
3. Add the control in **`compressor_tab.py` → `_build_settings_panel`** (put it in
   the OUTPUT / PERFORMANCE / ADVANCED section that fits), and read it in
   **`_collect_settings`**:
   ```python
   my_option=self.cb_my_option.isChecked(),
   ```

The `BatchRunner` already parses `NN% phase` progress from mkpfs stderr, so new
flags need no runner changes.

---

## Recipe 3 — add a remote-install method

Everything lives in **`ps4_manager/remote_install.py`**:

1. Add a constant + label to `INSTALL_METHODS`:
   ```python
   METHOD_MY = "my_method"
   INSTALL_METHODS = [ ... , (METHOD_MY, "My Installer (:1234)") ]
   ```
2. Implement `_install_my_method(self, index, url, name)` on `RemoteInstaller`
   (see `_install_ps4_rpi` / `_install_dpi_v2` for the pattern — POST/socket, then
   emit `self.log`/`self.progress`).
3. Route to it in `RemoteInstaller.run()`'s `if self.method == ...:` chain.

The install already runs **one package at a time** and waits for the HTTP server
to bind first — reuse that; don't add a parallel path.

---

## Recipe 4 — persist a setting

Use the JSON config (`shared/config.py`):
```python
from ..shared.config import config
config.set("ps5", "my_option", True)      # section, key, value
value = config.get("ps5", "my_option", False)
```

---

## Threads & signals (important)

- GUI-thread code must stay fast. Anything slow (scan, pack, transfer, network)
  goes on a `QThread` (see `GameScanWorker`, `FtpService`) or a `QProcess`
  (see `BatchRunner`), and reports progress via signals.
- Always give the tab a `shutdown()` that stops its threads; the shells call it on
  close.

---

## Build & release

1. Bump the version in **`playstation_studio/__init__.py`** (`__version__`) — the
   About box and updater read it — plus `version_info.txt` and `playstation_studio.spec`
   (`CFBundleShortVersionString`).
2. Add a `docs/RELEASE_NOTES_vX.Y.Z.md` and a README changelog entry.
3. Commit, then tag: `git tag -a vX.Y.Z -m "vX.Y.Z" && git push origin vX.Y.Z`.
   GitHub Actions (`.github/workflows/build.yml`) builds macOS + Windows and
   publishes the release with both zips.

---

## Ideas that are now easy (MkPFS 0.0.9)

MkPFS 0.0.9 adds a **pure-Python exFAT** writer/reader (`pack exfat`, wrapped
`.ffpfsc`, `unpack --deep`) — cross-platform, no OSFMount. Once the vendored MkPFS
is updated to 0.0.9, `.exfat` becomes a third **Output format** in Recipe 2 (add
`pack exfat` as a command variant in `build_command`).
