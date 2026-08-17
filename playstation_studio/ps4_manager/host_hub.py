"""Unified PS4 + PS5 self-host bundle.

One local host that serves a modern chooser page. PS4 goes straight to the
karo mirror, PS5 goes straight to the slopkit (jordyidk) mirror — no extra
selection step. Both mirrored pages get a pure-CSS glassmorphism reskin
(their markup/scripts are left untouched, so nothing about them can break).

Content sources (authorised homebrew hosts, mirrored for offline use):

* PS4 → ``http://karo218.ir/``
* PS5 → ``https://jordyidk.github.io/slopkit/``

Two ways to get the bundle onto a machine:

* :class:`BundleDownloader` fetches a prebuilt ``self-host.zip`` (e.g. from a
  GitHub release), extracts it and reports the folder to serve — the app can
  then auto-select the path so the user only presses Start/Stop.
* :class:`BundleBuilder` mirrors the sites live and zips them, producing the
  ``self-host.zip`` to upload once.

Separately, :class:`AutoloaderDownloader` fetches the standalone
``ps5-webkit-autoloader`` host script (a ``.py`` a user runs themselves, not a
static site) — either the pinned release or the newest ``.py`` asset.

Nothing copyrighted is bundled in the repo; mirrors are fetched at run time.
"""

from __future__ import annotations

import json
import re
import shutil
import ssl
import urllib.parse
import urllib.request
import zipfile
from collections.abc import Callable
from pathlib import Path

from PySide6.QtCore import QThread, Signal

_UA = {"User-Agent": "PlayStation-Studio-Hub"}


def _ssl_context() -> ssl.SSLContext:
    """A verifying SSL context backed by certifi's CA bundle. python.org and
    PyInstaller builds often lack a usable system CA store, which otherwise
    fails HTTPS with CERTIFICATE_VERIFY_FAILED (as GitHub codeload does).
    """
    try:
        import certifi

        return ssl.create_default_context(cafile=certifi.where())
    except Exception:
        return ssl.create_default_context()


_SSL = _ssl_context()

# Primary source mirrored per console: (slug, url). The bundle links straight
# to this — no selection step for the user.
PS4_SITES = [
    ("karo", "http://karo218.ir/"),
]
PS5_SITES = [
    ("slopkit-jordyidk", "https://jordyidk.github.io/slopkit/"),
]

_ASSET_RE = re.compile(r'(?:href|src)\s*=\s*["\']([^"\'#?]+)["\']', re.IGNORECASE)


def crawl_site(
    url: str,
    dest: Path,
    *,
    max_pages: int = 120,
    on_progress: Callable[[str], None] | None = None,
    is_cancelled: Callable[[], bool] | None = None,
) -> int:
    """Best-effort, depth-limited same-origin mirror of ``url`` into ``dest``.

    Returns the number of files saved. Safe to call from a worker thread.
    """
    url = url if "://" in url else f"http://{url}"
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    base = urllib.parse.urlsplit(url)
    base_host = base.netloc
    # GitHub Pages projects live under a sub-path; keep the crawl inside it.
    base_prefix = base.path if base.path.endswith("/") else base.path.rsplit("/", 1)[0] + "/"

    queue: list[str] = [url]
    seen: set[str] = set()
    saved = 0
    while queue and len(seen) < max_pages:
        if is_cancelled and is_cancelled():
            break
        cur = queue.pop(0)
        if cur in seen:
            continue
        seen.add(cur)
        parts = urllib.parse.urlsplit(cur)
        if parts.netloc and parts.netloc != base_host:
            continue
        try:
            req = urllib.request.Request(cur, headers=_UA)
            with urllib.request.urlopen(req, timeout=20, context=_SSL) as r:
                ctype = r.headers.get("Content-Type", "")
                data = r.read()
        except OSError as e:
            if on_progress:
                on_progress(f"skip {cur} ({e})")
            continue

        # Map the URL path to a local file under dest, dropping the base prefix.
        rel = parts.path or "/"
        if rel.startswith(base_prefix):
            rel = rel[len(base_prefix) :]
        rel = rel.lstrip("/") or "index.html"
        if rel.endswith("/"):
            rel += "index.html"
        out = dest / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(data)
        saved += 1
        if on_progress:
            on_progress(f"Saved {rel}  ({saved})")

        if "html" in ctype or rel.endswith((".html", "/")):
            text = data.decode("utf-8", "ignore")
            for m in _ASSET_RE.findall(text):
                nxt = urllib.parse.urljoin(cur, m)
                np = urllib.parse.urlsplit(nxt)
                if np.netloc == base_host and np.path.startswith(base_prefix) and nxt not in seen:
                    queue.append(nxt)
    return saved


