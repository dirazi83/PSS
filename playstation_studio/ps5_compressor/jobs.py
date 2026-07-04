"""Job model + packing settings used by the runner and UI."""

from __future__ import annotations

import json
import os
import sys
from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path


def read_ps5_meta(folder: str) -> tuple[str, str]:
    """Return ``(title, icon_path)`` for a PS5 dump folder.

    Reads the display title from ``sce_sys/param.json`` and locates the cover
    icon ``sce_sys/icon0.png``. Both are best-effort; missing pieces come back
    as empty strings.
    """
    sce = Path(folder) / "sce_sys"
    title = ""
    param = sce / "param.json"
    if param.is_file():
        try:
            with open(param, encoding="utf-8") as fh:
                data = json.load(fh)
            localized = data.get("localizedParameters", {})
            default_lang = localized.get("defaultLanguage")
            if isinstance(localized.get(default_lang), dict):
                title = localized[default_lang].get("titleName", "") or ""
            if not title:
                for value in localized.values():
                    if isinstance(value, dict) and value.get("titleName"):
                        title = value["titleName"]
                        break
        except (OSError, json.JSONDecodeError, ValueError):
            pass
    icon = sce / "icon0.png"
    return title, (str(icon) if icon.is_file() else "")


def mkpfs_version() -> str:
    """Best-effort version of the bundled MkPFS engine ("" if unavailable)."""
    try:
        import mkpfs
        return getattr(mkpfs, "__version__", "") or ""
    except Exception:        # pragma: no cover - import guard for frozen builds
        return ""


def mkpfs_command() -> list[str]:
    """Base command to invoke the bundled mkpfs engine.

    In a normal Python install this is ``python -m mkpfs``. In a frozen
    (PyInstaller) build there is no system Python, so the app re-invokes its
    own executable with ``--run-mkpfs`` (handled in the entry point).
    """
    if getattr(sys, "frozen", False):
        return [sys.executable, "--run-mkpfs"]
    return [sys.executable, "-m", "mkpfs"]


# Files that mark a directory as a real PS5 game dump.
GAME_MARKERS = ("eboot.bin", "sce_sys")
PFS_EXTENSIONS = (".ffpfs", ".ffpfsc", ".pfs", ".dat", ".bin")

# ShadowMountPlus (https://github.com/drakmor/ShadowMountPlus) rejects a PFS
# image whose cluster size is below the configured lvd_pfs_sector_size, whose
# recommended default is 32768. Building with a >= 32 KiB block makes images
# mount cleanly on its default config without an autotune round-trip.
SHADOWMOUNT_MIN_BLOCK = 32768


def dir_is_game(path: Path) -> bool:
    """True when *path* directly contains a game-dump marker."""
    return any((path / m).exists() for m in GAME_MARKERS)


def iter_game_dirs(root: str | Path, max_depth: int = 3):
    """Yield game-dump folders under *root* one at a time, as they're found.

    Generator form (depth-first) so a background scan thread can surface games
    progressively instead of blocking while the whole tree is walked. A folder
    that itself looks like a game is yielded and **not** descended into (so we
    never dive into a game's own ``sce_sys``).
    """
    root = Path(root)

    def _walk(dir_path: Path, depth: int):
        if dir_is_game(dir_path):
            yield str(dir_path.resolve())
            return
        if depth <= 0:
            return
        try:
            children = sorted(p for p in dir_path.iterdir() if p.is_dir())
        except OSError:
            return
        for child in children:
            yield from _walk(child, depth - 1)

    yield from _walk(root, max_depth)


def find_game_dirs(root: str | Path, max_depth: int = 3) -> list[str]:
    """Recursively locate game-dump folders under *root* (unique, in scan order)."""
    seen: set[str] = set()
    out: list[str] = []
    for d in iter_game_dirs(root, max_depth):
        if d not in seen:
            seen.add(d)
            out.append(d)
    return out


# Characters illegal in Windows file names. A colon is especially dangerous: it
# is the NTFS alternate-data-stream separator, so "Game: Subtitle.ffpfs" silently
# becomes a stream and the pack fails with EINVAL on Windows. Game titles use ':'
# constantly ("Mortal Kombat: Legacy Kollection"), so output names must be cleaned.
_ILLEGAL_FILENAME_CHARS = '<>:"/\\|?*'


def safe_filename(name: str) -> str:
    """Return *name* usable as a file name on every OS (especially Windows).

    Replaces characters Windows forbids in file names (``<>:"/\\|?*`` and control
    characters) with ``-`` and strips trailing dots/spaces (also illegal on
    Windows). Falls back to ``image`` if nothing usable remains.
    """
    cleaned = "".join(
        "-" if (ch in _ILLEGAL_FILENAME_CHARS or ord(ch) < 32) else ch
        for ch in name
    )
    cleaned = cleaned.rstrip(" .")
    return cleaned or "image"


class Status(str, Enum):
    QUEUED = "Queued"
    RUNNING = "Running"
    DONE = "Done"
    FAILED = "Failed"
    SKIPPED = "Skipped"
    STOPPED = "Stopped"


@dataclass
class PackSettings:
    """Global packing options shared by every job, mapped to mkpfs flags."""

    output_dir: str = ""
    version: str = "PS5"            # PS5 only
    compress: bool = True
    output_format: str = "ffpfsc"   # ffpfsc (compressed PFS) | ffpfs | exfat
    compression_level: int = 9      # 0-9
    verify: bool = False
    encrypted: bool = False
    require_game_files: bool = False
    skip_executable_compression: bool = True
    cpu_count: int = 0              # 0 = auto/all
    low_memory: bool = False        # cap to 1 worker to minimise peak RAM
    overwrite: bool = False         # re-pack even if output exists
    auto_block_size: bool = True    # pick block size that minimises padding
    shadowmount_compatible: bool = False  # opt-in: force block >= 32 KiB for ShadowMountPlus
    temp_mode: str = "app"          # app | custom | game (see shared.paths)
    temp_path: str = ""             # custom temp folder when temp_mode == custom


