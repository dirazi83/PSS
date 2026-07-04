# PlayStation Studio v1.0.6 — Release Notes

**Headline:** MkPFS **0.0.9** + a new **exFAT** output format, and a much smaller download.

---

## 🧩 MkPFS engine → 0.0.9

The bundled PS5 engine is updated from 0.0.8 to **0.0.9**:

- **Pure-Python exFAT** writer/reader — cross-platform, no external tools.
- Multicore compression for the fused exFAT path and faster unpacking (**zlib-ng** backend).
- Memory-safety: bounded in-flight blocks in the multi-worker encoder.
- Sanity fixes (excludes OS metadata from verification comparisons).

Existing PFS output is unchanged: PlayStation Studio packs pure PFS via `--raw`, so
`.ffpfsc` / `.ffpfs` are byte-compatible with before (verified: valid image, 0 errors).

## 🗜 New exFAT output format

The PS5 compressor's **Output format** now offers three choices:

- **Compressed PFS · `.ffpfsc`** — smallest, decompressed on the console.
- **Uncompressed PFS · `.ffpfs`** — larger, full read speed.
- **exFAT · `.exfat`** — a raw exFAT image (new). Cross-platform, no OSFMount. Larger than PFS
  (it's an uncompressed filesystem image) but simple and broadly compatible.

All three mount under ShadowMountPlus / MicroMount.

## 📦 Much smaller download

v1.0.5 ballooned to ~200–241 MB because the Fluent UI pulls in full PySide6. The app only
actually loads 6 Qt modules, so ~46 unused ones (WebEngine, Qt3D, Quick/QML, Multimedia,
Charts, Pdf, …) are now excluded from the build — bringing the size back down.

## 📘 For developers

Added **`docs/DEVELOPING.md`** — a codebase map + recipes for adding a left-nav section, a
pack option, or a remote-install method.

## 💻 Downloads

- Windows 10/11 (x64): `PlayStation-Studio-Windows.zip`
- macOS (Apple Silicon): `PlayStation-Studio-macOS.zip`

Builds are unsigned — macOS right-click → **Open**; Windows **More info → Run anyway**.

## 🙏 Credits

PS5 engine: **MkPFS 0.0.9** by PSBrew. UI: **PySide6-Fluent-Widgets** by zhiyiYo. PS4 install:
**Remote PKG Installer** by flatz. PS5 install: **etaHEN** DPI.
