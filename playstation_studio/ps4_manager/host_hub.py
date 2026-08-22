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

Separately, this module launches two elevated DNS/HTTP helpers in the
background via :func:`run_elevated_background` — no terminal window. The
OS's own admin prompt (macOS password/Touch ID, Windows UAC, Linux polkit)
handles the elevation; the app never sees that password. Each returns an
:class:`ElevatedProcess` handle so the UI can offer a real Start/Stop:

* :func:`launch_autoloader` runs the bundled ``ps5-webkit-autoloader`` host
  script (a ``.py`` shipped with the app — no download/update path).
* :func:`launch_local_dns` runs a small bundled DNS responder
  (``local_dns_server.py``) driven by a user-editable domain → IP table, a
  Pi-hole-style "local DNS records" spoofer for pointing any hostname at a
  local server.

Nothing copyrighted is bundled in the repo; mirrors are fetched at run time.
"""

from __future__ import annotations

import contextlib
import json
import re
import shlex
import shutil
import ssl
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
from collections.abc import Callable
from dataclasses import dataclass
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

_ASSET_RE = re.compile(r'(?:href|src)\s*=\s*["\']([^"\']+)["\']', re.IGNORECASE)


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
                # Drop query/fragment (cache-busters like "main.css?v=final")
                # so the URL maps to a real file, not a query-specific alias.
                clean = m.split("?", 1)[0].split("#", 1)[0]
                if not clean:
                    continue
                nxt = urllib.parse.urljoin(cur, clean)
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


def _inject_css_all(dir_path: Path, css: str) -> int:
    """Apply :func:`_inject_css` to every crawled page under ``dir_path``,
    not just the entry ``index.html`` — a site's sub-pages (firmware
    variants, sender pages, etc.) get the same reskin as its front page.
    Returns how many pages were touched.
    """
    count = 0
    for html_file in Path(dir_path).rglob("*.html"):
        _inject_css(html_file, css)
        count += 1
    return count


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
                    styled = _inject_css_all(target, css)
                    self.progress.emit(f"Reskinned {styled} page(s) under {slug}/")
            self.progress.emit("Zipping bundle…")
            zip_base = self.dest.parent / "self-host"
            archive = shutil.make_archive(str(zip_base), "zip", str(self.dest))
            self.done.emit(archive)
        except Exception as e:  # surface any build error to the UI
            self.failed.emit(str(e))


# The self-host content ships inside the app package (offline out of the
# box) — no download needed on first run. Bump this whenever selfhost/ is
# regenerated with fresh content, so BundleUpdateChecker can tell whether a
# GitHub release actually carries something newer.
SELFHOST_BUNDLE_VERSION = "1.0.7"
RELEASES_API = "https://api.github.com/repos/dirazi83/PSS/releases/latest"


def bundled_selfhost() -> Path:
    """Path to the self-host content shipped inside the app (PS4 karo +
    PS5 slopkit mirrors, pre-built with the glass reskin).
    """
    return Path(__file__).parent / "selfhost"


@dataclass
class SelfHostEntry:
    """One entry in the Self-Hosted registry — a locally available PS4/PS5
    exploit host, or the WebKit Autoloader, that Exploit Host can serve.
    """

    id: str
    name: str
    platform: str  # "PS4" | "PS5"
    kind: str  # "chooser" | "site" | "autoloader"
    directory: Path | None  # HTTP serving root; None = doesn't change it
    preferred_domain: str
    available: bool
    notes: str


def discover_hosts(site_root: Path | None) -> list[SelfHostEntry]:
    """Scan every locally bundled/installed PS4 and PS5 host, plus the PS5
    WebKit Autoloader, into one registry — so none are hidden or forgotten.

    ``site_root`` is whatever :func:`bundled_selfhost`-or-installed folder
    is actually being used (its ``ps4/<slug>/`` and ``ps5/<slug>/``
    subfolders each become one entry). The older, separately-bundled
    ``exploit_host/`` static PS4 site and the Autoloader are always added
    too, since they live outside that folder entirely.
    """
    hosts: list[SelfHostEntry] = []

    if site_root and (site_root / "index.html").exists():
        hosts.append(
            SelfHostEntry(
                id="chooser",
                name="All (PS4 + PS5 chooser)",
                platform="All",
                kind="chooser",
                directory=site_root,
                preferred_domain=AUTOLOADER_DEFAULT_TARGET,
                available=True,
                notes="Console picks PS4 or PS5 on load.",
            )
        )
        for platform, sub in (("PS4", "ps4"), ("PS5", "ps5")):
            base = site_root / sub
            if not base.is_dir():
                continue
            for entry_dir in sorted(base.iterdir()):
                if entry_dir.is_dir() and (entry_dir / "index.html").exists():
                    hosts.append(
                        SelfHostEntry(
                            id=f"{sub}-{entry_dir.name}",
                            name=f"{platform} · {entry_dir.name}",
                            platform=platform,
                            kind="site",
                            directory=entry_dir,
                            preferred_domain=(AUTOLOADER_DEFAULT_TARGET if platform == "PS5" else ""),
                            available=True,
                            notes="Local mirror, glassmorphism-reskinned.",
                        )
                    )

    legacy = Path(__file__).parent / "exploit_host"
    if (legacy / "index.html").exists():
        hosts.append(
            SelfHostEntry(
                id="legacy-ps4",
                name="PS4 · Bundled Exploit Host",
                platform="PS4",
                kind="site",
                directory=legacy,
                preferred_domain="",
                available=True,
                notes="Older bundled static exploit host (separate from the karo mirror).",
            )
        )

    al = bundled_autoloader()
    hosts.append(
        SelfHostEntry(
            id="autoloader",
            name="PS5 · WebKit Autoloader",
            platform="PS5",
            kind="autoloader",
            directory=None,
            preferred_domain=AUTOLOADER_DEFAULT_TARGET,
            available=al.exists(),
            notes="One-time install → PS5 homescreen app. Own HTTPS server (port 443).",
        )
    )
    return hosts


class BundleUpdateChecker(QThread):
    """Check whether the latest GitHub release ships a newer self-host.zip
    than the version bundled in this build. Nothing downloads until the
    user presses Download & Install — this just decides whether to show it.
    """

    done = Signal(dict)  # {ok, available, latest, current, asset_url, error?}

    def __init__(self, current: str, parent: object = None) -> None:
        super().__init__(parent)
        self.current = current

    def run(self) -> None:
        try:
            req = urllib.request.Request(RELEASES_API, headers={**_UA, "Accept": "application/vnd.github+json"})
            with urllib.request.urlopen(req, timeout=15, context=_SSL) as r:
                data = json.load(r)
        except (OSError, ValueError) as e:
            self.done.emit({"ok": False, "error": str(e)})
            return

        tag = str(data.get("tag_name", "") or "").lstrip("vV")
        asset_url = ""
        for a in data.get("assets", []):
            if a.get("name") == "self-host.zip":
                asset_url = a.get("browser_download_url", "")
                break
        self.done.emit(
            {
                "ok": True,
                "available": bool(asset_url) and tag > self.current,
                "latest": tag,
                "current": self.current,
                "asset_url": asset_url,
            }
        )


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
# The autoloader is a standalone DNS + HTTPS spoofing server the user runs
# themselves (the project ships no static site to mirror). A copy is bundled
# with the app so it works fully offline — there is no download/update path.
AUTOLOADER_PINNED_VERSION = "v0.3.0"
AUTOLOADER_BUNDLED_NAME = "webkit-autoloader-host_v0.3.0.py"
AUTOLOADER_DEFAULT_TARGET = "manuals.playstation.net"


def bundled_autoloader() -> Path:
    """Path to the copy of the autoloader script shipped inside the app."""
    return Path(__file__).parent / "autoloader" / AUTOLOADER_BUNDLED_NAME


class ElevatedProcess:
    """Handle to a privileged background process started without a visible
    terminal — the OS's own admin/Touch ID (macOS), UAC (Windows) or polkit
    (Linux) prompt handled the elevation. ``.stop()`` ends it.
    """

    def __init__(self, kind: str, pid: int | None = None, proc: subprocess.Popen | None = None) -> None:
        self.kind = kind
        self.pid = pid
        self.proc = proc

    def stop(self) -> None:
        try:
            if self.kind == "darwin" and self.pid:
                # A second "with administrator privileges" call — macOS
                # normally reuses the still-warm admin session, no re-prompt.
                subprocess.run(
                    ["osascript", "-e", f'do shell script "kill {self.pid}" with administrator privileges'],
                    check=False,
                    timeout=30,
                )
            elif self.kind == "win32" and self.pid:
                subprocess.run(["taskkill", "/PID", str(self.pid), "/T", "/F"], check=False)
            elif self.kind == "win32" and getattr(self, "script_name", ""):
                # Fallback for start /B children with no captured PID —
                # kill by matching the script name on the command line.
                name = self.script_name  # type: ignore[attr-defined]
                subprocess.run(
                    [
                        "wmic",
                        "process",
                        "where",
                        f"CommandLine like '%%{name}%%'",
                        "call",
                        "terminate",
                    ],
                    check=False,
                    timeout=30,
                )
            elif self.proc is not None:
                self.proc.terminate()
        except (OSError, subprocess.TimeoutExpired):
            pass


def _safe_kill_stale(script_path: str) -> str:
    """Return a shell snippet that kills stale Python copies of *script_path*.

    Match candidates by the script *basename* so a stale process started from
    a different copy of the same script (bundled vs source tree) is still
    reclaimed, then validate the executable name through ``ps ucomm``. Unlike
    the full argument list, ``ucomm`` cannot contain the osascript wrapper's
    embedded shell command, so the wrapper always survives.
    """
    name = shlex.quote(Path(script_path).name)
    return (
        f"for _pid in $(pgrep -f {name} 2>/dev/null); do "
        f'_comm="$(ps -p "$_pid" -o ucomm= 2>/dev/null)"; '
        f'case "$_comm" in [Pp]ython*) kill -9 "$_pid" 2>/dev/null ;; esac; '
        f"done; sleep 1; true"
    )


def _free_udp_port(port: int) -> str:
    """Return a shell snippet that terminates remaining UDP port holders.

    Runs as root inside the elevated batch, so ``lsof`` can finally see
    root-owned sockets that an unprivileged probe reports as absent.
    """
    return (
        "if command -v lsof >/dev/null 2>&1; then "
        f"_pids=$(lsof -tiUDP:{port} 2>/dev/null); "
        'test -z "$_pids" || kill -9 $_pids 2>/dev/null; '
        "elif command -v fuser >/dev/null 2>&1; then "
        f"fuser -k {port}/udp 2>/dev/null; "
        "fi; sleep 1; true"
    )


def _extract_udp_ports(jobs: list[tuple[str, str, Path, Path]]) -> set[int]:
    """Parse ``--port <N>`` from every job command and return the set of UDP ports."""
    ports: set[int] = set()
    for _jid, command, _cwd, _log in jobs:
        tokens = shlex.split(command)
        for i, tok in enumerate(tokens):
            if tok == "--port" and i + 1 < len(tokens):
                with contextlib.suppress(ValueError):
                    ports.add(int(tokens[i + 1]))
    return ports


def run_elevated_background(
    command: str, cwd: Path, label: str, log_path: Path
) -> tuple[bool, str, ElevatedProcess | None]:
    """Start ``command`` in the background with admin/root rights — no
    terminal window. The OS's native password/Touch ID/UAC prompt handles
    the elevation; the app never sees that password. Output goes to
    ``log_path`` since there is no terminal to watch it in.
    """
    try:
        if sys.platform == "darwin":
            inner = (
                f"cd {shlex.quote(str(cwd))} && ( {command} ) "
                f"> {shlex.quote(str(log_path))} 2>&1 < /dev/null & echo $!"
            )
            escaped = inner.replace("\\", "\\\\").replace('"', '\\"')
            result = subprocess.run(
                ["osascript", "-e", f'do shell script "{escaped}" with administrator privileges'],
                capture_output=True,
                text=True,
                timeout=120,
            )
            if result.returncode != 0:
                err = result.stderr.strip()
                out = result.stdout.strip()
                combined = out or err
                if "-128" in combined or "User canceled" in combined:
                    return False, "Cancelled.", None
                detail = combined or f"osascript exited with code {result.returncode}"
                return False, f"Failed to start {label}: {detail}", None
            try:
                pid = int(result.stdout.strip())
            except ValueError:
                return False, "Started, but could not read its process id.", None
            return True, f"{label} running (admin approved).", ElevatedProcess("darwin", pid=pid)

        if sys.platform == "win32":
            wrapper = Path(tempfile.mkdtemp(prefix="pss-elevated-")) / "run.bat"
            wrapper.write_text(f'@echo off\r\ncd /d {cwd}\r\n{command} > "{log_path}" 2>&1\r\n')
            ps = (
                f"$p = Start-Process -FilePath cmd -ArgumentList '/c \"{wrapper}\"' "
                "-Verb RunAs -WindowStyle Hidden -PassThru; $p.Id"
            )
            result = subprocess.run(
                ["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=120
            )
            out = result.stdout.strip()
            if not out.isdigit():
                return False, "Cancelled or failed to start.", None
            return True, f"{label} running (admin approved).", ElevatedProcess("win32", pid=int(out))

        # Linux: prefer a native GUI polkit prompt — no terminal window.
        shell_cmd = f"cd {shlex.quote(str(cwd))} && ( {command} ) > {shlex.quote(str(log_path))} 2>&1 < /dev/null"
        for elevator in ("pkexec", "kdesudo", "gksudo"):
            exe = shutil.which(elevator)
            if not exe:
                continue
            proc = subprocess.Popen([exe, "bash", "-c", shell_cmd])
            return (
                True,
                f"{label} running — enter your password in the {elevator} prompt.",
                ElevatedProcess("linux", proc=proc),
            )
        return False, f"No GUI privilege prompt found (install polkit). Run manually:\n  sudo {command}", None
    except (OSError, subprocess.TimeoutExpired) as e:
        return False, str(e), None


def run_elevated_batch(
    jobs: list[tuple[str, str, Path, Path]],
) -> tuple[bool, str, list[ElevatedProcess]]:
    """Run several privileged background jobs behind a **single** admin prompt.

    Each job is ``(id, command, cwd, log_path)``. Any earlier copies of the
    same commands are killed first (best-effort ``pkill -f`` on the exact
    script paths), then each job is started detached and its PID reported
    back keyed by ``id``.

    Returns ``(ok, message, procs)`` — ``procs`` is aligned with the input
    ``jobs`` list, with ``None``-equivalent entries dropped if a launch was
    silently skipped (the caller can match by list length).
    """
    if not jobs:
        return False, "No jobs to run.", []

    procs: list[ElevatedProcess] = []
    try:
        if sys.platform == "darwin":
            # Build one shell script that reclaims any occupied UDP ports,
            # kills stale copies, starts each job detached, and prints
            # "<id>=<pid>" lines we parse back out.
            parts: list[str] = []
            job_parts: list[str] = []
            # Detach each job so ``security_authtrampoline`` (the macOS
            # admin-privilege wrapper) does not wait for our long-running
            # children — otherwise ``do shell script`` blocks until the
            # 120 s subprocess timeout even though jobs are backgrounded.
            # ``nohup`` closes the controlling terminal, ``&`` backgrounds,
            # ``disown`` removes the job from the shell's job table, and
            # the explicit ``</dev/null`` + log redirection release stdio
            # FDs so the trampoline can reap and exit.
            for job_id, command, cwd, log_path in jobs:
                for tok in shlex.split(command):
                    if tok.endswith(".py") and Path(tok).exists():
                        parts.append(_safe_kill_stale(tok))
                        break
                job_parts.append(
                    f"cd {shlex.quote(str(cwd))} && "
                    f"nohup {command} "
                    f"> {shlex.quote(str(log_path))} 2>&1 < /dev/null & "
                    f"_pid=$!; disown $_pid 2>/dev/null || true; "
                    f'echo "{job_id}=$_pid"'
                )
            for p in sorted(_extract_udp_ports(jobs)):
                parts.append(_free_udp_port(p))
            parts.extend(job_parts)
            inner = "; ".join(parts)
            escaped = inner.replace("\\", "\\\\").replace('"', '\\"')
            result = subprocess.run(
                ["osascript", "-e", f'do shell script "{escaped}" with administrator privileges'],
                capture_output=True,
                text=True,
                timeout=120,
            )
            if result.returncode != 0:
                err = result.stderr.strip()
                out = result.stdout.strip()
                combined = out or err
                if "-128" in combined or "User canceled" in combined:
                    return False, "Cancelled.", []
                detail = combined or f"osascript exited with code {result.returncode}"
                return False, f"Failed to start elevated jobs: {detail}", []
            pids: dict[str, int] = {}
            for line in result.stdout.splitlines():
                if "=" in line:
                    k, v = line.split("=", 1)
                    if v.strip().isdigit():
                        pids[k.strip()] = int(v.strip())
            for job_id, _cmd, _cwd, _log in jobs:
                if job_id in pids:
                    procs.append(ElevatedProcess("darwin", pid=pids[job_id]))
            return True, "Started (admin approved).", procs

        if sys.platform == "win32":
            # One elevated cmd wrapper that kills stale copies and starts each
            # job with `start /B`. PID capture on Windows is fragile with
            # `start /B`, so ``ElevatedProcess.stop()`` falls back to killing
            # by script name here (see the win32 branch of ``stop()``).
            work = Path(tempfile.mkdtemp(prefix="pss-elevated-"))
            lines = ["@echo off"]
            script_names: list[str] = []
            for _job_id, command, cwd, log_path in jobs:
                for tok in shlex.split(command):
                    if tok.endswith(".py") and Path(tok).exists():
                        name = Path(tok).name
                        script_names.append(name)
                        pattern = f"%%{name}%%"
                        lines.append(f"wmic process where \"CommandLine like '{pattern}'\" call terminate 2>nul")
                        break
                lines.append(f"cd /d {cwd}")
                lines.append(f'start /B "" cmd /c ({command}) > "{log_path}" 2>&1')
            wrapper = work / "run.bat"
            wrapper.write_text("\r\n".join(lines))
            ps = f"Start-Process -FilePath cmd -ArgumentList '/c \"{wrapper}\"' -Verb RunAs -WindowStyle Hidden -Wait"
            result = subprocess.run(
                ["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=120
            )
            if result.returncode != 0:
                return False, "Cancelled or failed to start.", []
            # No reliable PID on Windows for start /B children — return
            # sentinels tagged with the script name for stop() to kill by name.
            for name in script_names:
                p = ElevatedProcess("win32")
                p.script_name = name  # type: ignore[attr-defined]
                procs.append(p)
            return True, "Started (admin approved).", procs

        # Linux: one pkexec bash -c that runs all jobs.
        parts = []
        job_parts = []
        for job_id, command, cwd, log_path in jobs:
            for tok in shlex.split(command):
                if tok.endswith(".py") and Path(tok).exists():
                    parts.append(_safe_kill_stale(tok))
                    break
            job_parts.append(
                f"cd {shlex.quote(str(cwd))} && ( {command} ) "
                f"> {shlex.quote(str(log_path))} 2>&1 < /dev/null & "
                f'echo "{job_id}=$!"'
            )
        for p in sorted(_extract_udp_ports(jobs)):
            parts.append(_free_udp_port(p))
        parts.extend(job_parts)
        shell_cmd = "; ".join(parts)
        for elevator in ("pkexec", "kdesudo", "gksudo"):
            exe = shutil.which(elevator)
            if not exe:
                continue
            result = subprocess.run([exe, "bash", "-c", shell_cmd], capture_output=True, text=True, timeout=120)
            if result.returncode != 0:
                return False, "Cancelled or failed to start.", []
            pids = {}
            for line in result.stdout.splitlines():
                if "=" in line:
                    k, v = line.split("=", 1)
                    if v.strip().isdigit():
                        pids[k.strip()] = int(v.strip())
            for job_id, _cmd, _cwd, _log in jobs:
                if job_id in pids:
                    procs.append(ElevatedProcess("linux", pid=pids[job_id]))
            return True, "Started (admin approved).", procs
        return False, "No GUI privilege prompt found (install polkit).", []
    except (OSError, subprocess.TimeoutExpired) as e:
        return False, str(e), []


def launch_autoloader(
    script_path: Path,
    *,
    target: str = AUTOLOADER_DEFAULT_TARGET,
    http_port: int | None = None,
    verbose: bool = False,
    no_dns: bool = False,
) -> tuple[bool, str, ElevatedProcess | None]:
    """Start the autoloader in the background with the elevated privileges
    it needs (HTTPS on TCP 443, and DNS on UDP 53 unless ``no_dns``) — no
    terminal window.

    Pass ``no_dns=True`` to run it alongside :func:`launch_local_dns` — the
    autoloader then only serves HTTPS, and the local DNS responder (already
    holding UDP 53) resolves ``target`` to this PC instead. Both can't bind
    port 53 at once otherwise.
    """
    if not script_path.exists():
        return False, f"Script not found: {script_path}", None
    command, log_path = build_autoloader_command(
        script_path, target=target, http_port=http_port, verbose=verbose, no_dns=no_dns
    )
    return run_elevated_background(command, script_path.parent, "PS5 WebKit Autoloader", log_path)


def _elevated_python() -> str:
    """Return the best Python interpreter path for elevated (root) contexts.

    On macOS ``do shell script with administrator privileges`` runs as root
    with a minimal PATH (``/usr/bin:/bin:/usr/sbin:/sbin``), so a bare
    ``python3`` might not be found if it lives under Homebrew or pyenv.
    Resolve to an absolute path so the elevated command always works.
    """
    if sys.platform == "win32":
        return shutil.which("python") or shutil.which("py") or "python"
    for name in ("python3", "python"):
        full = shutil.which(name)
        if full:
            return full
    return "python3"


def build_autoloader_command(
    script_path: Path,
    *,
    target: str = AUTOLOADER_DEFAULT_TARGET,
    http_port: int | None = None,
    verbose: bool = False,
    no_dns: bool = False,
) -> tuple[str, Path]:
    """Return ``(command, log_path)`` for the autoloader, without launching it.
    Callers pair this with :func:`run_elevated_batch` to batch it with other
    privileged jobs behind one admin prompt.
    """
    python = _elevated_python()
    args = [f"--target {shlex.quote(target)}"]
    if http_port:
        args.append(f"--http-port {int(http_port)}")
    if verbose:
        args.append("--verbose")
    if no_dns:
        args.append("--no-dns")
    command = f"{python} {shlex.quote(str(script_path))} {' '.join(args)}"
    log_path = script_path.parent / "autoloader.log"
    return command, log_path


# ==================================================== Local DNS spoofing
# A small bundled, dependency-free DNS responder driven by a user-editable
# domain -> IP table (Pi-hole-style "local DNS records"). Unmatched queries
# either get NXDOMAIN (default — nothing routes off this network while it
# runs) or, if ``upstream`` is set, are forwarded to a real resolver so only
# the listed domains are spoofed.
LOCAL_DNS_SCRIPT_NAME = "local_dns_server.py"


def local_dns_script() -> Path:
    """Path to the bundled local-DNS-record responder script."""
    return Path(__file__).parent / "dns_tools" / LOCAL_DNS_SCRIPT_NAME


def launch_local_dns(
    records: list[dict],
    work_dir: Path,
    *,
    port: int = 53,
    upstream: str | None = None,
) -> tuple[bool, str, ElevatedProcess | None]:
    """Write ``records`` to disk and start the local DNS responder against
    them in the background — no terminal window.

    Args:
        records: ``[{"domain": str, "ip": str, "enabled": bool}, ...]``.
        work_dir: folder to write the records JSON and log into.
        port: UDP port to bind (53 for real devices to use it as their DNS).
        upstream: optional resolver IP to forward non-matching queries to
            (Pi-hole-style — only the listed domains are overridden). Leave
            unset to NXDOMAIN everything else instead.
    """
    script = local_dns_script()
    if not script.exists():
        return False, f"Script not found: {script}", None

    work_dir = Path(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    records_path = work_dir / "dns_records.json"
    enabled = [r for r in records if r.get("enabled", True) and r.get("domain") and r.get("ip")]
    if not enabled:
        return False, "Add at least one enabled domain -> IP record first.", None
    records_path.write_text(json.dumps(enabled, indent=2), encoding="utf-8")

    command, log_path = build_local_dns_command(records, work_dir, port=port, upstream=upstream)
    if command is None:
        return False, log_path, None  # log_path holds the error msg here
    return run_elevated_background(command, script.parent, "Local DNS", log_path)


def build_local_dns_command(
    records: list[dict],
    work_dir: Path,
    *,
    port: int = 53,
    upstream: str | None = None,
) -> tuple[str | None, Path]:
    """Return ``(command, log_path)`` for the DNS responder, without launching.

    On error returns ``(None, Path(error_message))`` — the caller checks
    ``command is None`` and treats ``str(log_path)`` as the reason. Callers
    pair this with :func:`run_elevated_batch` to batch it with other jobs.
    """
    script = local_dns_script()
    if not script.exists():
        return None, Path(f"Script not found: {script}")
    work_dir = Path(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    records_path = work_dir / "dns_records.json"
    enabled = [r for r in records if r.get("enabled", True) and r.get("domain") and r.get("ip")]
    if not enabled:
        return None, Path("Add at least one enabled domain -> IP record first.")
    records_path.write_text(json.dumps(enabled, indent=2), encoding="utf-8")
    python = _elevated_python()
    args = [f"--records {shlex.quote(str(records_path))}", f"--port {int(port)}"]
    if upstream:
        args.append(f"--upstream {shlex.quote(upstream)}")
    command = f"{python} {shlex.quote(str(script))} {' '.join(args)}"
    log_path = work_dir / "dns.log"
    return command, log_path
