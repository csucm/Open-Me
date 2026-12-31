<p align="center"><img src="docs/previews/open-me-0.7.5/icon.png" width="76" alt="Open-Me"></p>

<h1 align="center">Open-Me</h1>

<p align="center">A lightweight, open-source native Windows control center for compatible MECHREVO and Tongfang laptops</p>

<p align="center">
  <a href="https://github.com/csucm/Open-Me/releases/latest"><strong>Download for Windows x64</strong></a> ·
  <a href="docs/previews/open-me-0.7.5/README.md">Gallery</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/csucm/Open-Me/issues/new/choose">Report an issue</a> ·
  <a href="README.md">简体中文</a>
</p>

**Open-Me** is a free, open-source third-party control center for MECHREVO and compatible Tongfang laptops on Windows x64 (evolved from an architectural rewrite of Open-Revo). It is designed for low resource overhead, a restrained native interface, transparent behavior, and safe hardware control.

**Getting the installer:** Open the [latest release](https://github.com/csucm/Open-Me/releases/latest) and download the file ending in `Setup-x64.exe` under **Assets** (for example, `Open-Me-0.7.7-Setup-x64.exe`). Downloads are free and you do not need the source archive.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/open-me-0.7.5/night.png">
  <img src="docs/previews/open-me-0.7.5/overview.png" alt="Open-Me overview dashboard with 60-second CPU, GPU, VRAM and dual-fan trends, performance modes, battery limit and quick toggles">
</picture>

*Previews show the Chinese UI with sample data (captured on 0.7.5) and adapt automatically to GitHub’s light/dark theme. Available options vary by hardware model, firmware, and driver.*

## Architecture & Design

- **Pure native implementation, low footprint**
  The UI, resident hardware core, and standalone updater are all written in Rust on top of Win32 and Direct3D 11 / Direct2D / DirectComposition, with no WebView2 or bundled browser runtime. The installer is around 5 MB. Closing the window immediately exits the UI process and releases graphics resources, leaving only a lightweight tray service using a few megabytes of RAM. The UI renders on the integrated GPU by preference and avoids waking a sleeping discrete GPU during routine status checks.
- **Restrained native UI & dual-panel workflow**
  Follows Windows native design conventions with light, dark, system-follow, and high-contrast themes, Windows 11 Mica backdrop, and per-monitor DPI scaling—without ads or intrusive popups. Open-Me offers both a **Full dashboard** and a compact **Mini overlay** invoked from the system tray with optional auto-hide on focus loss and remembered window position.
- **Smooth, configurable transitions**
  Switching between Full and Mini panels uses a single-timeline move-and-fade transition that reverses smoothly mid-flight, with four speed presets (Fast, Standard, Gentle, Off). Drag-and-drop tile reordering on the dashboard also animates live layout displacement.
- **Extensive customization**
  - **Custom layouts for both panels**: Add, remove, drag-reorder, or reset monitoring tiles on the Full dashboard, and arrange the Mini panel’s top cards and 6 bottom quick-action slots.
  - **Themes & OSD**: Load verified local static theme packages for native skinning; customize on-screen display (OSD) style (Subtitle, Feather, Frosted Pill), scale, and screen position.
  - **Telemetry & tray**: Choose which data groups appear in the tray tooltip and set the monitoring refresh interval (0.5 s / 1 s / 2 s / 5 s).

<table>
  <tr>
    <th align="left" width="27%">Mini Panel</th>
    <th align="left" width="73%">Mini Layout Editor</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/mini.png"><img src="docs/previews/open-me-0.7.5/mini.png" alt="Open-Me Mini overlay for quick mode, display, lighting and toggle controls"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/customize.png"><img src="docs/previews/open-me-0.7.5/customize.png" alt="Mini layout editor for arranging cards and 6 quick-action slots"></a></td>
  </tr>
  <tr>
    <td valign="top">Summon from the system tray for quick mode, brightness, refresh rate, and toggle adjustments, with optional focus-loss hide and saved position.</td>
    <td valign="top">Drag and arrange top cards and 6 bottom quick-action slots with live preview in Settings & Diagnostics → Mini Layout.</td>
  </tr>
</table>

## Core Features

Every hardware control is gated by actual probed device capabilities. Unsupported or unverified items stay read-only or clearly labeled rather than issuing speculative register writes:

- **Real-time monitoring**: 60-second continuous trend charts for CPU (with physical core/thread counts), GPU, VRAM usage, and dual fan speeds (including 0 RPM idle) with independent per-metric polling that persists seamlessly across Full/Mini switches and page navigation.
- **Performance, 50-series Turbo submodes & graphics**: Generic modern Tongfang hardware capability probing without per-model whitelists; supports Office, Balance, and Turbo modes plus factory Performance / Silent Turbo submodes on supported 50-series models, AC/battery protection, startup profile restore, and shutdown write-freeze protection. Automatically adapts between tri-mode (Hybrid / Discrete / iGPU) and dual-mode (Hybrid / Discrete) cold switching. Custom tuning supports in-place re-application for CPU power limits (PL1 / PL2 / PL4), thermal limit, dual-fan curves, ramp smoothing, and RTX 30 / 40 / 50 GPU power and clock offsets (falling back to read-only parameter preview when write preconditions are unmet).
- **Display & color management**: Internal panel brightness control and refresh-rate switching across all panel-reported rates (with a 15-second confirmation guard and automatic low-refresh on battery); built-in global color filter (color temperature, saturation, contrast, gamma, RGB gain with JSON import/export), internal ICC profile switching, and Windows 11 Auto Color Management (ACM) toggle.
- **Keyboard lighting & quick toggles**: Supports 4-zone RGB, single-zone RGB (with custom color picker), or multi-level white backlight according to hardware capability, alongside quick toggles for fan boost, Fn lock, Win lock, touchpad, built-in camera, microphone, keep-awake, and display off; hardware mode keys remain responsive while panels are open.
- **Power & battery protection**: 60% / 80% / 100% battery charge limits with clear status feedback and AC reconnect sync, power-off USB charging, and AC power recovery on supported protocols, plus Windows power plan switching, smart sleep guard, and a Battery High Performance toggle that tunes and cleanly restores Windows battery power policies.
- **Native updater, hardware takeover & diagnostics**: Built-in scrollable native update dialog with mirror acceleration and automatic GitHub fallback, progress bar, and version skip; one-click tray hardware takeover toggle for alternating with OEM software; local configuration backup/restore and redacted diagnostic export (`.json` by default for direct GitHub Issue upload, plus `.txt` / `.md` / `.jsonl`).

## Interface Tour

<table>
  <tr>
    <th align="left" width="50%">Graphics & Display</th>
    <th align="left" width="50%">Color Controls</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/rates.png"><img src="docs/previews/open-me-0.7.5/rates.png" alt="Graphics and display page with refresh rate dropdown and brightness controls"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/color.png"><img src="docs/previews/open-me-0.7.5/color.png" alt="Color tuning page with temperature, saturation, contrast, gamma and RGB gain sliders"></a></td>
  </tr>
  <tr>
    <td valign="top">Switch GPU mode, adjust internal display brightness, and pick from supported refresh rates with a 15-second revert guard and battery low-refresh.</td>
    <td valign="top">Fine-tune global color temperature, saturation, contrast, gamma, and RGB gains with presets, import/export, and optional restore on startup.</td>
  </tr>
  <tr>
    <th align="left">Lighting & Devices</th>
    <th align="left">Power & Battery</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/lighting.png"><img src="docs/previews/open-me-0.7.5/lighting.png" alt="Lighting page with keyboard preview, brightness and RGB color presets"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/power.png"><img src="docs/previews/open-me-0.7.5/power.png" alt="Power and battery page with 60%, 80%, 100% charge limits and sleep guard"></a></td>
  </tr>
  <tr>
    <td valign="top">Inspect current backlight state and configure white levels or RGB presets and custom colors according to hardware support.</td>
    <td valign="top">Configure 60% / 80% / 100% battery charge limits, USB power-off charging, AC recovery, Windows power plans, and smart sleep guard.</td>
  </tr>
  <tr>
    <th align="left">Settings & Diagnostics</th>
    <th align="left">On-Screen Display (OSD)</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/settings.png"><img src="docs/previews/open-me-0.7.5/settings.png" alt="Settings page with theme, animation speed, hardware takeover and refresh interval"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/osd.png"><img src="docs/previews/open-me-0.7.5/osd.png" alt="OSD settings page with style, scale, position and preview"></a></td>
  </tr>
  <tr>
    <td valign="top">Manage appearance, motion speed, hardware takeover, 0.5–5 s refresh interval, tray contents, local backups, and diagnostic exports.</td>
    <td valign="top">Choose from three OSD styles with adjustable scale, screen position, and desktop preview.</td>
  </tr>
</table>

[View all 12 previews of Open-Me 0.7.5 →](docs/previews/open-me-0.7.5/README.md)

## Installation & Usage

1. **Install or upgrade**: Before upgrading, save your work and choose **Exit** from the previous version’s tray menu. Run the downloaded `Setup-x64.exe` and follow the installer prompts (the 0.7.4 installer used the previous name `Open-Revo-0.7.4-Setup-x64.exe`).
2. **First launch**: Open Open-Me from the Start menu and check power source and detected capabilities on the overview page. Avoid running two control utilities against the same hardware setting at once; use the tray’s **Hardware Takeover** toggle whenever you want to hand control back temporarily.
3. **Background & full exit**: Closing the window exits the UI process immediately while keeping the lightweight tray service active for enabled policies. To exit completely, right-click the system tray icon and choose **Exit**.

## Troubleshooting & Feedback

- **Performance mode shows “Unknown” or cannot switch**: Check AC power and hardware takeover status. After waking from sleep, let the system settle before refreshing and avoid repeatedly forcing a mode.
- **Missing options or “—” readings**: Chassis, firmware, and driver capabilities differ even within the same series. A dash indicates an unconfirmed or unavailable reading rather than zero.
- **Reporting an issue**: Export a redacted diagnostic report from **Settings & Diagnostics → Diagnostics & Logs**, verify it contains no sensitive personal data, and attach it with your exact model, version, and reproduction steps when [opening an issue](https://github.com/csucm/Open-Me/issues/new/choose).

## About & License

Open-Me is a community-maintained project derived from [OpenRevo](https://github.com/faintonce/open-revo) and is not affiliated with or endorsed by MECHREVO, Tongfang, or any hardware vendor. Save your work and note your original settings before modifying power limits, thermal limits, fan curves, GPU modes, or clock offsets. If instability occurs, stop tuning, exit completely from the tray, and inspect system state.

Licensed under [GPL-3.0-or-later](LICENSE). Keep copyright and license notices and provide corresponding source code when redistributing as required by the license. Provided “as is”, without warranty to the extent permitted by law.

[Changelog](CHANGELOG.md) · [Build guide](BUILDING.md) · [Maintenance](MAINTENANCE.md) · [Upstream credits](README.upstream.md)