def build_selector(dest: Path) -> Path:
    """Write the modern PS4/PS5 chooser ``index.html`` into ``dest``."""
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "index.html").write_text(_SELECTOR_HTML, encoding="utf-8")
    return dest


def _inject_css(html_path: Path, css: str) -> None:
    """Insert a ``<style>`` override just before ``</head>``.

    Pure CSS injection: the page's own markup, inline styles and scripts are
    left untouched, so its buttons/handlers keep working exactly as before —
    only the visual chrome changes.
    """
    if not html_path.exists():
        return
    text = html_path.read_text(encoding="utf-8", errors="ignore")
    lowered = text.lower()
    idx = lowered.find("</head>")
    block = f"<style>\n{css}\n</style>\n"
    text = text[:idx] + block + text[idx:] if idx != -1 else block + text
    html_path.write_text(text, encoding="utf-8")


class BundleBuilder(QThread):
    """Mirror the PS4 + PS5 sources, write the choosers, and zip the result."""

    progress = Signal(str)
    done = Signal(str)  # path to self-host.zip
    failed = Signal(str)

    def __init__(self, dest: Path, parent: object = None) -> None:
        super().__init__(parent)
        self.dest = Path(dest)
        self._cancel = False

    def cancel(self) -> None:
        self._cancel = True

    def run(self) -> None:
        try:
            self.dest.mkdir(parents=True, exist_ok=True)
            build_selector(self.dest)
            # Each console has exactly one primary source — mirror it straight
            # into ps4/<slug>/ or ps5/<slug>/ and reskin it in place.
            for label, sites, sub, css in (
                ("PS4", PS4_SITES, "ps4", _KARO_GLASS_CSS),
                ("PS5", PS5_SITES, "ps5", _JORDYIDK_GLASS_CSS),
            ):
                console_dir = self.dest / sub
                console_dir.mkdir(parents=True, exist_ok=True)
                for slug, url in sites:
                    if self._cancel:
                        self.progress.emit("Cancelled.")
                        self.failed.emit("Cancelled")
                        return
                    self.progress.emit(f"{label} · {slug}: {url}")
                    target = console_dir / slug
                    crawl_site(
                        url,
                        target,
                        on_progress=self.progress.emit,
                        is_cancelled=lambda: self._cancel,
                    )
                    _inject_css(target / "index.html", css)
            self.progress.emit("Zipping bundle…")
            zip_base = self.dest.parent / "self-host"
            archive = shutil.make_archive(str(zip_base), "zip", str(self.dest))
            self.done.emit(archive)
        except Exception as e:  # surface any build error to the UI
            self.failed.emit(str(e))


