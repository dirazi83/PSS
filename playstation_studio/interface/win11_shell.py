"""Top-navigation shell (Office-ribbon style).

The section tabs sit in a horizontal bar across the top. Selecting a tab
switches the page and *auto-hides* the bar (like an Office ribbon collapsing
after a command), leaving a small arrow to bring it back.
"""

from __future__ import annotations

from PySide6.QtCore import QSize, Qt
from PySide6.QtGui import QAction, QActionGroup, QKeySequence
from PySide6.QtWidgets import (
    QApplication,
    QFrame,
    QHBoxLayout,
    QLabel,
    QMainWindow,
    QPushButton,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from ..ftp_client.ftp_tab import FtpClientTab
from ..payload_sender.sender_tab import PayloadSenderTab
from ..ps4_manager.dns_spoof_tab import DnsSpoofTab
from ..ps4_manager.exploit_search_tab import ExploitSearchTab
from ..ps4_manager.library_tab import Ps4LibraryTab
from ..ps4_manager.pkg_renamer_tab import PkgRenamerTab
from ..ps5_compressor.compressor_tab import Ps5CompressTab
from ..shared.icons import themed_icon
from ..shared.win11_theme import Win11Palette, win11_stylesheet
from .help_actions import HelpActionsMixin

# Navigation items: (key, icon_name, label, status_text). icon_name refers to a
# vector icon in shared.icons (never a font glyph — see that module for why).
NAV_ITEMS = [
    ("ps4", "package", "PKG Manager", "Manage PS4 packages"),
    ("exploit", "globe", "Exploit Host", "Host PS4 exploits locally"),
    ("renamer", "pencil", "PKG Renamer", "Rename PS4 PKG files"),
    ("ps5", "server", "PS5 Compressor", "Compress PS5 images"),
    ("payload", "rocket", "Payloads", "Send payloads to console"),
    ("ftp", "folder", "FTP Client", "Connect via FTP"),
    ("dns", "shield", "DNS Spoofer", "Local DNS records + PS5 WebKit Autoloader"),
]


class NavButton(QPushButton):
    """A horizontal top-nav tab button (small vector icon + label)."""

    def __init__(self, icon_name: str, text: str, parent: QWidget | None = None):
        super().__init__(f"  {text}", parent)
        self.setObjectName("TopNavTab")
        self._icon_name = icon_name
        self.setIcon(themed_icon(icon_name, Win11Palette.text_dim, 16))
        self.setIconSize(QSize(16, 16))
        self.setCheckable(True)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self._key = ""

    def set_icon_color(self, color: str) -> None:
        self.setIcon(themed_icon(self._icon_name, color, 16))

    def set_key(self, key: str) -> None:
        self._key = key

    def get_key(self) -> str:
        return self._key

    def set_selected(self, selected: bool) -> None:
        self.setChecked(selected)
        self.setProperty("checked", selected)
        self.set_icon_color(Win11Palette.text if selected else Win11Palette.text_dim)
        self.style().unpolish(self)
        self.style().polish(self)


class TopNavBar(QFrame):
    """Horizontal nav bar that collapses to just its toggle arrow."""

    def __init__(self, parent: QWidget | None = None):
        super().__init__(parent)
        self.setObjectName("TopNav")
        self.setStyleSheet("#TopNav { background: #1b1b1f; border-bottom: 1px solid #2a2a30; }")
        self._expanded = True
        self._nav_buttons: dict[str, NavButton] = {}

        lay = QHBoxLayout(self)
        lay.setContentsMargins(12, 6, 8, 6)
        lay.setSpacing(6)

        self.brand = QLabel("PlayStation Studio")
        self.brand.setObjectName("SidebarTitle")
        lay.addWidget(self.brand)
        lay.addSpacing(14)

        # the tabs (hidden when collapsed)
        self.nav_container = QWidget()
        self.nav_layout = QHBoxLayout(self.nav_container)
        self.nav_layout.setContentsMargins(0, 0, 0, 0)
        self.nav_layout.setSpacing(4)
        lay.addWidget(self.nav_container)

        # the current section name (shown only when collapsed)
        self.current_label = QLabel("")
        self.current_label.setObjectName("SidebarTitle")
        self.current_label.setVisible(False)
        lay.addWidget(self.current_label)

        lay.addStretch(1)

        # small chevron to hide/show the bar (vector icon, never a font glyph)
        self.toggle_btn = QPushButton()
        self.toggle_btn.setObjectName("SidebarToggleBtn")
        self.toggle_btn.setFixedSize(30, 28)
        self.toggle_btn.setIcon(themed_icon("chevron_up", Win11Palette.text_dim, 16))
        self.toggle_btn.setIconSize(QSize(16, 16))
        self.toggle_btn.setCursor(Qt.CursorShape.PointingHandCursor)
        self.toggle_btn.setToolTip("Hide the menu (Ctrl+B)")
        self.toggle_btn.clicked.connect(self.toggle)
        lay.addWidget(self.toggle_btn)

    def add_nav_button(self, key: str, icon_name: str, label: str, callback) -> NavButton:
        btn = NavButton(icon_name, label)
        btn.set_key(key)
        btn.clicked.connect(lambda checked=False, k=key: callback(k))
        self.nav_layout.addWidget(btn)
        self._nav_buttons[key] = btn
        return btn

    def set_active(self, key: str) -> None:
        for nav_key, btn in self._nav_buttons.items():
            btn.set_selected(nav_key == key)
        for nk, _ic, lb, _ in NAV_ITEMS:
            if nk == key:
                self.current_label.setText(lb)
                break

    def collapse(self) -> None:
        self._expanded = False
        self.nav_container.setVisible(False)
        self.current_label.setVisible(True)
        self.toggle_btn.setIcon(themed_icon("chevron_down", Win11Palette.text_dim, 16))
        self.toggle_btn.setToolTip("Show the menu (Ctrl+B)")

    def expand(self) -> None:
        self._expanded = True
        self.nav_container.setVisible(True)
        self.current_label.setVisible(False)
        self.toggle_btn.setIcon(themed_icon("chevron_up", Win11Palette.text_dim, 16))
        self.toggle_btn.setToolTip("Hide the menu (Ctrl+B)")

    def toggle(self) -> None:
        self.expand() if not self._expanded else self.collapse()


class Win11MainWindow(HelpActionsMixin, QMainWindow):
    """Main window with an Office-style top nav that auto-hides on selection."""

    def __init__(self) -> None:
        super().__init__()
        self.setObjectName("Root")
        self.setWindowTitle("PlayStation Studio")
        self.resize(1300, 850)
        self.setMinimumSize(1000, 700)

        app = QApplication.instance()
        if app:
            app.setStyleSheet(win11_stylesheet())

        self._build_ui()
        self._build_menu()

        # start on the first page with the bar shown (don't auto-hide at launch)
        self._on_nav_click("ps4", auto_hide=False)

    def _build_ui(self) -> None:
        central = QWidget()
        central.setObjectName("Root")
        self.setCentralWidget(central)

        root = QVBoxLayout(central)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(0)

        # top nav bar
        self.topnav = TopNavBar()
        for key, icon_emoji, label, _status in NAV_ITEMS:
            self.topnav.add_nav_button(key, icon_emoji, label, self._on_nav_click)
        root.addWidget(self.topnav)

        # content
        content = QWidget()
        content.setObjectName("Content")
        clay = QVBoxLayout(content)
        clay.setContentsMargins(20, 16, 20, 20)
        clay.setSpacing(0)

        self._stack = QStackedWidget()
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
        self.dns_tab = DnsSpoofTab()
        self._stack.addWidget(self.dns_tab)
        self._page_index = {
            "ps4": 0,
            "exploit": 1,
            "renamer": 2,
            "ps5": 3,
            "payload": 4,
            "ftp": 5,
            "dns": 6,
        }
        clay.addWidget(self._stack, stretch=1)
        root.addWidget(content, stretch=1)

        self.statusBar().setObjectName("AppStatus")
        self.statusBar().showMessage("Ready")

    def _on_nav_click(self, key: str, auto_hide: bool = True) -> None:
        self.topnav.set_active(key)
        if key in self._page_index:
            self._stack.setCurrentIndex(self._page_index[key])
        for nav_key, _, _, status in NAV_ITEMS:
            if nav_key == key:
                self.statusBar().showMessage(status)
                break
        # Office-ribbon behaviour: auto-hide the bar after picking a section.
        if auto_hide:
            self.topnav.collapse()

    def _build_menu(self) -> None:
        bar = self.menuBar()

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

        view_menu = bar.addMenu("&View")
        act_toggle = QAction("Show / Hide Menu Bar", self)
        act_toggle.setShortcut(QKeySequence("Ctrl+B"))
        act_toggle.triggered.connect(self.topnav.toggle)
        view_menu.addAction(act_toggle)
        view_menu.addSeparator()

        self._view_group = QActionGroup(self)
        self._view_group.setExclusive(True)
        self._view_actions: list[QAction] = []
        for i, (key, _, label, _s) in enumerate(NAV_ITEMS):
            act = QAction(label, self)
            act.setCheckable(True)
            act.setShortcut(QKeySequence(f"Ctrl+{i + 1}"))
            act.triggered.connect(lambda checked=False, k=key: self._on_nav_click(k))
            self._view_group.addAction(act)
            view_menu.addAction(act)
            self._view_actions.append(act)
        self._view_actions[0].setChecked(True)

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
        self.ps4_tab.shutdown()
        self.exploit_tab.shutdown()
        self.renamer_tab.shutdown()
        self.ps5_tab.shutdown()
        self.ftp_tab.shutdown()
        self.dns_tab.shutdown()
        super().closeEvent(event)
