"""DNS Spoofer tab — Pi-hole-style local DNS records + the PS5 WebKit Autoloader.

Both features need a privileged port (UDP 53 and/or TCP 443), so neither runs
inside this (unprivileged) app process. Each starts in the background via the
OS's own admin prompt (macOS password/Touch ID, Windows UAC, Linux polkit) —
no terminal window, and the app never sees that password. Start/Stop and
status live right here; output goes to a log file (Open Log) since there is
no terminal to watch it in.

Starting Local DNS also starts the Exploit Host file server (unprivileged,
in-process, port 8080) against the self-host content, so a spoofed domain
actually resolves to something once the console browses to it — one button
instead of juggling two tabs.
"""

from __future__ import annotations

import socket
from pathlib import Path

from PySide6.QtCore import Qt, QUrl
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (
    QAbstractItemView,
    QComboBox,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from ..shared.config import config
from ..shared.icons import themed_icon
from ..shared.paths import HOST_DIR
from ..shared.win11_theme import Win11Palette
from .host_hub import (
    AUTOLOADER_DEFAULT_TARGET,
    AUTOLOADER_PINNED_VERSION,
    ElevatedProcess,
    bundled_autoloader,
    bundled_selfhost,
    launch_autoloader,
    launch_local_dns,
)
from .remote_install import ExploitHost

# Unprivileged port for the auto-started Exploit Host server — avoids asking
# for a second elevation prompt on top of the DNS one (port 80 needs root).
EXPLOIT_HOST_PORT = 8080

CFG = "dns_spoof"

# Blackhole IP for the block-list preset — nothing answers there, so matching
# devices get "unreachable" instead of a working connection.
BLOCK_IP = "0.0.0.0"

# PlayStation telemetry/update hosts (Pi-hole "local DNS records" preset).
# Blocking these keeps a console from phoning home without touching the
# domain used to serve the exploit itself.
PLAYSTATION_TELEMETRY_DOMAINS = [
    "playstation.com",
    "playstation.net",
    "post.net.playstation.net",
    "get.net.playstation.net",
    "fus01.ps4.update.playstation.net",
    "feu01.ps4.update.playstation.net",
    "deu01.ps4.update.playstation.net",
    "ps4updptl.eu.np.community.playstation.net",
    "tmdb.np.dl.playstation.net",
    "themis.dl.playstation.net",
    "sf.api.np.km.playstation.net",
    "asm.np.community.playstation.net",
    "t-prof.np.community.playstation.net",
    "ps4.updptl.sp-int.community.playstation.net",
    "ps4updptl.jp.sp-int.community.playstation.net",
    "ps4-eb.ww.np.dl.playstation.net",
    "smetrics.aem.playstation.com",
    "aem.playstation.com.ssl.d1.sc.omtrdc.net",
    "telemetry-console.api.playstation.com",
    "ps5.np.playstation.net",
]


class DnsSpoofTab(QWidget):
    """Local DNS record spoofing + PS5 WebKit Autoloader launcher."""

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("DnsSpoofTab")
        self._dns_proc: ElevatedProcess | None = None
        self._al_proc: ElevatedProcess | None = None
        self._exploit_server: ExploitHost | None = None
        self._dns_log = HOST_DIR / "dns" / "dns.log"
        self._al_log = bundled_autoloader().parent / "autoloader.log"
        self._build_ui()
        self._load_records()

    # =============================================================== UI
    def _build_ui(self) -> None:
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(14)

        panel = QFrame()
        panel.setObjectName("Card")
        card = QVBoxLayout(panel)
        card.setContentsMargins(18, 18, 18, 18)
        card.setSpacing(14)

        # --- Local DNS records (Pi-hole style) ---
        title = QLabel("Local DNS Records")
        title.setObjectName("SectionTitle")
        card.addWidget(title)

        subtitle = QLabel("Domain → IP overrides. Point a device's DNS setting at this PC to use them.")
        subtitle.setStyleSheet(f"color: {Win11Palette.text_dim}; font-size: 12px;")
        subtitle.setWordWrap(True)
        card.addWidget(subtitle)

        self.table = QTableWidget(0, 3)
        self.table.setHorizontalHeaderLabels(["On", "Domain", "IP"])
        self.table.horizontalHeader().setSectionResizeMode(0, QHeaderView.ResizeMode.ResizeToContents)
        self.table.horizontalHeader().setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        self.table.horizontalHeader().setSectionResizeMode(2, QHeaderView.ResizeMode.Interactive)
        self.table.setColumnWidth(2, 150)
        self.table.verticalHeader().setVisible(False)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setMaximumHeight(160)
        self.table.itemChanged.connect(lambda _item: self._save_records())
        card.addWidget(self.table)

        row_btns = QHBoxLayout()
        row_btns.setSpacing(8)
        add_row_btn = QPushButton("  Add Row")
        add_row_btn.setIcon(themed_icon("plus", Win11Palette.text, 16))
        add_row_btn.clicked.connect(self._on_add_row)
        row_btns.addWidget(add_row_btn)
        remove_row_btn = QPushButton("  Remove Selected")
        remove_row_btn.setIcon(themed_icon("trash", Win11Palette.text, 16))
        remove_row_btn.clicked.connect(self._on_remove_selected)
        row_btns.addWidget(remove_row_btn)
        block_btn = QPushButton("  Add PlayStation Telemetry Block List")
        block_btn.setIcon(themed_icon("shield", Win11Palette.text, 16))
        block_btn.setToolTip(
            f"Adds {len(PLAYSTATION_TELEMETRY_DOMAINS)} known telemetry/update hosts, mapped to {BLOCK_IP} (blocked)."
        )
        block_btn.clicked.connect(self._on_add_blocklist)
        row_btns.addWidget(block_btn)
        row_btns.addStretch(1)
        card.addLayout(row_btns)

        opts_row = QHBoxLayout()
        opts_row.setSpacing(8)
        opts_row.addWidget(QLabel("Upstream (optional):"))
        self.upstream_input = QLineEdit()
        self.upstream_input.setPlaceholderText("blank = block everything else (NXDOMAIN)")
        opts_row.addWidget(self.upstream_input, stretch=1)
        opts_row.addWidget(QLabel("Port:"))
        self.dns_port_input = QComboBox()
        self.dns_port_input.addItems(["53", "5300"])
        self.dns_port_input.setEditable(True)
        self.dns_port_input.setMaximumWidth(80)
        opts_row.addWidget(self.dns_port_input)
        card.addLayout(opts_row)

        dns_ctrl_row = QHBoxLayout()
        dns_ctrl_row.setSpacing(8)
        self.start_dns_btn = QPushButton("  Start Local DNS")
        self.start_dns_btn.setObjectName("Primary")
        self.start_dns_btn.setIcon(themed_icon("shield", "#ffffff", 16))
        self.start_dns_btn.clicked.connect(self._toggle_local_dns)
        dns_ctrl_row.addWidget(self.start_dns_btn)
        dns_log_btn = QPushButton("  Open Log")
        dns_log_btn.setIcon(themed_icon("file", Win11Palette.text, 16))
        dns_log_btn.clicked.connect(lambda: self._open_log(self._dns_log))
        dns_ctrl_row.addWidget(dns_log_btn)
        dns_ctrl_row.addStretch(1)
        card.addLayout(dns_ctrl_row)

        self.dns_status = QLabel("●  Stopped")
        self.dns_status.setStyleSheet(f"color: {Win11Palette.text_faint}; font-size: 13px;")
        card.addWidget(self.dns_status)

        # --- PS5 WebKit Autoloader ---
        al_title = QLabel("PS5 WebKit Autoloader")
        al_title.setObjectName("SectionTitle")
        card.addWidget(al_title)

        self.al_status = QLabel()
        self.al_status.setStyleSheet(f"color: {Win11Palette.text_dim}; font-size: 13px;")
        card.addWidget(self.al_status)

        al_target_row = QHBoxLayout()
        al_target_row.setSpacing(8)
        al_target_row.addWidget(QLabel("Target domain:"))
        self.target_input = QLineEdit(AUTOLOADER_DEFAULT_TARGET)
        al_target_row.addWidget(self.target_input, stretch=1)
        al_target_row.addWidget(QLabel("HTTP test port:"))
        self.http_port_input = QLineEdit()
        self.http_port_input.setPlaceholderText("optional")
        self.http_port_input.setMaximumWidth(90)
        al_target_row.addWidget(self.http_port_input)
        card.addLayout(al_target_row)

        al_row = QHBoxLayout()
        al_row.setSpacing(8)
        self.run_al_btn = QPushButton("  Run Autoloader")
        self.run_al_btn.setIcon(themed_icon("play", Win11Palette.text, 16))
        self.run_al_btn.clicked.connect(self._toggle_autoloader)
        al_row.addWidget(self.run_al_btn)
        al_log_btn = QPushButton("  Open Log")
        al_log_btn.setIcon(themed_icon("file", Win11Palette.text, 16))
        al_log_btn.clicked.connect(lambda: self._open_log(self._al_log))
        al_row.addWidget(al_log_btn)
        self.al_folder_btn = QPushButton("  Open Folder")
        self.al_folder_btn.setIcon(themed_icon("folder", Win11Palette.text, 16))
        self.al_folder_btn.clicked.connect(self._open_autoloader_folder)
        al_row.addWidget(self.al_folder_btn)
        al_row.addStretch(1)
        card.addLayout(al_row)

        note = QLabel("Only run one of the two above at a time — both need port 53 for DNS.")
        note.setStyleSheet(f"color: {Win11Palette.text_faint}; font-size: 11px;")
        card.addWidget(note)

        self.log = QPlainTextEdit()
        self.log.setObjectName("Log")
        self.log.setReadOnly(True)
        self.log.setMaximumBlockCount(300)
        card.addWidget(self.log, stretch=1)

        layout.addWidget(panel, stretch=1)
        self._refresh_autoloader_status()

    # =============================================================== helpers
    def _log(self, msg: str) -> None:
        self.log.appendPlainText(msg)

    def _lan_ip(self) -> str:
        """Best-effort primary LAN IP, for seeding a sensible default record."""
        try:
            s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            s.connect(("8.8.8.8", 80))
            ip = s.getsockname()[0]
            s.close()
            return ip
        except OSError:
            return "127.0.0.1"

    def _open_log(self, path: Path) -> None:
        if not path.exists():
            QMessageBox.information(self, "Log", "No log yet — start it first.")
            return
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(path)))

    def _refresh_autoloader_status(self) -> None:
        src = bundled_autoloader()
        if src.exists():
            size_mb = src.stat().st_size / 1_048_576
            self.al_status.setText(f"Bundled {AUTOLOADER_PINNED_VERSION} ({size_mb:.1f} MB)")
        else:
            self.al_status.setText("Autoloader script not found in this build.")
            self.run_al_btn.setEnabled(False)

    # ============================================================ records
    def _load_records(self) -> None:
        records = config.get(CFG, "records", None)
        if not records:
            records = [{"domain": AUTOLOADER_DEFAULT_TARGET, "ip": self._lan_ip(), "enabled": True}]
        self.table.blockSignals(True)
        self.table.setRowCount(0)
        for r in records:
            self._add_row(r.get("domain", ""), r.get("ip", ""), r.get("enabled", True))
        self.table.blockSignals(False)

    def _add_row(self, domain: str = "", ip: str = "", enabled: bool = True) -> None:
        row = self.table.rowCount()
        self.table.insertRow(row)
        chk = QTableWidgetItem()
        chk.setFlags(Qt.ItemFlag.ItemIsUserCheckable | Qt.ItemFlag.ItemIsEnabled | Qt.ItemFlag.ItemIsSelectable)
        chk.setCheckState(Qt.CheckState.Checked if enabled else Qt.CheckState.Unchecked)
        self.table.setItem(row, 0, chk)
        self.table.setItem(row, 1, QTableWidgetItem(domain))
        self.table.setItem(row, 2, QTableWidgetItem(ip))

    def _on_add_row(self) -> None:
        self._add_row("", self._lan_ip(), True)
        self._save_records()

    def _on_add_blocklist(self) -> None:
        existing = {r.get("domain", "").lower() for r in self._collect_records()}
        self.table.blockSignals(True)
        added = 0
        for domain in PLAYSTATION_TELEMETRY_DOMAINS:
            if domain.lower() not in existing:
                self._add_row(domain, BLOCK_IP, True)
                added += 1
        self.table.blockSignals(False)
        self._save_records()
        self._log(f"Added {added} block-list domain(s) -> {BLOCK_IP}.")

    def _on_remove_selected(self) -> None:
        rows = sorted({i.row() for i in self.table.selectedIndexes()}, reverse=True)
        for r in rows:
            self.table.removeRow(r)
        self._save_records()

    def _collect_records(self) -> list[dict]:
        out: list[dict] = []
        for row in range(self.table.rowCount()):
            chk = self.table.item(row, 0)
            domain_item = self.table.item(row, 1)
            ip_item = self.table.item(row, 2)
            domain = (domain_item.text() if domain_item else "").strip()
            ip = (ip_item.text() if ip_item else "").strip()
            enabled = chk.checkState() == Qt.CheckState.Checked if chk else True
            if domain and ip:
                out.append({"domain": domain, "ip": ip, "enabled": enabled})
        return out

    def _save_records(self) -> None:
        config.set(CFG, "records", self._collect_records())

    # ============================================================ local DNS
    def _toggle_local_dns(self) -> None:
        if self._dns_proc is not None:
            self._stop_local_dns()
        else:
            self._start_local_dns()

    def _start_local_dns(self) -> None:
        records = self._collect_records()
        if not records:
            QMessageBox.warning(self, "Local DNS", "Add at least one domain -> IP row first.")
            return
        self._save_records()
        try:
            port = int(self.dns_port_input.currentText())
        except ValueError:
            QMessageBox.warning(self, "Port", "Invalid port number.")
            return
        upstream = self.upstream_input.text().strip() or None
        ok, msg, proc = launch_local_dns(records, HOST_DIR / "dns", port=port, upstream=upstream)
        self._log(msg)
        if not ok:
            QMessageBox.warning(self, "Local DNS", msg)
            return
        self._dns_proc = proc
        self.start_dns_btn.setText("  Stop Local DNS")
        self.start_dns_btn.setIcon(themed_icon("stop", "#ffffff", 16))
        self.dns_status.setText("●  Running")
        self.dns_status.setStyleSheet(f"color: {Win11Palette.success}; font-size: 13px;")
        self.run_al_btn.setEnabled(False)
        self._start_exploit_host()

    def _stop_local_dns(self) -> None:
        if self._dns_proc:
            self._dns_proc.stop()
            self._dns_proc = None
        self.start_dns_btn.setText("  Start Local DNS")
        self.start_dns_btn.setIcon(themed_icon("shield", "#ffffff", 16))
        self.dns_status.setText("●  Stopped")
        self.dns_status.setStyleSheet(f"color: {Win11Palette.text_faint}; font-size: 13px;")
        self.run_al_btn.setEnabled(self._al_proc is None)
        self._stop_exploit_host()
        self._log("Local DNS stopped.")

    def _selfhost_dir(self) -> Path | None:
        """Whatever self-host content is available — an installed/rebuilt
        copy first, else the bundled one shipped with the app.
        """
        installed = HOST_DIR / "selfhost" / "site"
        if (installed / "index.html").exists():
            return installed
        bundled = bundled_selfhost()
        if (bundled / "index.html").exists():
            return bundled
        return None

    def _start_exploit_host(self) -> None:
        if self._exploit_server is not None:
            return
        folder = self._selfhost_dir()
        if folder is None:
            self._log("No self-host content found — Exploit Host not started.")
            return
        self._exploit_server = ExploitHost(str(folder), EXPLOIT_HOST_PORT)
        self._exploit_server.started_ok.connect(
            lambda port: self._log(f"Exploit Host running — browse to http://<this PC's IP>:{port}/")
        )
        self._exploit_server.failed.connect(lambda err: self._log(f"Exploit Host failed to start: {err}"))
        self._exploit_server.start()

    def _stop_exploit_host(self) -> None:
        if self._exploit_server:
            self._exploit_server.stop()
            self._exploit_server = None

    # ============================================================ autoloader
    def _toggle_autoloader(self) -> None:
        if self._al_proc is not None:
            self._stop_autoloader()
        else:
            self._run_autoloader()

    def _run_autoloader(self) -> None:
        target = self.target_input.text().strip() or AUTOLOADER_DEFAULT_TARGET
        http_text = self.http_port_input.text().strip()
        http_port = int(http_text) if http_text.isdigit() else None
        ok, msg, proc = launch_autoloader(bundled_autoloader(), target=target, http_port=http_port)
        self._log(msg)
        if not ok:
            QMessageBox.warning(self, "Autoloader", msg)
            return
        self._al_proc = proc
        self.run_al_btn.setText("  Stop Autoloader")
        self.run_al_btn.setIcon(themed_icon("stop", Win11Palette.text, 16))
        self.start_dns_btn.setEnabled(False)

    def _stop_autoloader(self) -> None:
        if self._al_proc:
            self._al_proc.stop()
            self._al_proc = None
        self.run_al_btn.setText("  Run Autoloader")
        self.run_al_btn.setIcon(themed_icon("play", Win11Palette.text, 16))
        self.start_dns_btn.setEnabled(self._dns_proc is None)
        self._log("Autoloader stopped.")

    def _open_autoloader_folder(self) -> None:
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(bundled_autoloader().parent)))

    def shutdown(self) -> None:
        """Stop anything still running so closing the app can't leave a
        privileged DNS/HTTPS spoofer (or the paired file server) running
        invisibly in the background.
        """
        if self._dns_proc:
            self._dns_proc.stop()
            self._dns_proc = None
        if self._al_proc:
            self._al_proc.stop()
            self._al_proc = None
        self._stop_exploit_host()