class BundleDownloader(QThread):
    """Download a ``self-host.zip`` and extract it, reporting the served folder."""

    progress = Signal(int)  # 0..100 (-1 = indeterminate)
    status = Signal(str)
    done = Signal(str)  # folder to serve
    failed = Signal(str)

    def __init__(self, url: str, dest: Path, parent: object = None) -> None:
        super().__init__(parent)
        self.url = url
        self.dest = Path(dest)

    def run(self) -> None:
        try:
            self.dest.mkdir(parents=True, exist_ok=True)
            zip_path = self.dest / "self-host.zip"
            self.status.emit("Downloading self-host bundle…")
            req = urllib.request.Request(self.url, headers=_UA)
            with urllib.request.urlopen(req, timeout=30, context=_SSL) as r:
                total = int(r.headers.get("Content-Length", 0) or 0)
                got = 0
                with open(zip_path, "wb") as f:
                    while True:
                        chunk = r.read(262144)
                        if not chunk:
                            break
                        f.write(chunk)
                        got += len(chunk)
                        self.progress.emit(int(got / total * 100) if total else -1)

            self.status.emit("Extracting…")
            out = self.dest / "site"
            if out.exists():
                shutil.rmtree(out, ignore_errors=True)
            out.mkdir(parents=True, exist_ok=True)
            with zipfile.ZipFile(zip_path) as z:
                z.extractall(out)

            # Serve the folder that actually contains index.html.
            served = out
            if not (served / "index.html").exists():
                inner = next((p for p in out.iterdir() if p.is_dir()), None)
                if inner and (inner / "index.html").exists():
                    served = inner
            self.done.emit(str(served))
        except (OSError, zipfile.BadZipFile, ValueError) as e:
            self.failed.emit(str(e))


