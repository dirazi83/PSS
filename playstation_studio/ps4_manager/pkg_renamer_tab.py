"""PKG Renamer Tab - Modern UI for renaming PS4 PKG files.

Features:
- Professional two-panel layout
- Drag and drop PKG files or folders
- Template-based renaming with live preview
- Export rename list to Excel/CSV
- Validation before applying changes
"""

from __future__ import annotations

import csv
import os
from pathlib import Path

from PySide6.QtCore import QThread, Signal, Qt
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QMessageBox,
    QProgressBar,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
    QSplitter,
    QComboBox,
    QGroupBox,
)

from ..shared.win11_theme import Win11Palette
from .pkg_parser import get_pkg_info, iter_pkg_files
from .rename import render_name, TOKENS


class PreviewThread(QThread):
    """Thread to scan PKG files and generate previews."""

    progress = Signal(int, int)
    finished = Signal(list)
    error = Signal(str)

    def __init__(self, root: str, template: str, no_spaces: bool = False, parent=None):
        super().__init__(parent)
        self.root = root
        self.template = template
        self.no_spaces = no_spaces
        self._cancel = False

    def run(self):
        try:
            results = []
            pkg_files = list(iter_pkg_files(self.root))
            total = len(pkg_files)

            if total == 0:
                self.error.emit("No PKG files found in the selected folder")
                return

            for i, pkg_path in enumerate(pkg_files):
                if self._cancel:
                    break

                self.progress.emit(i + 1, total)

                info = get_pkg_info(pkg_path, load_icon=False)
                if info is None:
                    continue

                old_name = os.path.basename(pkg_path)
                new_stem = render_name(self.template, info, no_spaces=self.no_spaces)
                new_name = f"{new_stem}.pkg" if new_stem else old_name

                results.append({
                    "path": pkg_path,
                    "old_name": old_name,
                    "new_name": new_name,
                    "title": info.title,
                    "title_id": info.title_id,
                    "size": info.size,
                    "category": info.category_label,
                    "version": info.ver,
                    "changed": old_name != new_name and new_stem,
                })

            self.finished.emit(results)
        except Exception as e:
            self.error.emit(str(e))

    def cancel(self):
        self._cancel = True


class RenameThread(QThread):
    """Thread to perform batch rename."""

    progress = Signal(int, int)
    log = Signal(str)
    finished = Signal(int)

    def __init__(self, rename_list: list, parent=None):
        super().__init__(parent)
        self.rename_list = rename_list
        self._cancel = False

    def run(self):
        count = 0
        total = len(self.rename_list)

        for i, item in enumerate(self.rename_list):
            if self._cancel:
                break

            self.progress.emit(i + 1, total)

            old_path = item["path"]
            new_path = os.path.join(os.path.dirname(old_path), item["new_name"])

            try:
                os.rename(old_path, new_path)
                count += 1
                self.log.emit(f"✓ {item['old_name']} → {item['new_name']}")
            except OSError as e:
                self.log.emit(f"✗ {item['old_name']}: {e}")

        self.finished.emit(count)

    def cancel(self):
        self._cancel = True


class DropZone(QFrame):
    """Drag and drop zone for files/folders."""

    dropped = Signal(list)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setObjectName("DropZone")
        self.setAcceptDrops(True)
        self.setMinimumHeight(100)
        self.setMaximumHeight(120)

        layout = QVBoxLayout(self)
        layout.setAlignment(Qt.AlignmentFlag.AlignCenter)

        icon_label = QLabel("📁")
        icon_label.setStyleSheet("font-size: 32px;")
        icon_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        layout.addWidget(icon_label)

        self.title_label = QLabel("Drop PKG files or folder here")
        self.title_label.setObjectName("DropHead")
        self.title_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        layout.addWidget(self.title_label)

        self.subtitle_label = QLabel("or click Browse to select")
        self.subtitle_label.setObjectName("DropSub")
        self.subtitle_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        layout.addWidget(self.subtitle_label)

    def dragEnterEvent(self, event):
        if event.mimeData().hasUrls():
            event.acceptProposedAction()
            self.setProperty("active", True)
            self.style().unpolish(self)
            self.style().polish(self)

    def dragLeaveEvent(self, event):
        self.setProperty("active", False)
        self.style().unpolish(self)
        self.style().polish(self)

    def dropEvent(self, event):
        self.setProperty("active", False)
        self.style().unpolish(self)
        self.style().polish(self)

        paths = [url.toLocalFile() for url in event.mimeData().urls()]
        if paths:
            self.dropped.emit(paths)


