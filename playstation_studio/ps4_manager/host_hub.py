"""Unified PS4 + PS5 self-host bundle.

One local host that serves a modern PS4/PS5 chooser page. From the console
browser the user picks their console and lands on the matching, locally-served
exploit site — no live internet needed once the bundle is in place.

Content sources (authorised homebrew hosts, mirrored for offline use):

* PS4 → ``http://karo218.ir/``
* PS5 → ``https://zecoxao.github.io/slopkit/`` and
  ``https://jordyidk.github.io/slopkit/``

Two ways to get the bundle onto a machine:

* :class:`BundleDownloader` fetches a prebuilt ``self-host.zip`` (e.g. from a
  GitHub release), extracts it and reports the folder to serve — the app can
  then auto-select the path so the user only presses Start/Stop.
* :class:`BundleBuilder` mirrors the sites live and zips them, producing the
  ``self-host.zip`` to upload once.

Nothing copyrighted is bundled in the repo; mirrors are fetched at run time.
"""

from __future__ import annotations

import re
import shutil
import urllib.parse
import urllib.request
import zipfile
from collections.abc import Callable
from pathlib import Path

from PySide6.QtCore import QThread, Signal

_UA = {"User-Agent": "PlayStation-Studio-Hub"}

# Authorised hosts mirrored per console.
PS4_SITES = ["http://karo218.ir/"]
PS5_SITES = [
    "https://zecoxao.github.io/slopkit/",
    "https://jordyidk.github.io/slopkit/",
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
            with urllib.request.urlopen(req, timeout=20) as r:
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


class BundleBuilder(QThread):
    """Mirror the PS4 + PS5 sites, write the chooser, and zip the result."""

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
            for label, sites, sub in (("PS4", PS4_SITES, "ps4"), ("PS5", PS5_SITES, "ps5")):
                for site in sites:
                    if self._cancel:
                        self.progress.emit("Cancelled.")
                        self.failed.emit("Cancelled")
                        return
                    self.progress.emit(f"Mirroring {label}: {site}")
                    crawl_site(
                        site,
                        self.dest / sub,
                        on_progress=self.progress.emit,
                        is_cancelled=lambda: self._cancel,
                    )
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
            with urllib.request.urlopen(req, timeout=30) as r:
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
  body { background: radial-gradient(1200px 600px at 50% -10%, #23324a, #12131a 60%);
         color: #f2f4f8; font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
         display: flex; flex-direction: column; align-items: center;
         justify-content: center; padding: 24px; }
  h1 { font-size: clamp(24px, 6vw, 40px); font-weight: 800; letter-spacing: -.02em;
       margin: 0 0 6px; }
  p.lead { color: #9fb0c8; margin: 0 0 34px; font-size: 15px; }
  .choices { display: flex; gap: 22px; flex-wrap: wrap; justify-content: center;
             width: 100%; max-width: 720px; }
  a.tile { flex: 1 1 260px; min-height: 200px; border-radius: 18px; text-decoration: none;
           color: #fff; display: flex; flex-direction: column; align-items: center;
           justify-content: center; gap: 10px; border: 1px solid rgba(255,255,255,.10);
           background: rgba(255,255,255,.04); transition: transform .12s, border-color .12s,
           background .12s; }
  a.tile:hover { transform: translateY(-4px); border-color: #4f9dff;
                 background: rgba(79,157,255,.10); }
  a.tile .badge { font-size: 44px; font-weight: 800; letter-spacing: .04em; }
  a.tile .name { font-size: 17px; color: #c9d6ea; }
  a.ps4 .badge { color: #4f9dff; }
  a.ps5 .badge { color: #7ee0a2; }
</style></head><body>
  <h1>Choose your console</h1>
  <p class="lead">Served locally from your PC — pick a console to continue.</p>
  <div class="choices">
    <a class="tile ps4" href="ps4/"><span class="badge">PS4</span>
       <span class="name">Web exploit host</span></a>
    <a class="tile ps5" href="ps5/"><span class="badge">PS5</span>
       <span class="name">Web exploit host</span></a>
  </div>
</body></html>
"""
