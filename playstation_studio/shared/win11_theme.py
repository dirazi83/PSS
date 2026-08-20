"""Windows 11 Task Manager-inspired theme.

A clean, modern dark theme with:
- Left sidebar navigation with icon + text
- Mica-like translucent background effect
- Rounded corners and subtle borders
- System accent color integration
"""

from __future__ import annotations

import re


def _combo_arrow_path(color: str, size: int = 12) -> str:
    """Path to a cached down-chevron PNG for ``QComboBox::down-arrow``.

    QSS border-triangle tricks (border-left/right transparent, border-top
    solid) are unreliable across Qt styles — some styles paint their own
    "missing image" placeholder box instead of honouring the borders,
    which is exactly the "square/blank box" dropdown-arrow bug. Qt's QSS
    ``url()`` also does not reliably support ``data:`` URIs (silently
    renders nothing), so the chevron is rendered once via the same SVG
    pipeline every other icon in the app uses (see shared/icons.py) and
    cached to a real file under the app data dir — a plain path is what
    QSS ``url()`` actually supports everywhere.
    """
    from .config import CONFIG_DIR
    from .icons import themed_pixmap

    safe_color = re.sub(r"[^a-zA-Z0-9]", "", color)
    cache_dir = CONFIG_DIR / "theme_cache"
    cache_dir.mkdir(parents=True, exist_ok=True)
    path = cache_dir / f"combo_arrow_{safe_color}_{size}.png"
    if not path.exists():
        themed_pixmap("chevron_down", color, size).save(str(path), "PNG")
    return path.as_posix()


class Win11Palette:
    """Windows 11 Task Manager color palette."""

    # Background layers
    bg = "#1a1a1a"
    sidebar_bg = "#202020"
    sidebar_hover = "#2d2d2d"
    sidebar_active = "#3d3d3d"
    content_bg = "#1a1a1a"
    card_bg = "#252525"
    surface = "#2d2d2d"
    surface_alt = "#333333"

    # Borders
    border = "#3d3d3d"
    border_subtle = "#2a2a2a"
    border_focus = "#0078d4"

    # Text
    text = "#ffffff"
    text_dim = "#b3b3b3"
    text_faint = "#737373"
    text_selected = "#ffffff"

    # Accent (Windows 11 blue)
    accent = "#0078d4"
    accent_hover = "#1a86d9"
    accent_press = "#006cbd"
    accent_soft = "rgba(0,120,212,0.15)"
    accent_glow = "rgba(0,120,212,0.08)"

    # Status colors
    success = "#6ccb5f"
    warning = "#fcb900"
    danger = "#f44336"
    info = "#0078d4"

    # Fonts
    font_stack = '"Segoe UI", "SF Pro Text", "Helvetica Neue", sans-serif'
    mono_stack = '"SF Mono", "Consolas", "Menlo", monospace'

    # Radius
    r_card = "8px"
    r_btn = "6px"
    r_input = "6px"
    r_list = "8px"

    @classmethod
    def status_color(cls, status: str) -> str:
        return {
            "Queued": cls.text_faint,
            "Running": cls.info,
            "Done": cls.success,
            "Failed": cls.danger,
            "Skipped": cls.warning,
            "Stopped": cls.warning,
        }.get(status, cls.text_dim)


