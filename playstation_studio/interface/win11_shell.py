"""Windows 11 Task Manager-style shell with modern sidebar navigation.

Features:
- Collapsible left sidebar with smooth animation
- Compact navigation with icons and text
- Professional styling similar to web admin panels
- Smooth navigation between pages
"""

from __future__ import annotations

from PySide6.QtCore import QSize, Qt, Property, QPropertyAnimation, QEasingCurve, QByteArray
from PySide6.QtGui import QAction, QActionGroup, QIcon, QKeySequence, QFont
from PySide6.QtWidgets import (
    QApplication,
    QFrame,
    QHBoxLayout,
    QLabel,
    QMainWindow,
    QPushButton,
    QSizePolicy,
    QSpacerItem,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from .help_actions import HelpActionsMixin
from ..ftp_client.ftp_tab import FtpClientTab
from ..payload_sender.sender_tab import PayloadSenderTab
from ..ps4_manager.library_tab import Ps4LibraryTab
from ..ps4_manager.exploit_search_tab import ExploitSearchTab
from ..ps4_manager.pkg_renamer_tab import PkgRenamerTab
from ..ps5_compressor.compressor_tab import Ps5CompressTab
from ..shared.win11_theme import win11_stylesheet


# Navigation items configuration: (key, icon_emoji, label, status_text)
NAV_ITEMS = [
    ("ps4", "📦", "PKG Manager", "Manage PS4 packages"),
    ("exploit", "🌐", "Exploit Host", "Host PS4 exploits locally"),
    ("renamer", "✏️", "PKG Renamer", "Rename PS4 PKG files"),
    ("ps5", "💾", "PS5 Compressor", "Compress PS5 images"),
    ("payload", "🚀", "Payloads", "Send payloads to console"),
    ("ftp", "📁", "FTP Client", "Connect via FTP"),
]

# Bottom actions: (key, icon_emoji, label, callback_suffix)
BOTTOM_ACTIONS = [
    ("updates", "🔄", "Check for Updates", "_check_updates"),
    ("docs", "📚", "Documentation", "_show_docs"),
    ("about", "ℹ️", "About", "_show_about"),
]

# Sidebar widths
SIDEBAR_EXPANDED_WIDTH = 220
SIDEBAR_COLLAPSED_WIDTH = 56


class NavButton(QPushButton):
    """Compact navigation button with icon and text."""

    def __init__(self, icon_emoji: str, text: str, parent: QWidget | None = None):
        super().__init__(parent)
        self.setObjectName("SidebarButton")
        self._icon_emoji = icon_emoji
        self._text = text
        self._expanded = True
        self._update_text()
        self.setCheckable(True)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self._is_selected = False
        self._key = ""

    def set_key(self, key: str) -> None:
        self._key = key

    def get_key(self) -> str:
        return self._key

    def set_selected(self, selected: bool) -> None:
        if self._is_selected != selected:
            self._is_selected = selected
            self.setChecked(selected)
            self.setProperty("checked", selected)
            self.style().unpolish(self)
            self.style().polish(self)
            self.update()

    def is_selected(self) -> bool:
        return self._is_selected

    def set_expanded(self, expanded: bool) -> None:
        """Set expanded/collapsed state."""
        if self._expanded != expanded:
            self._expanded = expanded
            self._update_text()

    def _update_text(self) -> None:
        """Update button text based on expanded state."""
        if self._expanded:
            self.setText(f"  {self._icon_emoji}    {self._text}")
            self.setToolTip("")
        else:
            self.setText(self._icon_emoji)
            self.setToolTip(self._text)


class ActionButton(QPushButton):
    """Action button for bottom sidebar actions."""

    def __init__(self, icon_emoji: str, text: str, parent: QWidget | None = None):
        super().__init__(parent)
        self.setObjectName("SidebarActionBtn")
        self._icon_emoji = icon_emoji
        self._text = text
        self._expanded = True
        self._update_text()
        self.setCursor(Qt.CursorShape.PointingHandCursor)

    def set_expanded(self, expanded: bool) -> None:
        """Set expanded/collapsed state."""
        if self._expanded != expanded:
            self._expanded = expanded
            self._update_text()

    def _update_text(self) -> None:
        """Update button text based on expanded state."""
        if self._expanded:
            self.setText(f"  {self._icon_emoji}    {self._text}")
            self.setToolTip("")
        else:
            self.setText(self._icon_emoji)
            self.setToolTip(self._text)


class CollapsibleSidebar(QFrame):
    """Collapsible sidebar with animation."""

    def __init__(self, parent: QWidget | None = None):
        super().__init__(parent)
        self.setObjectName("Sidebar")
        self._expanded_width = SIDEBAR_EXPANDED_WIDTH
        self._collapsed_width = SIDEBAR_COLLAPSED_WIDTH
        self._is_expanded = True

        # Pin maximumWidth to the expanded width and drive the actual width by
        # animating *minimumWidth*. Animating maximumWidth alone lets the stretchy
        # content area squeeze the sidebar back down to its minimum (that was the
        # "sidebar shows collapsed / labels cut off" bug).
        self.setMaximumWidth(self._expanded_width)
        self.setMinimumWidth(self._expanded_width)      # starts expanded

        self._animation = QPropertyAnimation(self, b"minimumWidth")
        self._animation.setDuration(250)
        self._animation.setEasingCurve(QEasingCurve.Type.InOutCubic)

        self._build_ui()

    def _build_ui(self) -> None:
        """Build the sidebar layout."""
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(0)

        # Header with title and toggle button
        self.header = QWidget()
        header_layout = QHBoxLayout(self.header)
        header_layout.setContentsMargins(12, 10, 8, 10)
        header_layout.setSpacing(8)

        self.title_label = QLabel("PlayStation Studio")
        self.title_label.setObjectName("SidebarTitle")
        header_layout.addWidget(self.title_label)
        header_layout.addStretch()

        # Toggle button with arrow icon
        self.toggle_btn = QPushButton("◀")
        self.toggle_btn.setObjectName("SidebarToggleBtn")
        self.toggle_btn.setFixedSize(30, 30)
        self.toggle_btn.setCursor(Qt.CursorShape.PointingHandCursor)
        self.toggle_btn.setToolTip("Collapse Sidebar (Ctrl+B)")
        self.toggle_btn.clicked.connect(self.toggle)
        header_layout.addWidget(self.toggle_btn)

        layout.addWidget(self.header)

        # Divider
        divider1 = QFrame()
        divider1.setObjectName("SidebarSeparator")
        divider1.setFrameShape(QFrame.Shape.HLine)
        divider1.setMaximumHeight(1)
        layout.addWidget(divider1)

        # Navigation items container
        self.nav_widget = QWidget()
        self.nav_layout = QVBoxLayout(self.nav_widget)
        self.nav_layout.setContentsMargins(6, 8, 6, 8)
        self.nav_layout.setSpacing(2)
        self._nav_buttons: dict[str, NavButton] = {}
        layout.addWidget(self.nav_widget, stretch=1)

        # Divider before actions
        self.action_divider = QFrame()
        self.action_divider.setObjectName("SidebarSeparator")
        self.action_divider.setFrameShape(QFrame.Shape.HLine)
        self.action_divider.setMaximumHeight(1)
        layout.addWidget(self.action_divider)

        # Bottom actions container
        self.actions_widget = QWidget()
        self.actions_layout = QVBoxLayout(self.actions_widget)
        self.actions_layout.setContentsMargins(6, 8, 6, 8)
        self.actions_layout.setSpacing(2)
        self._action_buttons: list[ActionButton] = []
        layout.addWidget(self.actions_widget)

        # Version label
        self.version_label = QLabel("v1.0.6")
        self.version_label.setObjectName("SidebarVersion")
        self.version_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        layout.addWidget(self.version_label)

    def add_nav_button(self, key: str, icon_emoji: str, label: str, callback) -> NavButton:
        """Add a navigation button."""
        btn = NavButton(icon_emoji, label)
        btn.set_key(key)
        btn.clicked.connect(lambda checked=False, k=key: callback(k))
        self.nav_layout.addWidget(btn)
        self._nav_buttons[key] = btn
        return btn

    def add_action_button(self, icon_emoji: str, label: str, callback) -> ActionButton:
        """Add an action button."""
        btn = ActionButton(icon_emoji, label)
        btn.clicked.connect(callback)
        self.actions_layout.addWidget(btn)
        self._action_buttons.append(btn)
        return btn

    def set_active(self, key: str) -> None:
        """Set the active navigation item."""
        for nav_key, btn in self._nav_buttons.items():
            btn.set_selected(nav_key == key)

    def toggle(self) -> None:
        """Toggle sidebar expanded/collapsed state."""
        if self._is_expanded:
            self.collapse()
        else:
            self.expand()

    def expand(self) -> None:
        """Expand the sidebar."""
        if not self._is_expanded:
            self._is_expanded = True
            self._animate()

    def collapse(self) -> None:
        """Collapse the sidebar."""
        if self._is_expanded:
            self._is_expanded = False
            self._animate()

    def _animate(self) -> None:
        """Animate the sidebar width change."""
        target_width = self._expanded_width if self._is_expanded else self._collapsed_width

        self._animation.stop()
        self._animation.setStartValue(self.minimumWidth())
        self._animation.setEndValue(target_width)
        self._animation.start()

        # Update toggle button immediately
        if self._is_expanded:
            self.toggle_btn.setText("◀")
            self.toggle_btn.setToolTip("Collapse Sidebar (Ctrl+B)")
        else:
            self.toggle_btn.setText("▶")
            self.toggle_btn.setToolTip("Expand Sidebar (Ctrl+B)")

        # Start updating content
        self._update_content()

    def _update_content(self) -> None:
        """Update sidebar content based on expanded state."""
        # Update title visibility
        self.title_label.setVisible(self._is_expanded)

        # Update nav buttons
        for btn in self._nav_buttons.values():
            btn.set_expanded(self._is_expanded)

        # Update action buttons
        for btn in self._action_buttons:
            btn.set_expanded(self._is_expanded)

        # Update version label visibility
        self.version_label.setVisible(self._is_expanded)

    def get_nav_button(self, key: str) -> NavButton | None:
        """Get a navigation button by key."""
        return self._nav_buttons.get(key)


class Win11MainWindow(HelpActionsMixin, QMainWindow):
    """Windows 11 Task Manager-style main window with collapsible sidebar navigation."""

    def __init__(self) -> None:
        super().__init__()
        self.setObjectName("Root")
        self.setWindowTitle("PlayStation Studio")
        self.resize(1300, 850)
        self.setMinimumSize(1000, 700)

        # Apply Windows 11 theme
        app = QApplication.instance()
        if app:
            app.setStyleSheet(win11_stylesheet())

        # Build UI
        self._build_ui()
        self._build_menu()

        # Select first item
        self._on_nav_click("ps4")

    def _build_ui(self) -> None:
        """Build the main UI layout."""
        central = QWidget()
        central.setObjectName("Root")
        self.setCentralWidget(central)

        main_layout = QHBoxLayout(central)
        main_layout.setContentsMargins(0, 0, 0, 0)
        main_layout.setSpacing(0)

        # Build sidebar
        self.sidebar = CollapsibleSidebar()
        main_layout.addWidget(self.sidebar)

        # Add navigation buttons
        for key, icon_emoji, label, _status in NAV_ITEMS:
            self.sidebar.add_nav_button(key, icon_emoji, label, self._on_nav_click)

        # Add action buttons
        for key, icon_emoji, label, callback_suffix in BOTTOM_ACTIONS:
            callback = getattr(self, callback_suffix, None)
            if callback:
                self.sidebar.add_action_button(icon_emoji, label, callback)

        # Build content area
        content = self._build_content()
        main_layout.addWidget(content, stretch=1)

    def _build_content(self) -> QWidget:
        """Build the main content area with stacked widgets."""
        content = QWidget()
        content.setObjectName("Content")

        layout = QVBoxLayout(content)
        layout.setContentsMargins(20, 20, 20, 20)
        layout.setSpacing(0)

        # Use QStackedWidget for page switching
        self._stack = QStackedWidget()

        # Create all tab pages
        self.ps4_tab = Ps4LibraryTab()
        self._stack.addWidget(self.ps4_tab)

        self.exploit_tab = ExploitSearchTab()
        self._stack.addWidget(self.exploit_tab)

        self.renamer_tab = PkgRenamerTab()
        self._stack.addWidget(self.renamer_tab)

        self.ps5_tab = Ps5CompressTab()
        self._stack.addWidget(self.ps5_tab)

        self.payload_tab = PayloadSenderTab()
        self._stack.addWidget(self.payload_tab)

        self.ftp_tab = FtpClientTab()
        self._stack.addWidget(self.ftp_tab)

        # Map keys to indices
        self._page_index = {
            "ps4": 0,
            "exploit": 1,
            "renamer": 2,
            "ps5": 3,
            "payload": 4,
            "ftp": 5,
        }

        layout.addWidget(self._stack, stretch=1)

        # Status bar
        self.statusBar().setObjectName("AppStatus")
        self.statusBar().showMessage("Ready")

        return content

    def _on_nav_click(self, key: str) -> None:
        """Handle navigation button click."""
        # Update button states
        self.sidebar.set_active(key)

        # Switch to selected page
        if key in self._page_index:
            self._stack.setCurrentIndex(self._page_index[key])

        # Update status bar
        for nav_key, _, _, status in NAV_ITEMS:
            if nav_key == key:
                self.statusBar().showMessage(status)
                break

    def _build_menu(self) -> None:
        """Build the menu bar with keyboard shortcuts."""
        bar = self.menuBar()

        # File menu
        file_menu = bar.addMenu("&File")

        act_data = QAction("Open Data Folder", self)
        act_data.triggered.connect(self._open_data_folder)
        file_menu.addAction(act_data)

        file_menu.addSeparator()

        act_quit = QAction("Quit", self)
        act_quit.setShortcut(QKeySequence.StandardKey.Quit)
        act_quit.setMenuRole(QAction.MenuRole.QuitRole)
        act_quit.triggered.connect(self.close)
        file_menu.addAction(act_quit)

        # View menu
        view_menu = bar.addMenu("&View")

        act_toggle_sidebar = QAction("Toggle Sidebar", self)
        act_toggle_sidebar.setShortcut(QKeySequence("Ctrl+B"))
        act_toggle_sidebar.triggered.connect(self.sidebar.toggle)
        view_menu.addAction(act_toggle_sidebar)

        view_menu.addSeparator()

        # Navigation shortcuts
        self._view_group = QActionGroup(self)
        self._view_group.setExclusive(True)
        self._view_actions: list[QAction] = []

        for i, (key, _, label, _) in enumerate(NAV_ITEMS):
            act = QAction(label, self)
            act.setCheckable(True)
            act.setShortcut(QKeySequence(f"Ctrl+{i + 1}"))
            act.triggered.connect(lambda checked=False, k=key: self._on_nav_click(k))
            self._view_group.addAction(act)
            view_menu.addAction(act)
            self._view_actions.append(act)

        self._view_actions[0].setChecked(True)

        # Help menu
        help_menu = bar.addMenu("&Help")

        act_docs = QAction("Documentation", self)
        act_docs.setShortcut(QKeySequence.StandardKey.HelpContents)
        act_docs.triggered.connect(self._show_docs)
        help_menu.addAction(act_docs)

        act_update = QAction("Check for Updates…", self)
        act_update.setMenuRole(QAction.MenuRole.NoRole)
        act_update.triggered.connect(self._check_updates)
        help_menu.addAction(act_update)

        act_about = QAction("About PlayStation Studio", self)
        act_about.setMenuRole(QAction.MenuRole.AboutRole)
        act_about.triggered.connect(self._show_about)
        help_menu.addAction(act_about)

    def closeEvent(self, event) -> None:
        """Clean up on close."""
        self.ps4_tab.shutdown()
        self.exploit_tab.shutdown()
        self.renamer_tab.shutdown()
        self.ps5_tab.shutdown()
        self.ftp_tab.shutdown()
        super().closeEvent(event)
