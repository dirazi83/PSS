"""Application bootstrap: create the QApplication, build the shell, show it.

Uses a Windows 11 Task Manager-style interface with left sidebar navigation.
Falls back to the classic shell if the new shell fails to load.
"""

from __future__ import annotations

import logging
import sys

from PySide6.QtWidgets import QApplication

from .shared.paths import ensure_app_dirs
from .shared.theme import MacPalette, Palette, stylesheet


def _build_classic_shell(app: QApplication):
    """The original Fusion + custom-QSS tabbed shell (fallback)."""
    from .interface.shell import MainWindow
    app.setStyle("Fusion")
    if sys.platform == "darwin":
        # Modern macOS "Liquid Glass" theme + the real SF Pro system font.
        from PySide6.QtGui import QColor, QFontDatabase, QPalette, QPaletteColorRole
        sysfont = QFontDatabase.systemFont(QFontDatabase.SystemFont.GeneralFont)
        # Match the stylesheet, which sizes text in PIXELS. Using point size
        # here (≈17px on Retina) while the QSS paints 13px clips combo/input
        # text inside boxes laid out for the smaller metric.
        sysfont.setPixelSize(13)
        app.setFont(sysfont)
        # A dark base palette so the theme's translucent rgba() surfaces layer
        # over dark (the material look) instead of Fusion's default white base.
        dark = QColor("#1c1c1e")
        text = QColor("#f5f5f7")
        pal = QPalette()
        for role in (QPaletteColorRole.Window, QPaletteColorRole.Base, QPaletteColorRole.Button):
            pal.setColor(role, dark)
        pal.setColor(QPaletteColorRole.AlternateBase, QColor("#242429"))
        for role in (QPaletteColorRole.WindowText, QPaletteColorRole.Text, QPaletteColorRole.ButtonText,
                     QPaletteColorRole.BrightText):
            pal.setColor(role, text)
        pal.setColor(QPaletteColorRole.ToolTipBase, QColor("#2c2c2e"))
        pal.setColor(QPaletteColorRole.ToolTipText, text)
        pal.setColor(QPaletteColorRole.PlaceholderText, QColor(235, 235, 245, 110))
        pal.setColor(QPaletteColorRole.Highlight, QColor("#0A84FF"))
        pal.setColor(QPaletteColorRole.HighlightedText, QColor("#ffffff"))
        pal.setColor(QPaletteColorRole.Disabled, QPaletteColorRole.Text, QColor(235, 235, 245, 90))
        app.setPalette(pal)
        app.setStyleSheet(stylesheet(MacPalette))
    else:
        app.setStyleSheet(stylesheet(Palette))
    return MainWindow()


def main() -> int:
    # Create payloads/, host/ and temp/ working folders before anything else.
    ensure_app_dirs()

    app = QApplication(sys.argv)
    app.setApplicationName("PlayStation Studio")
    app.setApplicationDisplayName("PlayStation Studio")

    # Use the new Windows 11 Task Manager-style shell
    try:
        from .interface.win11_shell import Win11MainWindow
        win = Win11MainWindow()
    except Exception as e:
        logging.getLogger(__name__).info(
            "Win11 shell unavailable (%s); using the classic shell", e)
        win = _build_classic_shell(app)

    win.show()
    return app.exec()


if __name__ == "__main__":
    raise SystemExit(main())
