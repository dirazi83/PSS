> **`rust` branch: rewrite in progress.** PlayStation Studio is being rebuilt in Rust (Tauri + React with OpenGlass UI), with PS5PKG merged in.
> Working here: PKG Manager (PS4 and PS5 packages: scan, details, cover art, bulk rename, install on a console), and Game Manager for extracted PS5 games (backup, backport, build, restore; from PS5PKG).
> First versions, not tested against a console: remote install, Exploit Host, FTP Client (single files) and PS5 Compressor (needs `pip install ./MkPFS`).
> Not rebuilt yet: Payloads and the updater. Use the Python app on `main` for those.
> Run it with `npm ci && npx tauri dev`. Everything below describes the Python app.

<div align="center">

<img src="playstation_studio/assets/icons/app_512.png" width="120" alt="PlayStation Studio icon"/>

# PlayStation Studio

### All-in-one desktop manager for PlayStation 4 & PlayStation 5 homebrew

**PKG Manager & Remote Installer · Exploit Host & DNS Spoofer · PS5 PFS/exFAT Compressor · Payload Sender · Dual-Pane FTP Client**

![Version](https://img.shields.io/badge/version-1.0.7-6366f1)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-blue)
![UI](https://img.shields.io/badge/UI-Windows%2011%20Dark%20(PySide6)-0a84ff)
![License](https://img.shields.io/badge/license-GPLv3-green)
![Engine](https://img.shields.io/badge/PS5%20Engine-MkPFS%200.0.9-success)

<br/>

<img src="docs/screenshots/00-hero.png" width="950" alt="PlayStation Studio Hero Overview"/>

</div>

---

## 📑 Table of Contents

- [Application Overview](#-application-overview)
- [Main Features](#-main-features)
- [Dashboard & Navigation](#-dashboard--navigation)
- [One-Click Start Workflow](#-one-click-start-workflow)
- [Exploit Host & Self-Hosting](#-exploit-host--self-hosting)
  - [DNS Spoofer](#dns-spoofer)
  - [Self Hosting & Reskinned Mirrors](#self-hosting--reskinned-mirrors)
  - [PS5 WebKit Autoloader](#ps5-webkit-autoloader)
  - [Supported Local Hosts & Exploits](#supported-local-hosts--exploits)
- [PS4 Features](#-ps4-features)
  - [PKG Manager & Metadata Scanner](#pkg-manager--metadata-scanner)
  - [PKG Renamer](#pkg-renamer)
- [PS5 Features](#-ps5-features)
  - [PS5 PFS & exFAT Compressor](#ps5-pfs--exfat-compressor)
- [TCP Payload Sender](#-tcp-payload-sender)
- [FTP Client](#-ftp-client)
- [Settings & Configuration](#-settings--configuration)
- [Screenshots Gallery](#-screenshots-gallery)
- [Installation & Download](#-installation--download)
  - [Pre-built Packages](#pre-built-packages)
  - [Run from Source](#run-from-source)
  - [Build Standalone App](#build-standalone-app)
- [Troubleshooting](#-troubleshooting)
- [Credits & Acknowledgments](#-credits--acknowledgments)
- [License](#-license)

---

## 🚀 Application Overview

**PlayStation Studio** is a native, modern desktop application that unifies all essential PS4 and PS5 homebrew management workflows into a single interface. Built with **PySide6** and wrapped in a **Windows 11-style Dark UI**, it eliminates the need to run separate command-line tools, terminal windows, DNS servers, payload senders, or FTP clients.

Whether you are scanning a library of PS4 PKG files, deploying web exploits over local DNS, building mountable PS5 PFS image dumps, sending payload ELFs, or browsing console files over FTP, PlayStation Studio provides a clean, responsive, and fully self-contained experience.

> 🔒 **Legal & Usage Disclaimer:** PlayStation Studio is designed exclusively for managing **your own legally-owned backups** on consoles **you own** and have modified. It contains no copyrighted console code, ships no game content, and bypasses no digital rights management (DRM).

---

## ⚡ Main Features

- **Windows 11 Office-Ribbon Shell** — Horizontal top navigation bar auto-hides on section selection to maximize workspace (`Ctrl+B` toggle, `Ctrl+1..6` quick jump).
- **One-Click Exploit Host & Local DNS** — Coupled single-click launcher that binds local DNS (port 53), serves HTTP exploits (port 80), and runs the PS5 WebKit Autoloader (HTTPS port 443) behind a single OS admin prompt.
- **Offline Out-of-the-Box** — Includes bundled mirrors for PS4 (Karo 218) and PS5 (Slopkit), pre-injected with a custom glassmorphism CSS overlay across all pages.
- **PS4 PKG Library & Remote Installer** — Read `param.sfo` metadata (Title, CUSA ID, Content ID, Version, Category, Region, System Version, Languages), display cover art, auto-queue updates/DLC, and push to console via flatz Remote PKG Installer.
- **PS4 PKG Bulk Renamer** — Drag-and-drop file/folder renamer supporting custom template tags (`{title}`, `{title_id}`, `{app_ver}`, `{content_id}`, `{size}`) with live preview and CSV export.
- **PS5 PFS & exFAT Compression Engine** — Powered by **MkPFS 0.0.9**: batch-compress PS5 game dumps into `.ffpfsc` (compressed PFS), `.ffpfs` (uncompressed PFS), or `.exfat` (pure-Python raw exFAT) mountable under ShadowMountPlus or MicroMount.
- **PFS Unpacker & Extractor** — Extract mountable `.ffpfs` and `.ffpfsc` image files back to standard folders with size-weighted progress tracking.
- **TCP Payload Sender** — Push `.bin`, `.elf`, or `.jar` payloads directly to GoldHEN, etaHEN, or payload loaders with custom port configurations.
- **Dual-Pane FTP Manager** — Move files to and from PS4/PS5 consoles with local-to-remote drag-and-drop, site manager, and background queue.
- **Auto-Updater** — In-app release checker that fetches, verifies, and installs updates directly from GitHub releases.

---

## 🎨 Dashboard & Navigation

The primary window uses a modern horizontal **Top Navigation Bar**. Section tabs are accessible via mouse or keyboard shortcuts (`Ctrl+1` to `Ctrl+6`).

<br/>

<div align="center">
  <img src="docs/screenshots/01-pkg-manager.png" width="900" alt="PKG Manager Dashboard"/>
  <p><em>PKG Manager Dashboard showing scanned PKG metadata, cover art preview, details panel, and Remote Installer settings.</em></p>
</div>

<br/>

### Shell Controls
- `Ctrl+B` — Show or hide the top navigation menu.
- `Ctrl+1` — Switch to **PKG Manager**.
- `Ctrl+2` — Switch to **Exploit Host**.
- `Ctrl+3` — Switch to **PKG Renamer**.
- `Ctrl+4` — Switch to **PS5 Compressor**.
- `Ctrl+5` — Switch to **Payloads**.
- `Ctrl+6` — Switch to **FTP Client**.

---

## ⚡ One-Click Start Workflow

Setting up a DNS-spoofed exploit host used to require running multiple terminal commands, editing hosts files, and running separate HTTPS servers. PlayStation Studio combines all three components behind a **single Start Everything button**.

```
                           ┌──────────────────────────────────────────────┐
                           │    User Clicks "Start Everything"            │
                           └──────────────────────┬───────────────────────┘
                                                  │
                                                  ▼
                           ┌──────────────────────────────────────────────┐
                           │  1. ExploitHost HTTP Server (Port 80)        │
                           │     Serves reskinned PS4/PS5 mirrors         │
                           └──────────────────────┬───────────────────────┘
                                                  │
                                                  ▼
                           ┌──────────────────────────────────────────────┐
                           │  2. Single OS Admin Elevation Prompt         │
                           │     (Touch ID / UAC / polkit)                │
                           └──────────────────────┬───────────────────────┘
                                                  │
                         ┌────────────────────────┴────────────────────────┐
                         ▼                                                 ▼
     ┌──────────────────────────────────────┐          ┌──────────────────────────────────────┐
     │ 3a. Local DNS Responder (UDP 53)     │          │ 3b. PS5 WebKit Autoloader (TCP 443)  │
     │     Spoofs PlayStation domains to PC │          │     Serves HTTPS payload + cert      │
     └──────────────────────────────────────┘          └──────────────────────────────────────┘
```

### How the One-Click Start Process Operates
1. **Pre-flight Check:** Automatically detects this PC's primary LAN IP, checks port availability (HTTP `80`, DNS `53`, HTTPS `443`), and auto-populates the target domain into the domain mapping table.
2. **HTTP Server Launch:** Starts the internal unprivileged HTTP file server serving the chosen host directory.
3. **Elevated Process Batching:** Combines the **Local DNS Responder** and **PS5 WebKit Autoloader** into a **single privileged batch**. The OS prompts for admin credentials once (macOS Touch ID/password, Windows UAC, or Linux polkit).
4. **Port Reclamation & Process Isolation:** Before binding UDP 53, the launcher automatically terminates stale DNS processes from previous runs and reclaims socket locks without killing the elevation wrapper shell.
5. **Non-Blocking Verification:** Elevation executes asynchronously via a background `QThread` (`ElevatedBatchWorker`), keeping the app UI responsive. The status pills update to show **Running** once DNS confirmation completes.

---

## 🌐 Exploit Host & Self-Hosting

The **Exploit Host** tab merges DNS spoofing, local hosting, and the PS5 WebKit Autoloader into a unified dashboard.

<br/>

<div align="center">
  <img src="docs/screenshots/02-exploit-host.png" width="900" alt="Exploit Host & DNS Spoofer"/>
  <p><em>Exploit Host dashboard featuring real-time service status pills, host selector, target domain config, editable DNS domain table, bundle updater, and live activity log.</em></p>
</div>

<br/>

### DNS Spoofer
The built-in dependency-free DNS responder operates like a local Pi-hole:
- **PlayStation Domain Presets:** One-click **Add PlayStation Domains** button populates 21 known PlayStation telemetry, update, and manual domain hostnames.
- **Custom Redirects:** Resolves enabled domains to this PC's LAN IP. Unmatched queries respond with `NXDOMAIN` to block outbound console telemetry and prevent accidental firmware updates.
- **Custom DNS Port:** Supports default UDP `53` or alternative ports such as `5300`.

### Self Hosting & Reskinned Mirrors
PlayStation Studio ships with pre-crawled local mirrors of popular exploit hosts, making the app **100% functional offline from first launch**:
- **Console Chooser Page:** Serves a modern HTML selection page allowing the console browser to choose between PS4 and PS5 hosts.
- **Pure-CSS Glassmorphism Reskin:** Every page across every mirrored site gets an elegant frosted glass CSS overlay injected automatically during bundle creation. Original JavaScript, markup, and credits remain untouched.
- **Live Rebuild & Mirroring:** Built-in `BundleBuilder` thread can re-crawl live exploit sites (`karo218.ir` for PS4, `jordyidk.github.io/slopkit` for PS5) and package a fresh `self-host.zip`.
- **Bundle Auto-Updater:** Background check verifies if a newer `self-host.zip` is available on GitHub Releases and enables **Download & Install**.

### PS5 WebKit Autoloader
Included with the application is the bundled `webkit-autoloader-host` script:
- Runs an HTTPS web server on **TCP 443** using an on-the-fly generated self-signed SSL/TLS certificate.
- Passed `--no-dns` so it shares the local DNS responder without port conflicts.
- Serves the WebKit payload that installs the offline autoloader shortcut onto the PS5 homescreen.

### Supported Local Hosts & Exploits
| Console | Host / Mirror Name | Type | Notes |
|---|---|---|---|
| **PS4** | **Karo 218 Mirror** | Local Mirror | Reskinned Karo exploit host covering all major PS4 firmwares. |
| **PS4** | **Legacy Bundled Host** | Static Site | Standalone static PS4 exploit host. |
| **PS5** | **Slopkit (JordyIDK)** | Local Mirror | Reskinned Slopkit web exploit host for PS5. |
| **PS5** | **WebKit Autoloader v0.3.0** | HTTPS Server | Serves the autoloader payload on port 443. |
| **All** | **PS4 + PS5 Chooser** | Combined | Serves interactive console choice landing page. |

---

## 🎮 PS4 Features

### PKG Manager & Metadata Scanner
Scan any local directory or external drive containing `.pkg` files to index package information.

- **`param.sfo` Parsing:** Extracts **Title**, **Title ID** (CUSA), **Content ID**, **App Version**, **Category**, **Region**, **System Version required**, and **Supported Languages**.
- **Cover Art Thumbnail:** Extracts and displays PNG cover art embedded in the package.
- **Categorized Tabs:** Automatically sorts items into **Games**, **Updates**, and **DLC** tabs.
- **Smart Queueing:** Ticking a game automatically selects its corresponding Update and DLC packages grouped by Title ID.
- **flatz Remote PKG Installer Integration:** Push packages over local HTTP (`:12800`) to your PS4 console. Decodes native PS4 error codes (e.g. `0x80990015` = *Already Installed*).

### PKG Renamer
Rename messy package filenames into clean, structured file names using a customizable template string.

<br/>

<div align="center">
  <img src="docs/screenshots/03-pkg-renamer.png" width="900" alt="PKG Renamer Interface"/>
  <p><em>PKG Renamer interface with template tag buttons, space sanitizer option, drag-and-drop file zone, live preview table, and CSV export.</em></p>
</div>

<br/>

#### Template Variables
- `{title}` — Package title name (e.g. `God of War`).
- `{title_id}` — Console Title ID (e.g. `CUSA07408`).
- `{app_ver}` — Package application version (e.g. `01.00`).
- `{content_id}` — Full PlayStation Content ID string.
- `{size}` — Human-readable file size (e.g. `38.5 GB`).

#### Features
- **Drag & Drop:** Drop individual `.pkg` files or entire folders.
- **Space Sanitization:** Option to automatically convert spaces to dashes (`-`).
- **Live Preview:** Shows original filename, proposed new name, Title ID, and file size before committing changes to disk.
- **CSV Export:** Save proposed or completed rename manifests to `.csv`.

---

## 🕹️ PS5 Features

### PS5 PFS & exFAT Compressor
Batch-compress PS5 game dumps into mountable images powered by **MkPFS 0.0.9**.

<br/>

<div align="center">
  <img src="docs/screenshots/04-ps5-compressor.png" width="900" alt="PS5 PFS Compressor"/>
  <p><em>PS5 PFS Compressor tab showing job queue, compression format selection, performance controls, temp folder config, and live output log.</em></p>
</div>

<br/>

#### Supported Output Formats
1. **Compressed PFS (`.ffpfsc`)** — Maximum storage savings with zlib-ng compression (levels 0–9). Fully mountable under **ShadowMountPlus** and **MicroMount**.
2. **Uncompressed PFS (`.ffpfs`)** — Fast build time and maximum read speed on console.
3. **Raw exFAT (`.exfat`)** — Pure-Python cross-platform exFAT filesystem image creation without requiring external OS drivers.

#### Compression Features
- **ShadowMountPlus Compatibility Mode:** Enforces ≥ 32 KiB block sizing.
- **Auto Block Sizing:** Automatically calculates optimal block sizes for game dumps containing thousands of small files.
- **Executable Bypass:** Option to store `.elf` / executable binaries uncompressed for faster load times.
- **PFS Extractor:** Unpack existing `.ffpfs` or `.ffpfsc` image files back into standard directory structures.
- **Performance Tuning:** Configure CPU thread allocation, memory-saver mode, and custom temporary storage directories.

---

## 🚀 TCP Payload Sender

Send binary payload files to jailbroken PS4 or PS5 consoles over raw TCP sockets.

<br/>

<div align="center">
  <img src="docs/screenshots/05-payloads.png" width="900" alt="TCP Payload Sender"/>
  <p><em>TCP Payload Sender tab with payload list, payload metadata, console IP input, quick port presets, and transmission status log.</em></p>
</div>

<br/>

### Features
- **Supported Extensions:** `.bin`, `.elf`, `.jar`, `.out`, `.mod`.
- **Quick Port Presets:** Pre-configured buttons for **GoldHEN** (`:9090`), **etaHEN** (`:9090`), **PS5 ELF Loader** (`:9020`), and **PS4 Port 9021**.
- **Batch Transmission:** Send individual selected payloads or queue **Send All**.
- **Payload Library:** Auto-scans the local `~/.playstation_studio/payloads/` directory for saved payloads.

---

## 🌐 FTP Client

A full-featured, dual-pane FTP client tailored for console file management.

<br/>

<div align="center">
  <img src="docs/screenshots/06-ftp-client.png" width="900" alt="Dual-Pane FTP Client"/>
  <p><em>Dual-pane FTP Client with local file tree, remote console directory browser, active transfer queue, and console connection bar.</em></p>
</div>

<br/>

### Features
- **Dual Pane Layout:** Side-by-side local filesystem and remote console navigation with drag-and-drop transfer support.
- **Console Auto-Discovery:** Automatically scans local network for active FTP servers on PS4 and PS5.
- **Site Manager:** Save multiple console profiles with IP, port, passive/active mode, credentials, and default paths.
- **Transfer Queue:** Real-time transfer queue monitoring progress, transfer speed (MB/s), and estimated time remaining (ETA).
- **Console File Operations:** Upload, download, create directory, recursive delete, rename, and custom raw FTP command execution (`SITE CHMOD`).

---

## ⚙️ Settings & Configuration

PlayStation Studio manages its configuration dynamically through user-editable panels and persistent JSON storage located at `~/.playstation_studio/config.json`.

```
~/.playstation_studio/
├── config.json              # Main application settings & DNS record table
├── host/
│   ├── dns/                 # Local DNS records JSON and runtime logs
│   └── selfhost/            # Extracted/updated self-host bundle files
├── payloads/                # Saved ELF/BIN payload files
└── temp/                    # Compression working directory
```

### Key Configuration Parameters
- **HTTP Port:** Default `80` (selectable `8080`, `8000`, `9090`).
- **DNS Port:** Default `53` (selectable `5300`).
- **Target Domain:** Default `manuals.playstation.net`.
- **PS5 Compressor Temp Mode:** Choice of *Beside the game*, *System Temp*, or *Custom Path*.
- **CPU Threads:** Configurable core count for multi-threaded PFS compression.

---

## 🖼️ Screenshots Gallery

| Tool / Section | Preview |
|---|---|
| **Overview Dashboard** | <img src="docs/screenshots/00-hero.png" width="400" alt="Hero"/> |
| **PKG Manager** | <img src="docs/screenshots/01-pkg-manager.png" width="400" alt="PKG Manager"/> |
| **Exploit Host & DNS** | <img src="docs/screenshots/02-exploit-host.png" width="400" alt="Exploit Host"/> |
| **PKG Renamer** | <img src="docs/screenshots/03-pkg-renamer.png" width="400" alt="PKG Renamer"/> |
| **PS5 PFS Compressor** | <img src="docs/screenshots/04-ps5-compressor.png" width="400" alt="PS5 Compressor"/> |
| **TCP Payload Sender** | <img src="docs/screenshots/05-payloads.png" width="400" alt="Payload Sender"/> |
| **FTP Client** | <img src="docs/screenshots/06-ftp-client.png" width="400" alt="FTP Client"/> |

---

## ⬇️ Installation & Download

### Pre-built Packages
Download the latest pre-compiled standalone zip for your operating system from the **[Releases Page](https://github.com/dirazi83/PSS/releases/latest)**:

| Platform | Download Package | Notes |
|---|---|---|
| **Windows 10 / 11 (x64)** | `PlayStation-Studio-Windows.zip` | Extract and run `PlayStation-Studio.exe`. |
| **macOS (Apple Silicon)** | `PlayStation-Studio-macOS.zip` | Extract and open `PlayStation Studio.app`. |

> ⚠️ **Unsigned App Warning:** Because pre-built releases are self-signed, OS security controls may trigger an initial warning. On macOS, right-click the app icon and select **Open**. On Windows SmartScreen, click **More Info** → **Run Anyway**.

### Run from Source
PlayStation Studio requires **Python 3.11+**.

```bash
# Clone the repository
git clone https://github.com/dirazi83/PSS.git
cd PSS

# Install dependencies and MkPFS compression engine
python -m pip install -r requirements.txt
python -m pip install ./MkPFS

# Launch the application
python -m playstation_studio
```

### Build Standalone App
To build your own standalone executable using PyInstaller:

```bash
python -m pip install -r requirements.txt pyinstaller pillow ./MkPFS
python -m playstation_studio.assets.build_icons
pyinstaller --noconfirm playstation_studio.spec
```

---

## 🧩 Troubleshooting

<details>
<summary><b>Permission Denied when binding UDP Port 53 (DNS)</b></summary>

Binding low-numbered ports (under 1024) requires root or administrator privileges:
- **macOS / Linux:** Approve the Touch ID / password prompt when starting Exploit Host.
- **Windows:** Run PlayStation Studio as Administrator if UAC prompt fails.
</details>

<details>
<summary><b>Address already in use (UDP 53)</b></summary>

If another local DNS process (such as `mDNSResponder`, `dnsmasq`, or an earlier instance) is holding port 53, PlayStation Studio will automatically attempt to terminate stale instances on launch. You can also manually release the port via terminal:
```bash
# macOS
sudo kill -9 $(pgrep -f local_dns_server.py)

# Linux
sudo fuser -k 53/udp
```
</details>

<details>
<summary><b>PS4 Remote Installer error: "Unable to set up prerequisites"</b></summary>

- Ensure your PC and PS4 are connected to the same local subnet.
- Check that **Remote PKG Installer** is running on your PS4 console.
- Verify that your firewall is not blocking HTTP port `80` or `8080`.
</details>

<details>
<summary><b>Console reports error 0x80990015 during PKG installation</b></summary>

`0x80990015` indicates that the package (or a higher version of it) is **already installed** on the console. Uninstall the existing copy on your console before re-installing.
</details>

---

## 🙏 Credits & Acknowledgments

- **PS5 Compression Engine:** Powered by [MkPFS](https://github.com/PSBrew/MkPFS) **0.0.9** by **PSBrew** (inspired by PS5-FFPFSC-PRO by KINGDKAK).
- **PS4 Remote PKG Installer Protocol:** Based on [ps4_remote_pkg_installer](https://github.com/flatz/ps4_remote_pkg_installer) by **flatz**.
- **PS5 Remote Installer Protocol:** Integrated with **etaHEN** DPI.
- **PS5 WebKit Autoloader:** Based on [ps5-webkit-autoloader](https://github.com/itsPLK/ps5-webkit-autoloader) by **PLK**.
- **User Interface Framework:** Built using [PySide6-Fluent-Widgets](https://github.com/zhiyiYo/PyQt-Fluent-Widgets) by zhiyiYo on **Qt6**.

---

## 📄 License

PlayStation Studio is open-source software licensed under the **GNU General Public License v3.0 (GPLv3)**.
