"""Unified self-host hub + offline site mirror.

Two capabilities, both for *authorised, self-hosted* PS4 homebrew content:

* :func:`build_hub` writes a single self-contained landing page (dark theme,
  no external CSS/JS/fonts) that gathers every exploit host, firmware entry and
  bundled exploit into one place. Serve the returned folder with the existing
  :class:`~playstation_studio.ps4_manager.remote_install.ExploitHost` and the
  console browser hits *your* PC instead of a live site.

* :class:`SiteMirror` downloads an authorised host (e.g. ``karo218.ir``) into a
  local folder so it can be served offline. It is a best-effort, depth-limited
  same-origin crawl — enough to host the firmware selector and its payloads
  locally. It needs network access at run time; nothing is bundled.
"""

from __future__ import annotations

import html
import re
import urllib.parse
import urllib.request
from pathlib import Path

from PySide6.QtCore import QThread, Signal

_UA = {"User-Agent": "PlayStation-Studio-Hub"}

# Firmware quick-links commonly needed when hosting exploits locally.
FIRMWARES = [
    "1.01",
    "1.76",
    "4.05",
    "4.55",
    "5.05",
    "6.72",
    "7.02",
    "7.55",
    "8.03",
    "9.00",
    "11.00",
]


def _card(title: str, subtitle: str, href: str, badge: str = "") -> str:
    badge_html = f'<span class="badge">{html.escape(badge)}</span>' if badge else ""
    return (
        f'<a class="card" href="{html.escape(href)}">'
        f'<div class="card-title">{html.escape(title)}{badge_html}</div>'
        f'<div class="card-sub">{html.escape(subtitle)}</div></a>'
    )


def build_hub(
    dest: Path,
    sources: list[dict],
    hosts: list[dict],
    bundled_dir: Path | None = None,
) -> Path:
    """Generate the unified hub site into ``dest`` and return the folder.

    Args:
        dest: Destination folder (created if missing).
        sources: Exploit repositories (name/url/description/firmwares).
        hosts: Popular exploit hosts (name/url).
        bundled_dir: Optional bundled ``exploit_host`` folder to link locally.
    """
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)

    host_cards = "\n".join(_card(h["name"], h.get("url", ""), h.get("url", "#")) for h in hosts)
    source_cards = "\n".join(
        _card(s["name"], s.get("description", ""), s.get("url", "#"), s.get("firmwares", "")) for s in sources
    )
    fw_cards = "\n".join(_card(f"Firmware {fw}", "Karo local payloads", f"karo/{fw}/", fw) for fw in FIRMWARES)

    # Link the bundled exploit host if it was copied alongside the hub.
    bundled_html = ""
    if bundled_dir and Path(bundled_dir).exists():
        bundled_html = (
            '<h2>Bundled Exploits</h2><div class="grid">'
            + _card("Bundled Exploit Host", "Served from this PC", "bundled/")
            + "</div>"
        )

    page = _TEMPLATE.format(
        host_cards=host_cards,
        source_cards=source_cards,
        fw_cards=fw_cards,
        bundled_html=bundled_html,
    )
    (dest / "index.html").write_text(page, encoding="utf-8")
    return dest


class SiteMirror(QThread):
    """Best-effort, depth-limited same-origin mirror of an authorised host."""

    progress = Signal(str)  # human-readable status line
    done = Signal(int)  # number of files saved
    failed = Signal(str)

    # Which links to follow / assets to pull for offline hosting.
    _ASSET_RE = re.compile(r'(?:href|src)\s*=\s*["\']([^"\'#?]+)["\']', re.IGNORECASE)

    def __init__(self, url: str, dest: Path, max_pages: int = 60, parent: object = None) -> None:
        super().__init__(parent)
        self.url = url if "://" in url else f"http://{url}"
        self.dest = Path(dest)
        self.max_pages = max_pages
        self._cancel = False

    def cancel(self) -> None:
        self._cancel = True

    def _save(self, rel: str, data: bytes) -> None:
        rel = rel.lstrip("/") or "index.html"
        if rel.endswith("/"):
            rel += "index.html"
        out = self.dest / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(data)

    def run(self) -> None:
        try:
            self.dest.mkdir(parents=True, exist_ok=True)
            origin = urllib.parse.urlsplit(self.url)
            base_host = origin.netloc
            queue: list[str] = [self.url]
            seen: set[str] = set()
            saved = 0

            while queue and len(seen) < self.max_pages:
                if self._cancel:
                    self.progress.emit("Cancelled.")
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
                    self.progress.emit(f"skip {cur} ({e})")
                    continue

                rel = parts.path or "/"
                self._save(rel, data)
                saved += 1
                self.progress.emit(f"Saved {rel}  ({saved} files)")

                # Follow links only inside HTML pages.
                if "html" in ctype or rel.endswith((".html", "/")):
                    text = data.decode("utf-8", "ignore")
                    for m in self._ASSET_RE.findall(text):
                        nxt = urllib.parse.urljoin(cur, m)
                        np = urllib.parse.urlsplit(nxt)
                        if np.netloc == base_host and nxt not in seen:
                            queue.append(nxt)

            self.done.emit(saved)
        except Exception as e:  # surface any crawl error to the UI
            self.failed.emit(str(e))


_TEMPLATE = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>PlayStation Studio · Self-Host Hub</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; background: #1a1a1a; color: #e6e6e6;
         font-family: "Segoe UI", system-ui, -apple-system, sans-serif; }}
  header {{ padding: 28px 24px 8px; }}
  h1 {{ margin: 0; font-size: 22px; }}
  .sub {{ color: #9aa0b4; font-size: 13px; margin-top: 4px; }}
  h2 {{ margin: 26px 24px 8px; font-size: 15px; color: #b3b3b3;
        text-transform: uppercase; letter-spacing: .04em; }}
  .grid {{ display: grid; gap: 12px; padding: 0 24px;
           grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); }}
  .card {{ display: block; background: #252525; border: 1px solid #3d3d3d;
           border-radius: 8px; padding: 14px 16px; text-decoration: none;
           color: inherit; transition: border-color .15s, background .15s; }}
  .card:hover {{ background: #2d2d2d; border-color: #0078d4; }}
  .card-title {{ font-weight: 600; font-size: 14px; }}
  .card-sub {{ color: #9aa0b4; font-size: 12px; margin-top: 4px;
               word-break: break-all; }}
  .badge {{ background: #0078d4; color: #fff; font-size: 10px; font-weight: 700;
            border-radius: 6px; padding: 1px 6px; margin-left: 8px; }}
  footer {{ color: #737373; font-size: 12px; padding: 28px 24px; }}
</style></head><body>
<header>
  <h1>PlayStation Studio — Self-Host Hub</h1>
  <div class="sub">Everything served from this PC. On your console browser,
     open your PC's IP address.</div>
</header>
<h2>Exploit Hosts</h2>
<div class="grid">{host_cards}</div>
<h2>Firmware · Karo (local)</h2>
<div class="grid">{fw_cards}</div>
<h2>Exploit Repositories</h2>
<div class="grid">{source_cards}</div>
{bundled_html}
<footer>For authorised homebrew use on consoles you own.</footer>
</body></html>
"""