_SELECTOR_HTML = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Self-Host</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; }
  html, body { height: 100%; margin: 0; }
  body {
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif; color: #eef2f8;
    background:
      radial-gradient(60vw 60vw at 10% 6%, rgba(79,157,255,.45), transparent 60%),
      radial-gradient(55vw 55vw at 90% 94%, rgba(126,224,162,.40), transparent 60%),
      radial-gradient(50vw 50vw at 88% 8%, rgba(190,120,255,.33), transparent 60%),
      linear-gradient(135deg, #0b1020, #131a2e 55%, #0a0f1c);
    background-attachment: fixed;
    display: flex; align-items: center; justify-content: center;
    padding: 24px; min-height: 100vh;
  }
  .glass {
    background: rgba(255,255,255,.07);
    backdrop-filter: blur(22px) saturate(140%);
    -webkit-backdrop-filter: blur(22px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 10px 40px rgba(0,0,0,.45), inset 0 1px 0 rgba(255,255,255,.18);
  }
  .wrap { border-radius: 28px; padding: 42px 34px; text-align: center;
          max-width: 760px; width: 100%; }
  h1 { font-size: clamp(26px, 6vw, 42px); font-weight: 800; letter-spacing: -.02em;
       margin: 0 0 6px; text-shadow: 0 2px 20px rgba(0,0,0,.35); }
  p.lead { color: rgba(226,234,246,.72); margin: 0 0 30px; font-size: 15px; }
  .choices { display: flex; gap: 20px; flex-wrap: wrap; justify-content: center; }
  a.tile {
    flex: 1 1 240px; min-height: 190px; border-radius: 22px; text-decoration: none;
    color: #fff; display: flex; flex-direction: column; align-items: center;
    justify-content: center; gap: 10px; background: rgba(255,255,255,.06);
    backdrop-filter: blur(14px) saturate(140%);
    -webkit-backdrop-filter: blur(14px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 8px 30px rgba(0,0,0,.35), inset 0 1px 0 rgba(255,255,255,.2);
    transition: transform .18s ease, box-shadow .18s ease, border-color .18s ease;
  }
  a.tile:hover { transform: translateY(-6px); border-color: rgba(255,255,255,.4); }
  a.tile.ps4:hover { box-shadow: 0 16px 44px rgba(79,157,255,.42); }
  a.tile.ps5:hover { box-shadow: 0 16px 44px rgba(126,224,162,.42); }
  a.tile .badge { font-size: 46px; font-weight: 800; letter-spacing: .04em; }
  a.tile .name { font-size: 16px; color: rgba(226,234,246,.8); }
  a.ps4 .badge { color: #7fbaff; text-shadow: 0 0 24px rgba(79,157,255,.6); }
  a.ps5 .badge { color: #92eeb4; text-shadow: 0 0 24px rgba(126,224,162,.6); }
</style></head><body>
  <div class="glass wrap">
    <h1>Choose your console</h1>
    <p class="lead">Served locally from your PC — pick a console to continue.</p>
    <div class="choices">
      <a class="tile ps4" href="ps4/karo/"><span class="badge">PS4</span>
         <span class="name">Web exploit host</span></a>
      <a class="tile ps5" href="ps5/slopkit-jordyidk/"><span class="badge">PS5</span>
         <span class="name">Web exploit host</span></a>
    </div>
  </div>
</body></html>
"""

# Shared glass tokens. Colours are declared as plain rgba() and every glass
# surface sets a solid-ish background *before* backdrop-filter, so the design
# degrades gracefully on the older WebKit in the PS4/PS5 browsers (which may
# ignore backdrop-filter entirely — the panels then read as frosted-dark).
_GLASS_BASE = """
  :root { color-scheme: dark; }
  html, body {
    background: #0b1020 !important;
    background-image:
      radial-gradient(60vw 60vw at 8% 4%, rgba(79,157,255,.38), transparent 60%),
      radial-gradient(55vw 55vw at 92% 96%, rgba(126,224,162,.34), transparent 60%),
      radial-gradient(50vw 50vw at 88% 6%, rgba(190,120,255,.28), transparent 60%),
      linear-gradient(135deg, #0b1020, #131a2e 55%, #0a0f1c) !important;
    background-attachment: fixed !important;
    color: #eef2f8 !important;
    font-family: "Segoe UI", system-ui, -apple-system, "Helvetica Neue", sans-serif
      !important;
    margin: 0; padding: 0;
  }
  * { box-sizing: border-box; }
  a { -webkit-tap-highlight-color: transparent; }
"""

# PS4 · karo. The page is a flat list of <a><button> pairs; restyle the buttons
# into glass cards and wrap the content area in a frosted panel. Selectors are
# deliberately broad (element-level) because the source markup uses inline
# styles rather than classes.
_KARO_GLASS_CSS = (
    _GLASS_BASE
    + """
  body { padding: 18px 12px 40px !important; }
  h1 { font-weight: 800 !important; letter-spacing: -.01em;
       text-shadow: 0 2px 18px rgba(0,0,0,.45); margin: 6px 0 !important;
       font-size: clamp(20px, 4.4vw, 30px) !important; }
  #date, #clock { color: rgba(226,234,246,.7) !important; font-size: 13px;
                  padding: 0 10px; }
  #MyItems {
    max-width: 1080px; margin: 14px auto 0; padding: 22px 18px 26px;
    border-radius: 26px;
    background: rgba(255,255,255,.07);
    -webkit-backdrop-filter: blur(20px) saturate(140%);
    backdrop-filter: blur(20px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 10px 40px rgba(0,0,0,.45), inset 0 1px 0 rgba(255,255,255,.18);
    display: flex; flex-wrap: wrap; gap: 12px;
    align-items: center; justify-content: center;
  }
  /* Neutralise the source's fixed pixel widths so the grid can reflow. */
  #MyItems br { display: none; }
  #MyItems a { text-decoration: none; display: inline-flex; }
  #MyItems button {
    width: auto !important; min-width: 150px; height: auto !important;
    min-height: 54px; padding: 12px 20px !important;
    font-size: clamp(14px, 2.3vw, 18px) !important; font-weight: 700 !important;
    border-radius: 16px !important; cursor: pointer;
    background: rgba(255,255,255,.07) !important;
    background-color: rgba(255,255,255,.07) !important;
    -webkit-backdrop-filter: blur(12px) saturate(140%);
    backdrop-filter: blur(12px) saturate(140%);
    border: 1px solid rgba(255,255,255,.18) !important;
    box-shadow: inset 0 1px 0 rgba(255,255,255,.18);
    -webkit-transition: all .18s ease; transition: all .18s ease;
  }
  #MyItems button:hover, #MyItems button:focus {
    -webkit-transform: translateY(-3px); transform: translateY(-3px);
    border-color: rgba(255,255,255,.42) !important;
    background: rgba(255,255,255,.13) !important;
    box-shadow: 0 12px 34px rgba(79,157,255,.34);
  }
  #msgs2 { color: rgba(226,234,246,.78) !important; font-size: 15px !important;
           font-weight: 600 !important; min-height: 22px; }
  @media (max-width: 640px) {
    #MyItems { padding: 16px 12px; gap: 10px; }
    #MyItems button { min-width: 44%; }
  }
"""
)

# PS5 · slopkit (jordyidk). Bootstrap-ish markup, so the class hooks are stable.
_JORDYIDK_GLASS_CSS = (
    _GLASS_BASE
    + """
  body { padding: 20px 14px 34px !important;
         display: flex; flex-direction: column; align-items: center; }
  body > .p-2:first-of-type, #main-content, .position-relative {
    width: 100%; max-width: 620px; margin-left: auto; margin-right: auto;
  }
  h1 { font-weight: 800 !important; font-size: clamp(21px, 4.6vw, 31px) !important;
       letter-spacing: -.01em; text-shadow: 0 2px 18px rgba(0,0,0,.45);
       margin: 4px 0 6px !important; }
  #top-bar-text, .text-secondary { color: rgba(226,234,246,.72) !important; }
  #current-fw { color: #92eeb4 !important; text-shadow: 0 0 18px rgba(126,224,162,.5); }
  #main-content {
    padding: 22px 18px; border-radius: 26px; margin: 12px auto 16px;
    background: rgba(255,255,255,.07);
    -webkit-backdrop-filter: blur(20px) saturate(140%);
    backdrop-filter: blur(20px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 10px 40px rgba(0,0,0,.45), inset 0 1px 0 rgba(255,255,255,.18);
  }
  .btn {
    display: block !important; width: 100%; margin: 10px 0 !important;
    padding: 17px 22px !important; border-radius: 18px !important;
    font-size: clamp(15px, 2.6vw, 19px) !important; font-weight: 700 !important;
    color: #fff !important; text-decoration: none !important; cursor: pointer;
    background: rgba(255,255,255,.08) !important;
    -webkit-backdrop-filter: blur(12px) saturate(140%);
    backdrop-filter: blur(12px) saturate(140%);
    border: 1px solid rgba(255,255,255,.18) !important;
    box-shadow: inset 0 1px 0 rgba(255,255,255,.2);
    -webkit-transition: all .18s ease; transition: all .18s ease;
  }
  #run-jb {
    background: linear-gradient(135deg, rgba(126,224,162,.30),
                rgba(79,157,255,.26)) !important;
    border-color: rgba(126,224,162,.45) !important;
  }
  .btn:hover, .btn:focus {
    -webkit-transform: translateY(-3px); transform: translateY(-3px);
    border-color: rgba(255,255,255,.45) !important;
    box-shadow: 0 14px 36px rgba(126,224,162,.32);
  }
  /* Credits panel — kept and given its own frosted card. */
  .position-relative {
    padding: 16px 18px !important; border-radius: 20px; margin-top: 4px !important;
    background: rgba(255,255,255,.05);
    -webkit-backdrop-filter: blur(14px) saturate(140%);
    backdrop-filter: blur(14px) saturate(140%);
    border: 1px solid rgba(255,255,255,.12);
    font-size: 12.5px; line-height: 1.6;
  }