class PkgRenamerTab(QWidget):
    """Modern PKG renaming interface with professional layout."""

    def __init__(self, parent: QWidget | None = None):
        super().__init__(parent)
        self.setObjectName("PkgRenamerTab")
        self._preview_data: list = []
        self._preview_thread: PreviewThread | None = None
        self._rename_thread: RenameThread | None = None
        self._current_path: str = ""

        self._build_ui()

    def _build_ui(self) -> None:
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(12)

        # Header
        header = QLabel("✏️  PKG Renamer")
        header.setObjectName("Title")
        layout.addWidget(header)

        subtitle = QLabel("Rename PS4 PKG files using metadata templates with preview and export options")
        subtitle.setObjectName("Subtitle")
        layout.addWidget(subtitle)

        # Main content
        content = QHBoxLayout()
        content.setSpacing(16)

        # Left panel - Controls
        left_panel = self._build_controls_panel()
        content.addWidget(left_panel)

        # Right panel - Preview
        right_panel = self._build_preview_panel()
        content.addWidget(right_panel, stretch=1)

        layout.addLayout(content, stretch=1)

        # Progress bar
        self.progress_bar = QProgressBar()
        self.progress_bar.setVisible(False)
        self.progress_bar.setMaximumHeight(4)
        layout.addWidget(self.progress_bar)

    def _build_controls_panel(self) -> QFrame:
        """Build the left control panel."""
        panel = QFrame()
        panel.setObjectName("Card")
        panel.setFixedWidth(320)

        layout = QVBoxLayout(panel)
        layout.setSpacing(12)

        # Drop zone
        self.drop_zone = DropZone()
        self.drop_zone.dropped.connect(self._on_drop)
        layout.addWidget(self.drop_zone)

        # Browse buttons
        browse_layout = QHBoxLayout()
        browse_files_btn = QPushButton("📄 Browse Files")
        browse_files_btn.clicked.connect(self._browse_files)
        browse_layout.addWidget(browse_files_btn)

        browse_folder_btn = QPushButton("📁 Browse Folder")
        browse_folder_btn.clicked.connect(self._browse_folder)
        browse_layout.addWidget(browse_folder_btn)
        layout.addLayout(browse_layout)

        # Selected path
        self.path_label = QLabel("No folder selected")
        self.path_label.setStyleSheet(f"color: {Win11Palette.text_faint}; font-size: 11px;")
        self.path_label.setWordWrap(True)
        layout.addWidget(self.path_label)

        # Template section
        template_group = QGroupBox("Rename Template")
        template_layout = QVBoxLayout(template_group)
        template_layout.setSpacing(8)

        self.template_input = QLineEdit()
        self.template_input.setPlaceholderText("Enter template...")
        self.template_input.setText("[TITLE_ID] - [TITLE]")
        self.template_input.textChanged.connect(self._on_template_change)
        template_layout.addWidget(self.template_input)

        # Presets
        preset_layout = QHBoxLayout()
        preset_layout.addWidget(QLabel("Preset:"))
        self.preset_combo = QComboBox()
        self.preset_combo.addItems([
            "[TITLE_ID] - [TITLE]",
            "[TITLE] ([TITLE_ID])",
            "[TITLE_ID]_[TITLE]_[VER]",
            "[CATEGORY] - [TITLE] - [TITLE_ID]",
            "[TITLE] v[VER]",
        ])
        self.preset_combo.currentTextChanged.connect(self.template_input.setText)
        preset_layout.addWidget(self.preset_combo)
        template_layout.addLayout(preset_layout)

        # Tokens
        tokens_label = QLabel("Tokens:")
        tokens_label.setStyleSheet(f"color: {Win11Palette.text_dim}; font-size: 11px;")
        template_layout.addWidget(tokens_label)

        tokens_layout = QHBoxLayout()
        tokens_layout.setSpacing(4)
        for token in TOKENS:
            btn = QPushButton(token)
            btn.setMaximumHeight(28)
            btn.clicked.connect(lambda checked, t=token: self._insert_token(t))
            tokens_layout.addWidget(btn)
        template_layout.addLayout(tokens_layout)

        # Options
        self.no_spaces_check = QCheckBox("Replace spaces with dashes")
        template_layout.addWidget(self.no_spaces_check)

        layout.addWidget(template_group)

        # Action buttons
        actions_layout = QVBoxLayout()
        actions_layout.setSpacing(8)

        self.preview_btn = QPushButton("🔍  Generate Preview")
        self.preview_btn.setObjectName("Primary")
        self.preview_btn.clicked.connect(self._generate_preview)
        actions_layout.addWidget(self.preview_btn)

        self.rename_btn = QPushButton("✅  Apply Rename")
        self.rename_btn.setEnabled(False)
        self.rename_btn.clicked.connect(self._apply_rename)
        actions_layout.addWidget(self.rename_btn)

        self.export_btn = QPushButton("📊  Export to CSV")
        self.export_btn.setEnabled(False)
        self.export_btn.clicked.connect(self._export_csv)
        actions_layout.addWidget(self.export_btn)

        layout.addLayout(actions_layout)

        # Status
        self.status_label = QLabel("")
        self.status_label.setStyleSheet(f"color: {Win11Palette.text_dim}; font-size: 11px;")
        self.status_label.setWordWrap(True)
        layout.addWidget(self.status_label)

        layout.addStretch()

        return panel

    def _build_preview_panel(self) -> QFrame:
        """Build the right preview panel."""
        panel = QFrame()
        panel.setObjectName("Card")

        layout = QVBoxLayout(panel)
        layout.setSpacing(8)

        # Header with count
        header_layout = QHBoxLayout()
        preview_label = QLabel("Preview")
        preview_label.setObjectName("SectionTitle")
        header_layout.addWidget(preview_label)

        self.count_label = QLabel("0 files")
        self.count_label.setStyleSheet(f"color: {Win11Palette.text_dim};")
        header_layout.addWidget(self.count_label)
        header_layout.addStretch()

        self.changed_label = QLabel("")
        self.changed_label.setStyleSheet(f"color: {Win11Palette.success}; font-weight: 600;")
        header_layout.addWidget(self.changed_label)

        layout.addLayout(header_layout)

        # Preview table
        self.preview_table = QTableWidget()
        self.preview_table.setColumnCount(5)
        self.preview_table.setHorizontalHeaderLabels(["✓", "Original Name", "New Name", "Title ID", "Size"])
        self.preview_table.horizontalHeader().setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        self.preview_table.horizontalHeader().setSectionResizeMode(2, QHeaderView.ResizeMode.Stretch)
        self.preview_table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.preview_table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.preview_table.setAlternatingRowColors(True)
        self.preview_table.setSortingEnabled(True)
        layout.addWidget(self.preview_table)

        return panel

    def _on_drop(self, paths: list) -> None:
        """Handle dropped files/folders."""
        if paths:
            path = paths[0]
            if os.path.isdir(path):
                self._current_path = path
                self.path_label.setText(f"📁 {path}")
            elif os.path.isfile(path) and path.lower().endswith('.pkg'):
                self._current_path = os.path.dirname(path)
                self.path_label.setText(f"📄 {path}")
            self._generate_preview()

    def _browse_files(self) -> None:
        """Browse for PKG files."""
        files, _ = QFileDialog.getOpenFileNames(self, "Select PKG Files", "", "PKG Files (*.pkg)")
        if files:
            self._current_path = os.path.dirname(files[0])
            self.path_label.setText(f"📄 {len(files)} file(s)")
            self._generate_preview()

    def _browse_folder(self) -> None:
        """Browse for folder."""
        folder = QFileDialog.getExistingDirectory(self, "Select Folder with PKG Files")
        if folder:
            self._current_path = folder
            self.path_label.setText(f"📁 {folder}")
            self._generate_preview()

    def _insert_token(self, token: str) -> None:
        """Insert a token at cursor position."""
        cursor = self.template_input.cursorPosition()
        text = self.template_input.text()
        self.template_input.setText(text[:cursor] + token + text[cursor:])
        self.template_input.setCursorPosition(cursor + len(token))

    def _on_template_change(self) -> None:
        """Template changed, enable preview button."""
        self.rename_btn.setEnabled(False)
        self.export_btn.setEnabled(False)
        template = self.template_input.text().strip()
        self.status_label.setText("Template updated - click Generate Preview" if template else "⚠️ Template cannot be empty")

    def _generate_preview(self) -> None:
        """Generate rename preview."""
        if not self._current_path:
            QMessageBox.information(self, "Info", "Please select a folder or PKG files first")
            return

        template = self.template_input.text().strip()
        if not template:
            QMessageBox.warning(self, "Warning", "Template cannot be empty. Please enter a rename template.")
            self.status_label.setText("⚠️ Template cannot be empty")
            return

        no_spaces = self.no_spaces_check.isChecked()

        self.preview_btn.setEnabled(False)
        self.rename_btn.setEnabled(False)
        self.export_btn.setEnabled(False)
        self.progress_bar.setVisible(True)
        self.progress_bar.setRange(0, 0)
        self.status_label.setText("Scanning PKG files...")

        self._preview_thread = PreviewThread(self._current_path, template, no_spaces)
        self._preview_thread.progress.connect(self._on_preview_progress)
        self._preview_thread.finished.connect(self._on_preview_finished)
        self._preview_thread.error.connect(self._on_preview_error)
        self._preview_thread.start()

    def _on_preview_progress(self, current: int, total: int) -> None:
        """Update progress during preview."""
        self.progress_bar.setRange(0, total)
        self.progress_bar.setValue(current)
        self.status_label.setText(f"Scanning: {current}/{total} files...")

    def _on_preview_finished(self, results: list) -> None:
        """Preview finished, populate table."""
        self._preview_data = results
        self.preview_btn.setEnabled(True)
        self.progress_bar.setVisible(False)

        changed_count = sum(1 for r in results if r["changed"])
        self.count_label.setText(f"{len(results)} files")
        self.changed_label.setText(f"{changed_count} will be renamed" if changed_count else "")

        self.preview_table.setRowCount(len(results))

        for row, item in enumerate(results):
            # Checkbox
            check_item = QTableWidgetItem()
            check_item.setCheckState(Qt.CheckState.Checked if item["changed"] else Qt.CheckState.Unchecked)
            check_item.setFlags(check_item.flags() & ~Qt.ItemFlag.ItemIsEditable)
            self.preview_table.setItem(row, 0, check_item)

            # Original name
            old_item = QTableWidgetItem(item["old_name"])
            old_item.setToolTip(item["path"])
            self.preview_table.setItem(row, 1, old_item)

            # New name
            new_item = QTableWidgetItem(item["new_name"])
            if item["changed"]:
                new_item.setForeground(Qt.GlobalColor.white)
            self.preview_table.setItem(row, 2, new_item)

            # Title ID
            self.preview_table.setItem(row, 3, QTableWidgetItem(item["title_id"]))

            # Size
            self.preview_table.setItem(row, 4, QTableWidgetItem(item["size"]))

        can_rename = changed_count > 0
        self.rename_btn.setEnabled(can_rename)
        self.export_btn.setEnabled(len(results) > 0)
        self.status_label.setText(f"✓ Found {len(results)} files, {changed_count} will be renamed" if changed_count else f"Found {len(results)} files - none need renaming")

    def _on_preview_error(self, error: str) -> None:
        """Handle preview error."""
        self.preview_btn.setEnabled(True)
        self.progress_bar.setVisible(False)
        self.status_label.setText(f"✗ {error}")
        QMessageBox.warning(self, "Error", error)

    def _apply_rename(self) -> None:
        """Apply the rename operations."""
        # Get checked items
        to_rename = []
        for row in range(self.preview_table.rowCount()):
            check_item = self.preview_table.item(row, 0)
            if check_item.checkState() == Qt.CheckState.Checked:
                to_rename.append(self._preview_data[row])

        if not to_rename:
            QMessageBox.information(self, "Info", "No files selected for renaming")
            return

        reply = QMessageBox.question(
            self, "Confirm Rename",
            f"Rename {len(to_rename)} file(s)?\n\nThis action cannot be undone.",
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No
        )

        if reply != QMessageBox.StandardButton.Yes:
            return

        self.rename_btn.setEnabled(False)
        self.export_btn.setEnabled(False)
        self.preview_btn.setEnabled(False)
        self.progress_bar.setVisible(True)
        self.progress_bar.setValue(0)
        self.status_label.setText("Renaming files...")

        self._rename_thread = RenameThread(to_rename)
        self._rename_thread.progress.connect(self._on_rename_progress)
        self._rename_thread.finished.connect(self._on_rename_finished)
        self._rename_thread.start()

    def _on_rename_progress(self, current: int, total: int) -> None:
        """Update progress during rename."""
        self.progress_bar.setRange(0, total)
        self.progress_bar.setValue(current)

    def _on_rename_finished(self, count: int) -> None:
        """Rename finished."""
        self.progress_bar.setVisible(False)
        self.preview_btn.setEnabled(True)
        self.status_label.setText(f"✓ Successfully renamed {count} file(s)")
        QMessageBox.information(self, "Done", f"Successfully renamed {count} file(s)")

        # Refresh preview
        self._generate_preview()

    def _export_csv(self) -> None:
        """Export the rename list to CSV."""
        if not self._preview_data:
            return

        file_path, _ = QFileDialog.getSaveFileName(
            self, "Export to CSV", "rename_list.csv", "CSV Files (*.csv)"
        )

        if file_path:
            try:
                with open(file_path, 'w', newline='', encoding='utf-8') as f:
                    writer = csv.writer(f)
                    writer.writerow(["Original Name", "New Name", "Title ID", "Title", "Size", "Will Rename"])
                    for item in self._preview_data:
                        writer.writerow([
                            item["old_name"],
                            item["new_name"],
                            item["title_id"],
                            item["title"],
                            item["size"],
                            "Yes" if item["changed"] else "No"
                        ])
                self.status_label.setText(f"✓ Exported to {file_path}")
                QMessageBox.information(self, "Export Complete", f"Successfully exported to:\n{file_path}")
            except Exception as e:
                QMessageBox.warning(self, "Export Error", f"Failed to export: {e}")

    def shutdown(self) -> None:
        """Clean up."""
        if self._preview_thread:
            self._preview_thread.cancel()
            self._preview_thread.wait()
        if self._rename_thread:
            self._rename_thread.cancel()
            self._rename_thread.wait()
