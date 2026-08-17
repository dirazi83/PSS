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

# Authorised hosts mirrored per console: (name, url). GitHub repo URLs are
# fetched as a source archive; everything else is crawled as a live site.
PS4_SITES = [
    ("karo", "http://karo218.ir/"),
]
PS5_SITES = [
    ("slopkit-zecoxao", "https://zecoxao.github.io/slopkit/"),
    ("slopkit-jordyidk", "https://jordyidk.github.io/slopkit/"),
    ("webkit-autoloader", "https://github.com/itsPLK/ps5-webkit-autoloader"),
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


def build_console_index(dest: Path, console: str, entries: list[tuple[str, str]]) -> None:
    """Write a per-console sub-chooser linking each mirrored source folder."""
    cards = "\n".join(f'<a class="src" href="{slug}/">{slug}</a>' for slug, _ in entries)
    page = _CONSOLE_HTML.format(console=console, cards=cards)
    (Path(dest) / "index.html").write_text(page, encoding="utf-8")


def _github_repo(url: str) -> tuple[str, str] | None:
    """Return ``(owner, repo)`` for a github.com repo URL, else ``None``."""
    parts = urllib.parse.urlsplit(url)
    if parts.netloc != "github.com":
        return None
    bits = [p for p in parts.path.split("/") if p]
    if len(bits) < 2:
        return None
    return bits[0], bits[1].removesuffix(".git")


def fetch_github_repo(
    url: str,
    dest: Path,
    *,
    on_progress: Callable[[str], None] | None = None,
) -> int:
    """Download a GitHub repo's source archive and extract it into ``dest``.

    Tries the ``main`` then ``master`` default branches. Returns file count.
    """
    repo = _github_repo(url)
    if repo is None:
        return 0
    owner, name = repo
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    for branch in ("main", "master"):
        arch = f"https://codeload.github.com/{owner}/{name}/zip/refs/heads/{branch}"
        try:
            req = urllib.request.Request(arch, headers=_UA)
            with urllib.request.urlopen(req, timeout=30, context=_SSL) as r:
                data = r.read()
        except OSError:
            continue
        tmp = dest / "_repo.zip"
        tmp.write_bytes(data)
        with zipfile.ZipFile(tmp) as z:
            names = z.namelist()
            z.extractall(dest)
        tmp.unlink(missing_ok=True)
        # Archives extract to ``<name>-<branch>/`` — flatten it into dest.
        top = dest / f"{name}-{branch}"
        count = 0
        if top.is_dir():
            for item in top.iterdir():
                shutil.move(str(item), str(dest / item.name))
                count += 1
            top.rmdir()
        # Many repos are build-from-source (no servable index.html). Give the
        # console tile a working landing page that points at the repo/releases.
        if not (dest / "index.html").exists():
            (dest / "index.html").write_text(
                _REPO_LANDING.format(
                    name=name,
                    owner=owner,
                    repo_url=f"https://github.com/{owner}/{name}",
                    releases_url=f"https://github.com/{owner}/{name}/releases/latest",
                ),
                encoding="utf-8",
            )
        if on_progress:
            on_progress(f"Fetched {owner}/{name}@{branch} ({len(names)} files)")
        return count or len(names)
    if on_progress:
        on_progress(f"skip {url} (no main/master archive)")
    return 0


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
            for label, sites, sub in (("PS4", PS4_SITES, "ps4"), ("PS5", PS5_SITES, "ps5")):
                console_dir = self.dest / sub
                console_dir.mkdir(parents=True, exist_ok=True)
                for slug, url in sites:
                    if self._cancel:
                        self.progress.emit("Cancelled.")
                        self.failed.emit("Cancelled")
                        return
                    self.progress.emit(f"{label} · {slug}: {url}")
                    target = console_dir / slug
                    if _github_repo(url):
                        fetch_github_repo(url, target, on_progress=self.progress.emit)
                    else:
                        crawl_site(
                            url,
                            target,
                            on_progress=self.progress.emit,
                            is_cancelled=lambda: self._cancel,
                        )
                build_console_index(console_dir, label, sites)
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
      <a class="tile ps4" href="ps4/"><span class="badge">PS4</span>
         <span class="name">Web exploit host</span></a>
      <a class="tile ps5" href="ps5/"><span class="badge">PS5</span>
         <span class="name">Web exploit host</span></a>
    </div>
  </div>
</body></html>
"""

_REPO_LANDING = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{name}</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{
    margin: 0; min-height: 100vh; color: #eef2f8;
    font-family: "Segoe UI", system-ui, sans-serif; display: flex;
    align-items: center; justify-content: center; padding: 32px;
    background:
      radial-gradient(60vw 60vw at 12% 8%, rgba(190,120,255,.38), transparent 60%),
      radial-gradient(55vw 55vw at 88% 92%, rgba(79,157,255,.38), transparent 60%),
      linear-gradient(135deg, #0b1020, #131a2e 55%, #0a0f1c);
    background-attachment: fixed;
  }}
  .card {{
    max-width: 540px; text-align: center; border-radius: 26px; padding: 40px 34px;
    display: flex; flex-direction: column; align-items: center; gap: 16px;
    background: rgba(255,255,255,.07);
    backdrop-filter: blur(22px) saturate(140%);
    -webkit-backdrop-filter: blur(22px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 10px 40px rgba(0,0,0,.45), inset 0 1px 0 rgba(255,255,255,.18);
  }}
  h1 {{ margin: 0; font-size: 26px; text-shadow: 0 2px 20px rgba(0,0,0,.35); }}
  p {{ color: rgba(226,234,246,.75); margin: 0; }}
  a.btn {{
    display: inline-block; padding: 13px 26px; border-radius: 14px; color: #06122a;
    background: linear-gradient(135deg, #7fbaff, #4f9dff); font-weight: 700;
    text-decoration: none; box-shadow: 0 10px 30px rgba(79,157,255,.4);
    transition: transform .16s ease; }}
  a.btn:hover {{ transform: translateY(-2px); }}
  a.ghost {{ color: rgba(226,234,246,.72); text-decoration: none; font-size: 13px; }}
</style></head><body>
  <div class="card">
    <h1>{name}</h1>
    <p>This tool is hosted by its own host program (from its GitHub releases),
       not as a static page. Grab the latest release, then run it to host the
       autoloader.</p>
    <a class="btn" href="{releases_url}">Latest release</a>
    <a class="ghost" href="{repo_url}">View on GitHub</a>
    <p><a class="ghost" href="../">&larr; Back</a></p>
  </div>
</body></html>
"""

_CONSOLE_HTML = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{console}</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; min-height: 100vh; color: #eef2f8;
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif; padding: 40px 24px;
    background:
      radial-gradient(60vw 60vw at 8% 4%, rgba(79,157,255,.40), transparent 60%),
      radial-gradient(55vw 55vw at 92% 96%, rgba(126,224,162,.38), transparent 60%),
      linear-gradient(135deg, #0b1020, #131a2e 55%, #0a0f1c);
    background-attachment: fixed;
  }}
  .panel {{
    max-width: 640px; margin: 0 auto; border-radius: 26px; padding: 30px 28px;
    background: rgba(255,255,255,.07);
    backdrop-filter: blur(22px) saturate(140%);
    -webkit-backdrop-filter: blur(22px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: 0 10px 40px rgba(0,0,0,.45), inset 0 1px 0 rgba(255,255,255,.18);
  }}
  h1 {{ font-size: 30px; font-weight: 800; margin: 2px 0 4px; text-align: center;
        text-shadow: 0 2px 20px rgba(0,0,0,.35); }}
  p.lead {{ color: rgba(226,234,246,.72); text-align: center; margin: 0 0 26px; }}
  a.back {{ color: rgba(226,234,246,.72); text-decoration: none; font-size: 13px; }}
  .list {{ display: flex; flex-direction: column; gap: 12px; }}
  a.src {{
    display: block; padding: 18px 20px; border-radius: 16px; color: #fff;
    text-decoration: none; font-size: 16px; font-weight: 600;
    background: rgba(255,255,255,.06);
    backdrop-filter: blur(10px) saturate(140%);
    -webkit-backdrop-filter: blur(10px) saturate(140%);
    border: 1px solid rgba(255,255,255,.16);
    box-shadow: inset 0 1px 0 rgba(255,255,255,.18);
    transition: transform .16s ease, border-color .16s ease, box-shadow .16s ease;
  }}
  a.src:hover {{ transform: translateY(-2px); border-color: rgba(255,255,255,.4);
                 box-shadow: 0 12px 34px rgba(126,224,162,.3); }}
</style></head><body>
  <div class="panel">
    <p><a class="back" href="../">&larr; Back</a></p>
    <h1>{console}</h1>
    <p class="lead">Pick a host — served locally from your PC.</p>
    <div class="list">{cards}</div>
  </div>
</body></html>
"""