"""
)


# ==================================================== PS5 WebKit Autoloader
# The autoloader is a standalone host *script* the user runs themselves (the
# project ships no static site). A copy is bundled with the app so it works
# offline; the check-for-latest flow never overwrites it silently.
AUTOLOADER_REPO = "itsPLK/ps5-webkit-autoloader"
AUTOLOADER_PINNED_VERSION = "v0.3.0"
AUTOLOADER_PINNED_URL = (
    f"https://github.com/{AUTOLOADER_REPO}/releases/download/"
    f"{AUTOLOADER_PINNED_VERSION}/webkit-autoloader-host_v0.3.0.py"
)
AUTOLOADER_RELEASES_API = f"https://api.github.com/repos/{AUTOLOADER_REPO}/releases/latest"
AUTOLOADER_BUNDLED_NAME = "webkit-autoloader-host_v0.3.0.py"

_VERSION_RE = re.compile(r"v?(\d+)\.(\d+)(?:\.(\d+))?")


def parse_version(text: str) -> tuple[int, int, int]:
    """Parse a ``vX.Y[.Z]`` string into a comparable tuple (0.0.0 if absent)."""
    m = _VERSION_RE.search(text or "")
    if not m:
        return (0, 0, 0)
    return (int(m.group(1)), int(m.group(2)), int(m.group(3) or 0))


def bundled_autoloader() -> Path:
    """Path to the copy of the autoloader script shipped inside the app."""
    return Path(__file__).parent / "autoloader" / AUTOLOADER_BUNDLED_NAME


def validate_autoloader(data: bytes) -> str | None:
    """Return an error string if ``data`` isn't a plausible autoloader script.

    Guards the update path so a truncated download or an HTML error page can
    never replace a working script.
    """
    if len(data) < 512:
        return f"File is too small ({len(data)} bytes) — download looks truncated."
    head = data[:4096].lstrip()
    if head[:1] in (b"<", b"{"):
        return "Downloaded file is not a Python script (looks like HTML/JSON)."
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        return "Downloaded file is not valid UTF-8 text."
    if "import" not in text and "def " not in text:
        return "Downloaded file doesn't look like Python source."
    return None


class AutoloaderChecker(QThread):
    """Query the autoloader's latest release and compare it to the local copy."""

    done = Signal(dict)  # {ok, latest, url, installed, update, error?}

    def __init__(self, installed: str, parent: object = None) -> None:
        super().__init__(parent)
        self.installed = installed

    def run(self) -> None:
        try:
            req = urllib.request.Request(
                AUTOLOADER_RELEASES_API,
                headers={**_UA, "Accept": "application/vnd.github+json"},
            )
            with urllib.request.urlopen(req, timeout=20, context=_SSL) as r:
                data = json.load(r)
        except (OSError, ValueError) as e:
            self.done.emit({"ok": False, "error": str(e)})
            return

        tag = data.get("tag_name", "") or ""
        asset_url = ""
        for a in data.get("assets", []):
            if str(a.get("name", "")).endswith(".py"):
                asset_url = a.get("browser_download_url", "")
                break
        self.done.emit(
            {
                "ok": True,
                "latest": tag,
                "url": asset_url,
                "installed": self.installed,
                "update": parse_version(tag) > parse_version(self.installed),
            }
        )


