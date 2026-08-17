"""Centralized SVG icon system.

Why this exists: the UI previously used Unicode glyphs (``◀ ▶ ↑ ⟳ ← → ▲ ▼``)
as button "icons". Those depend on the system font shipping the glyph, and on
many machines they render as empty tofu boxes (□) — the "arrows show as squares"
bug. These icons are drawn from inline SVG via :class:`QSvgRenderer`, so they:

* never depend on a system font (no tofu),
* stay crisp at any size / DPI (true vector),
* need no external files (packaging-safe under PyInstaller),
* recolor to match the theme foreground.

Usage::

    from ..shared.icons import themed_icon
    btn.setIcon(themed_icon("chevron_down"))
    btn.setIconSize(QSize(16, 16))
"""

from __future__ import annotations

from PySide6.QtCore import QByteArray, Qt
from PySide6.QtGui import QIcon, QPainter, QPixmap
from PySide6.QtSvg import QSvgRenderer
from PySide6.QtWidgets import QApplication

# Default foreground: Windows 11 dark-mode primary text.
DEFAULT_COLOR = "#E6E6E6"

# Icons drawn as filled shapes (fill=color) rather than stroked outlines.
_FILLED = {"play", "stop", "circle"}

# SVG inner markup for each icon (24x24 viewBox). Stroke icons omit fill; the
# template supplies stroke/fill from the requested colour.
_PATHS: dict[str, str] = {
    "chevron_up": '<path d="M6 15l6-6 6 6"/>',
    "chevron_down": '<path d="M6 9l6 6 6-6"/>',
    "chevron_left": '<path d="M15 6l-6 6 6 6"/>',
    "chevron_right": '<path d="M9 6l6 6-6 6"/>',
    "arrow_up": '<path d="M12 19V5"/><path d="M6 11l6-6 6 6"/>',
    "arrow_down": '<path d="M12 5v14"/><path d="M6 13l6 6 6-6"/>',
    "refresh": '<path d="M21 12a9 9 0 1 1-3-6.7"/><path d="M21 4v5h-5"/>',
    "upload": '<path d="M12 15V4"/><path d="M7 9l5-5 5 5"/><path d="M5 20h14"/>',
    "download": '<path d="M12 4v11"/><path d="M7 10l5 5 5-5"/><path d="M5 20h14"/>',
    "folder": '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
    "file": '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>',
    "search": '<circle cx="11" cy="11" r="7"/><path d="M21 21l-4.3-4.3"/>',
    "link": '<path d="M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1"/>'
    '<path d="M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1"/>',
    "globe": '<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a15 15 0 0 1 0 18a15 15 0 0 1 0-18"/>',
    "play": '<path d="M8 5v14l11-7z"/>',
    "stop": '<rect x="6" y="6" width="12" height="12" rx="2"/>',
    "plus": '<path d="M12 5v14"/><path d="M5 12h14"/>',
    "trash": '<path d="M4 7h16"/><path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>'
    '<path d="M6 7l1 13a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1l1-13"/>',
    "pencil": '<path d="M4 20h4L20 8l-4-4L4 16z"/>',
    "server": '<rect x="3" y="4" width="18" height="7" rx="2"/>'
    '<rect x="3" y="13" width="18" height="7" rx="2"/>'
    '<path d="M7 7.5h.01"/><path d="M7 16.5h.01"/>',
    "package": '<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path d="M4 7.5l8 4.5 8-4.5"/><path d="M12 12v9"/>',
    "rocket": '<path d="M5 15c-1.5 1.5-2 5-2 5s3.5-.5 5-2"/>'
    '<path d="M9 11a10 10 0 0 1 8-6c1 0 2 0 2 0s0 1 0 2a10 10 0 0 1'
    '-6 8l-2 1-3-3z"/><circle cx="14" cy="10" r="1.4"/>',
    "circle": '<circle cx="12" cy="12" r="6"/>',
    "info": '<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/>',
    "shield": '<path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z"/><path d="M9.5 12l1.8 1.8L15 10"/>',
}

# alias -> canonical name
_ALIAS = {
    "back": "chevron_left",
    "forward": "chevron_right",
    "up": "arrow_up",
    "browse": "folder",
    "connect": "link",
    "open": "link",
    "start": "play",
    "status": "circle",
}

_cache: dict[tuple[str, str, int, int], QIcon] = {}


def _svg_bytes(name: str, color: str) -> bytes:
    inner = _PATHS[name]
    if name in _FILLED:
        style = f'fill="{color}" stroke="none"'
    else:
        style = f'fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"'
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {style}>{inner}</svg>'
    return svg.encode("utf-8")


def themed_pixmap(name: str, color: str = DEFAULT_COLOR, size: int = 20) -> QPixmap:
    """Render an icon to a DPI-aware :class:`QPixmap`."""
    name = _ALIAS.get(name, name)
    if name not in _PATHS:
        name = "circle"
    app = QApplication.instance()
    ratio = float(app.devicePixelRatio()) if app else 1.0
    px = max(1, round(size * ratio))
    pm = QPixmap(px, px)
    pm.fill(Qt.GlobalColor.transparent)
    renderer = QSvgRenderer(QByteArray(_svg_bytes(name, color)))
    painter = QPainter(pm)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
    renderer.render(painter)
    painter.end()
    pm.setDevicePixelRatio(ratio)
    return pm


def themed_icon(name: str, color: str = DEFAULT_COLOR, size: int = 20) -> QIcon:
    """Return a cached :class:`QIcon` for ``name`` recoloured to ``color``.

    Args:
        name: Icon key (see :data:`_PATHS`) or an alias (see :data:`_ALIAS`).
        color: Any Qt/CSS colour string; defaults to the theme foreground.
        size: Logical pixel size to rasterise at.
    """
    app = QApplication.instance()
    ratio = round((float(app.devicePixelRatio()) if app else 1.0) * 100)
    key = (name, color, size, ratio)
    cached = _cache.get(key)
    if cached is None:
        cached = QIcon(themed_pixmap(name, color, size))
        _cache[key] = cached
    return cached