@dataclass
class Job:
    """A single game dump to compress."""

    source_dir: str
    name: str = ""
    output_path: str = ""
    status: Status = Status.QUEUED
    progress: int = 0               # 0-100
    phase: str = ""
    message: str = ""
    size_in: int = 0
    size_out: int = 0
    elapsed: float = 0.0
    title: str = ""                 # from sce_sys/param.json
    icon_path: str = ""             # sce_sys/icon0.png

    def __post_init__(self) -> None:
        meta_title, icon = read_ps5_meta(self.source_dir)
        self.title = meta_title
        self.icon_path = icon
        if not self.name:
            self.name = meta_title or Path(self.source_dir).name

    # ---- helpers ----
    @property
    def ratio(self) -> float | None:
        if self.size_in and self.size_out:
            return self.size_out / self.size_in
        return None

    def compute_input_size(self) -> int:
        total = 0
        for root, _dirs, files in os.walk(self.source_dir):
            for f in files:
                try:
                    total += os.path.getsize(os.path.join(root, f))
                except OSError:
                    pass
        self.size_in = total
        return total

    def looks_like_game(self) -> bool:
        return dir_is_game(Path(self.source_dir))

    def default_output(self, settings: PackSettings) -> str:
        """Compute the intended output path from the global settings.

        The file name is sanitised so titles containing characters illegal on
        Windows (notably ':' in names like "Mortal Kombat: Legacy Kollection")
        don't make the pack fail there.
        """
        out_dir = settings.output_dir or str(Path(self.source_dir).parent)
        ext = {"ffpfsc": ".ffpfsc", "ffpfs": ".ffpfs",
               "exfat": ".exfat"}.get(settings.output_format, ".ffpfsc")
        return str(Path(out_dir) / f"{safe_filename(self.name)}{ext}")

    def resolve_actual_output(self) -> str:
        """mkpfs may auto-adjust the extension. Find the file it actually wrote
        by matching the output stem against known PFS extensions."""
        intended = Path(self.output_path)
        if intended.exists():
            return str(intended)
        parent, stem = intended.parent, intended.stem
        candidates = [
            c for c in parent.glob(f"{stem}.*")
            if c.suffix.lower() in PFS_EXTENSIONS
        ]
        if candidates:
            return str(max(candidates, key=lambda c: c.stat().st_mtime))
        return self.output_path

    def _exfat_command(self, settings: PackSettings) -> list[str]:
        """`mkpfs pack exfat` — a raw exFAT image (cross-platform, no PFS).

        The runner has already applied its overwrite/skip policy, so it's safe to
        always pass --overwrite here. ShadowMountPlus wants >= 32 KiB clusters
        (mkpfs' 'auto' default already picks 32 KiB, but be explicit in SMP mode).
        """
        cmd = mkpfs_command() + ["pack", "exfat",
               self.source_dir, self.output_path, "--overwrite"]
        if settings.shadowmount_compatible:
            cmd += ["--cluster-size", str(SHADOWMOUNT_MIN_BLOCK)]
        return cmd

    def build_command(self, settings: PackSettings) -> list[str]:
        """Assemble the mkpfs pack command line for the chosen output format."""
        if settings.output_format == "exfat":
            return self._exfat_command(settings)
        cmd = mkpfs_command() + ["pack", "folder",
               self.source_dir, self.output_path,
               "--version", settings.version,
               # keep pure-PFS output — mkpfs 0.0.9 otherwise wraps it in exFAT
               "--raw"]

        cmd += ["--compress"] if settings.compress else ["--no-compress"]
        if settings.compress:
            cmd += ["--compression-level", str(settings.compression_level)]
        if settings.skip_executable_compression:
            cmd += ["--skip-executable-compression"]
        # Block size selection:
        # - ShadowMountPlus mode forces a >= 32 KiB block so the image mounts
        #   cleanly under ShadowMountPlus (overrides auto-fit, which could pick a
        #   smaller block that SMP would reject/autotune).
        # - Otherwise "auto-fit" picks the block size that minimises per-file
        #   padding (games with thousands of tiny files would otherwise pack
        #   *larger* than the source at the 64 KiB default).
        if settings.shadowmount_compatible:
            cmd += ["--block-size", str(SHADOWMOUNT_MIN_BLOCK)]
        elif settings.auto_block_size:
            cmd += ["--block-size", "auto-fit"]
        # Direct intermediate data to the chosen temp location (fast/empty disk
        # or beside the game) instead of a possibly full/slow system temp.
        from ..shared.paths import resolve_temp_dir
        temp_dir = resolve_temp_dir(self.source_dir,
                                    settings.temp_mode, settings.temp_path)
        cmd += ["--temp-folder", str(temp_dir)]
        # Low-memory mode forces a single worker (one file at a time) to keep
        # peak RAM low; otherwise honour the requested cpu count (0 = auto).
        effective_cpu = 1 if settings.low_memory else settings.cpu_count
        if effective_cpu > 0:
            cmd += ["--cpu-count", str(effective_cpu)]
        if settings.verify:
            cmd += ["--verify"]
        if settings.encrypted:
            cmd += ["--encrypted"]
        if settings.require_game_files:
            cmd += ["--require-game-files"]
        return cmd