class AutoloaderDownloader(QThread):
    """Download an autoloader ``.py``, validate it, then write it to ``dest``."""

    progress = Signal(int)  # 0..100 (-1 = indeterminate)
    status = Signal(str)
    done = Signal(str)  # saved path
    failed = Signal(str)

    def __init__(self, url: str, dest: Path, parent: object = None) -> None:
        super().__init__(parent)
        self.url = url
        self.dest = Path(dest)

    def run(self) -> None:
        try:
            self.status.emit("Downloading WebKit Autoloader…")
            req = urllib.request.Request(self.url, headers=_UA)
            with urllib.request.urlopen(req, timeout=30, context=_SSL) as r:
                total = int(r.headers.get("Content-Length", 0) or 0)
                chunks: list[bytes] = []
                got = 0
                while True:
                    chunk = r.read(65536)
                    if not chunk:
                        break
                    chunks.append(chunk)
                    got += len(chunk)
                    self.progress.emit(int(got / total * 100) if total else -1)
            data = b"".join(chunks)

            # Validate before touching the existing file.
            error = validate_autoloader(data)
            if error:
                self.failed.emit(error)
                return

            self.dest.parent.mkdir(parents=True, exist_ok=True)
            self.dest.write_bytes(data)
            self.done.emit(str(self.dest))
        except (OSError, ValueError) as e:
            self.failed.emit(str(e))