def win11_stylesheet(p: type[Win11Palette] = Win11Palette) -> str:
    """Generate Windows 11 Task Manager style QSS."""
    # Qt/PySide double-paints ::down-arrow when state-variant selectors
    # (:hover::down-arrow etc.) coexist with the base rule — a QSS
    # compound-subcontrol-pseudo-state bug, confirmed empirically. One
    # static colour avoids it; the combo's border/background still dim on
    # :disabled via a different (unaffected) selector.
    arrow_normal = _combo_arrow_path(p.text_dim)
    return f"""
    /* ========================================
       ROOT & GLOBAL
       ======================================== */
    * {{
        font-family: {p.font_stack};
        font-size: 13px;
        color: {p.text};
        outline: none;
    }}

    QWidget#Root {{
        background: {p.bg};
    }}

    /* ========================================
       SIDEBAR STYLING
       ======================================== */
    QFrame#Sidebar {{
        background: {p.sidebar_bg};
        border-right: 1px solid {p.border_subtle};
    }}

    QLabel#SidebarTitle {{
        font-size: 16px;
        font-weight: 700;
        color: {p.text};
        padding: 0;
    }}

    QLabel#SidebarVersion {{
        font-size: 11px;
        color: {p.text_faint};
        padding: 12px 0;
    }}

    QPushButton#SidebarCollapseBtn {{
        background: transparent;
        border: none;
        color: {p.text_dim};
        font-size: 18px;
        padding: 4px 8px;
        border-radius: 4px;
    }}

    QPushButton#SidebarCollapseBtn:hover {{
        background: {p.sidebar_hover};
        color: {p.text};
    }}

    QFrame#SidebarSeparator {{
        background: {p.border_subtle};
        max-height: 1px;
        border: none;
    }}

    /* ========================================
       SIDEBAR NAVIGATION BUTTONS
       ======================================== */
    QPushButton#SidebarButton {{
        background: transparent;
        border: none;
        border-radius: {p.r_btn};
        padding: 12px 16px;
        text-align: left;
        color: {p.text_dim};
        font-size: 13px;
        font-weight: 500;
        min-height: 48px;
    }}

    QPushButton#SidebarButton:hover {{
        background: {p.sidebar_hover};
        color: {p.text};
    }}

    QPushButton#SidebarButton:checked,
    QPushButton#SidebarButton[checked="true"] {{
        background: {p.sidebar_active};
        color: {p.text_selected};
        font-weight: 600;
    }}

    QPushButton#SidebarButton::icon {{
        min-width: 24px;
        min-height: 24px;
    }}

    /* ========================================
       TOP RIBBON NAV TABS (compact, horizontal)
       Distinct from the vertical #SidebarButton so the tabs stay short and
       the label is vertically centred (no dead space above/below the text).
       ======================================== */
    QFrame#TopNav {{
        background: {p.sidebar_bg};
        border-bottom: 1px solid {p.border_subtle};
    }}

    QPushButton#TopNavTab {{
        background: transparent;
        border: none;
        border-radius: {p.r_btn};
        padding: 5px 12px;
        text-align: center;
        color: {p.text_dim};
        font-size: 13px;
        font-weight: 500;
        min-height: 28px;
        max-height: 30px;
    }}

    QPushButton#TopNavTab:hover {{
        background: {p.sidebar_hover};
        color: {p.text};
    }}

    QPushButton#TopNavTab:checked,
    QPushButton#TopNavTab[checked="true"] {{
        background: {p.sidebar_active};
        color: {p.text_selected};
        font-weight: 600;
    }}

    QPushButton#SidebarToggleBtn {{
        background: transparent;
        border: none;
        border-radius: {p.r_btn};
    }}

    QPushButton#SidebarToggleBtn:hover {{
        background: {p.sidebar_hover};
    }}

    /* Sidebar action buttons */
    QPushButton#SidebarActionBtn {{
        background: transparent;
        border: none;
        border-radius: {p.r_btn};
        padding: 10px 16px;
        text-align: left;
        color: {p.text_faint};
        font-size: 12px;
        min-height: 40px;
    }}

    QPushButton#SidebarActionBtn:hover {{
        background: {p.sidebar_hover};
        color: {p.text_dim};
    }}

    /* ========================================
       CARDS & PANELS
       ======================================== */
    QFrame#Card, QFrame#Panel {{
        background: {p.card_bg};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_card};
        padding: 16px;
    }}

    QGroupBox {{
        background: {p.card_bg};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_card};
        margin-top: 16px;
        padding-top: 16px;
        font-weight: 600;
    }}

    QGroupBox::title {{
        subcontrol-origin: margin;
        subcontrol-position: top left;
        padding: 0 8px;
        color: {p.text_dim};
    }}

    QLabel#SectionTitle {{
        font-size: 12px;
        font-weight: 600;
        color: {p.text_dim};
        letter-spacing: 0.5px;
        text-transform: uppercase;
    }}

    QLabel#Title {{
        font-size: 24px;
        font-weight: 600;
        color: {p.text};
    }}

    QLabel#Subtitle {{
        font-size: 13px;
        color: {p.text_dim};
    }}

    /* ========================================
       BUTTONS
       ======================================== */
    QPushButton {{
        background: {p.surface};
        border: 1px solid {p.border};
        border-radius: {p.r_btn};
        padding: 8px 16px;
        color: {p.text};
        font-weight: 500;
        min-height: 20px;
    }}

    QPushButton:hover {{
        background: {p.surface_alt};
        border-color: {p.border_focus};
    }}

    QPushButton:pressed {{
        background: {p.card_bg};
    }}

    QPushButton:disabled {{
        color: {p.text_faint};
        background: {p.card_bg};
        border-color: {p.border_subtle};
    }}

    QPushButton#Primary {{
        background: {p.accent};
        border: none;
        color: white;
        padding: 10px 20px;
        font-weight: 600;
    }}

    QPushButton#Primary:hover {{
        background: {p.accent_hover};
    }}

    QPushButton#Primary:pressed {{
        background: {p.accent_press};
    }}

    QPushButton#Primary:disabled {{
        background: {p.border};
        color: {p.text_faint};
    }}

    QPushButton#Danger {{
        background: transparent;
        border: 1px solid {p.danger};
        color: {p.danger};
    }}

    QPushButton#Danger:hover {{
        background: rgba(244,67,54,0.15);
    }}

    QPushButton#Ghost {{
        background: transparent;
        border: none;
        color: {p.text_dim};
    }}

    QPushButton#Ghost:hover {{
        background: {p.surface};
        color: {p.text};
    }}

    /* ========================================
       INPUTS
       ======================================== */
    QLineEdit, QComboBox, QSpinBox, QPlainTextEdit, QTextEdit {{
        background: {p.card_bg};
        border: 1px solid {p.border};
        border-radius: {p.r_input};
        padding: 8px 12px;
        color: {p.text};
        selection-background-color: {p.accent};
        min-height: 20px;
    }}

    QLineEdit:focus, QComboBox:focus, QSpinBox:focus,
    QPlainTextEdit:focus, QTextEdit:focus {{
        border-color: {p.accent};
    }}

    QLineEdit:disabled, QComboBox:disabled, QSpinBox:disabled {{
        background: {p.bg};
        color: {p.text_faint};
        border-color: {p.border_subtle};
    }}

    QLineEdit::placeholder {{
        color: {p.text_faint};
    }}

    QComboBox::drop-down {{
        border: none;
        background: transparent;
        width: 26px;
    }}

    QComboBox::down-arrow {{
        image: url({arrow_normal});
        width: 12px;
        height: 12px;
        margin-right: 10px;
    }}

    QComboBox QAbstractItemView {{
        background: {p.surface};
        border: 1px solid {p.border};
        border-radius: {p.r_input};
        selection-background-color: {p.accent};
        padding: 4px;
        outline: none;
    }}

    QSpinBox::up-button, QSpinBox::down-button {{
        width: 18px;
        border: none;
        background: transparent;
    }}

    /* ========================================
       CHECKBOXES
       ======================================== */
    QCheckBox {{
        spacing: 8px;
        color: {p.text};
    }}

    QCheckBox::indicator {{
        width: 18px;
        height: 18px;
        border-radius: 4px;
        border: 2px solid {p.border};
        background: {p.card_bg};
    }}

    QCheckBox::indicator:hover {{
        border-color: {p.accent};
    }}

    QCheckBox::indicator:checked {{
        background: {p.accent};
        border-color: {p.accent};
    }}

    QCheckBox::indicator:disabled {{
        background: {p.bg};
        border-color: {p.border_subtle};
    }}

    /* ========================================
       TABLES
       ======================================== */
    QTableWidget, QTableView {{
        background: {p.card_bg};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_card};
        gridline-color: transparent;
        selection-background-color: {p.accent_soft};
        selection-color: {p.text};
        outline: none;
    }}

    QTableWidget::item, QTableView::item {{
        padding: 8px 12px;
        border-bottom: 1px solid {p.border_subtle};
    }}

    QTableWidget::item:hover, QTableView::item:hover {{
        background: {p.accent_glow};
    }}

    QTableWidget::item:selected, QTableView::item:selected {{
        background: {p.accent_soft};
    }}

    QHeaderView::section {{
        background: {p.surface};
        color: {p.text_dim};
        border: none;
        border-bottom: 1px solid {p.border};
        padding: 10px 12px;
        font-weight: 600;
        font-size: 12px;
    }}

    QTableCornerButton::section {{
        background: {p.surface};
        border: none;
    }}

    /* ========================================
       LISTS
       ======================================== */
    QListWidget, QListView {{
        background: {p.card_bg};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_list};
        outline: none;
        padding: 4px;
    }}

    QListWidget::item, QListView::item {{
        padding: 10px 12px;
        border-radius: {p.r_btn};
        color: {p.text};
    }}

    QListWidget::item:hover, QListView::item:hover {{
        background: {p.surface};
    }}

    QListWidget::item:selected, QListView::item:selected {{
        background: {p.accent};
        color: white;
    }}

    QListWidget::item:disabled, QListView::item:disabled {{
        color: {p.text_faint};
    }}

    /* ========================================
       TABS
       ======================================== */
    QTabWidget::pane {{
        border: none;
        background: transparent;
    }}

    QTabBar::tab {{
        background: transparent;
        color: {p.text_dim};
        padding: 10px 16px;
        margin-right: 0;
        border: none;
        border-bottom: 2px solid transparent;
    }}

    QTabBar::tab:selected {{
        color: {p.text};
        border-bottom: 2px solid {p.accent};
    }}

    QTabBar::tab:hover:!selected {{
        color: {p.text};
        border-bottom: 2px solid {p.border};
    }}

    /* ========================================
       PROGRESS BARS
       ======================================== */
    QProgressBar {{
        background: {p.surface};
        border: none;
        border-radius: 4px;
        height: 8px;
        text-align: center;
        font-size: 10px;
        color: {p.text};
    }}

    QProgressBar::chunk {{
        background: {p.accent};
        border-radius: 4px;
    }}

    QProgressBar#Overall::chunk {{
        background: {p.success};
    }}

    /* ========================================
       LOG / CONSOLE
       ======================================== */
    QPlainTextEdit#Log {{
        background: {p.bg};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_input};
        font-family: {p.mono_stack};
        font-size: 12px;
        color: {p.text_dim};
        padding: 12px;
    }}

    /* ========================================
       STATUS BAR
       ======================================== */
    QStatusBar {{
        background: {p.sidebar_bg};
        color: {p.text_dim};
        border-top: 1px solid {p.border_subtle};
        font-size: 12px;
        padding: 4px 12px;
    }}

    QStatusBar#AppStatus {{
        background: {p.sidebar_bg};
        color: {p.text_dim};
    }}

    /* ========================================
       DROP ZONE
       ======================================== */
    QFrame#DropZone {{
        background: {p.card_bg};
        border: 2px dashed {p.border};
        border-radius: {p.r_card};
    }}

    QFrame#DropZone[active="true"] {{
        border: 2px dashed {p.accent};
        background: {p.accent_soft};
    }}

    QLabel#DropIcon {{
        font-size: 48px;
        color: {p.accent};
    }}

    QLabel#DropHead {{
        font-size: 16px;
        font-weight: 600;
        color: {p.text};
    }}

    QLabel#DropSub {{
        font-size: 13px;
        color: {p.text_faint};
    }}

    /* ========================================
       DIALOGS
       ======================================== */
    QDialog {{
        background: {p.card_bg};
        color: {p.text};
    }}

    QMessageBox {{
        background: {p.card_bg};
    }}

    QMessageBox QLabel {{
        color: {p.text};
    }}

    /* ========================================
       MENUS
       ======================================== */
    QMenuBar {{
        background: {p.sidebar_bg};
        color: {p.text};
        border-bottom: 1px solid {p.border_subtle};
        padding: 4px 8px;
    }}

    QMenuBar::item {{
        background: transparent;
        padding: 6px 10px;
        border-radius: {p.r_btn};
    }}

    QMenuBar::item:selected {{
        background: {p.surface};
    }}

    QMenu {{
        background: {p.surface};
        border: 1px solid {p.border};
        border-radius: {p.r_input};
        padding: 6px;
    }}

    QMenu::item {{
        padding: 8px 24px 8px 12px;
        border-radius: {p.r_btn};
    }}

    QMenu::item:selected {{
        background: {p.accent};
        color: white;
    }}

    QMenu::separator {{
        height: 1px;
        background: {p.border};
        margin: 6px 10px;
    }}

    /* ========================================
       SCROLL BARS
       ======================================== */
    QScrollBar:vertical {{
        background: transparent;
        width: 12px;
        margin: 0;
    }}

    QScrollBar::handle:vertical {{
        background: {p.border};
        border-radius: 6px;
        min-height: 30px;
        margin: 2px;
    }}

    QScrollBar::handle:vertical:hover {{
        background: {p.text_faint};
    }}

    QScrollBar::add-line, QScrollBar::sub-line {{
        height: 0;
    }}

    QScrollBar:horizontal {{
        background: transparent;
        height: 12px;
        margin: 0;
    }}

    QScrollBar::handle:horizontal {{
        background: {p.border};
        border-radius: 6px;
        min-width: 30px;
        margin: 2px;
    }}

    QScrollBar::handle:horizontal:hover {{
        background: {p.text_faint};
    }}

    /* ========================================
       TOOLTIPS
       ======================================== */
    QToolTip {{
        background: {p.surface};
        color: {p.text};
        border: 1px solid {p.border};
        border-radius: {p.r_btn};
        padding: 6px 10px;
    }}

    /* ========================================
       MISC
       ======================================== */
    QLabel#Cover {{
        background: {p.surface};
        border: 1px solid {p.border_subtle};
        border-radius: {p.r_list};
        color: {p.text_faint};
    }}

    QLabel#Pill {{
        background: {p.surface};
        border: 1px solid {p.border};
        border-radius: 10px;
        padding: 4px 10px;
        font-size: 11px;
        font-weight: 600;
    }}

    QLabel#VersionBadge {{
        background: {p.accent};
        color: white;
        font-weight: 700;
        font-size: 12px;
        letter-spacing: 1px;
        border-radius: 10px;
        padding: 6px 12px;
    }}

    QSlider::groove:horizontal {{
        height: 4px;
        background: {p.surface};
        border-radius: 2px;
    }}

    QSlider::sub-page:horizontal {{
        background: {p.accent};
        border-radius: 2px;
    }}

    QSlider::handle:horizontal {{
        background: white;
        width: 14px;
        height: 14px;
        margin: -5px 0;
        border-radius: 7px;
    }}

    QSplitter::handle {{
        background: {p.border_subtle};
    }}

    QSplitter::handle:horizontal {{
        width: 1px;
    }}

    QSplitter::handle:vertical {{
        height: 1px;
    }}
    """
