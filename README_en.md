<p align="center"><img src="docs/previews/open-me-0.7.5/icon.png" width="76" alt="Open-Me"></p>

<h1 align="center">Open-Me</h1>
<p align="center">An open-source Windows control center for compatible MECHREVO and Tongfang laptops</p>

<p align="center">
  <a href="https://github.com/csucm/Open-Me/releases/latest"><strong>Download for Windows x64</strong></a> ·
  <a href="docs/previews/open-me-0.7.5/README.md">Gallery</a> ·
  <a href="https://github.com/csucm/Open-Me/issues/new/choose">Report an issue</a> ·
  <a href="README.md">简体中文</a>
</p>

Check temperatures and fan speeds before a game, pick a performance mode, or set a charging limit for days at your desk. For quick changes, open the Mini panel from the Windows system tray.

**Installing for the first time?** Open the [latest release](https://github.com/csucm/Open-Me/releases/latest) and choose the file ending in `Setup-x64.exe` under **Assets**. The project is now called Open-Me. The 0.7.4 installer still uses the name `Open-Revo-0.7.4-Setup-x64.exe`. Downloads are free. You can skip the source archive.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/open-me-0.7.5/night.png">
  <img src="docs/previews/open-me-0.7.5/overview.png" alt="Open-Me dashboard with temperature, power and fan charts, performance presets, battery and display controls">
</picture>

*These previews show the Chinese interface of 0.7.5 with sample data. Check [Releases](https://github.com/csucm/Open-Me/releases) for available builds. Options vary by hardware, firmware and driver.*

## Quick start

1. Before upgrading, save your work and choose Exit from the old version’s tray menu. Run the installer and follow any prompts for Microsoft runtimes.
2. Open the app from Start. Check the power source and available profiles on the dashboard. Use one control utility at a time for each hardware setting.
3. Edit dashboard tiles to put the readings you use most at the top. The new panel refreshes once a second by default. Shorter intervals use more resources.
4. Closing the window leaves tray controls and enabled background policies running. To stop them, right-click the tray icon and choose Exit.

## Everyday controls

| Display and graphics | Battery and charging |
| --- | --- |
| [![Refresh rate menu](docs/previews/open-me-0.7.5/rates.png)](docs/previews/open-me-0.7.5/rates.png) | [![Battery settings with an 80% charging limit](docs/previews/open-me-0.7.5/power.png)](docs/previews/open-me-0.7.5/power.png) |
| Select the current Hz value to see rates supported by your internal display. Confirm the change within 15 seconds or the app will try to restore the previous rate. | On supported models, choose 80% for desk use or 100% before a trip. Lowering the limit does not immediately discharge the battery. |
| **Keyboard lighting** | **Mini layout** |
| [![Keyboard backlight controls](docs/previews/open-me-0.7.5/lighting.png)](docs/previews/open-me-0.7.5/lighting.png) | [![Drag controls into the Mini layout](docs/previews/open-me-0.7.5/customize.png)](docs/previews/open-me-0.7.5/customize.png) |
| Set brightness on supported keyboards. RGB models may also offer color presets. | Drag tiles and shortcuts into the preview, then save your layout. |

[See the Mini panel, color controls, on-screen notifications and diagnostics](docs/previews/open-me-0.7.5/README.md)

## Troubleshooting

- **Unknown performance mode** — Check AC power and hardware control. If the problem started after waking the laptop, let the system settle before checking again. Avoid repeatedly forcing a mode.
- **Missing controls or readings** — Devices in the same series can have different firmware, graphics and cooling hardware. A dash indicates an unavailable reading.
- **Reporting a problem** — Export a report from Settings & Diagnostics → Diagnostics & Logs. Review it for personal information before [opening an issue](https://github.com/csucm/Open-Me/issues/new/choose). Include the exact model, app version, power source and steps to reproduce.

## About

Open-Me is a community project based on [OpenRevo](https://github.com/faintonce/open-revo). It is independent of MECHREVO, Tongfang and other hardware vendors. Save your work and record your original settings before changing power limits, fan curves or GPU modes. If the system becomes unstable, stop tuning and exit from the tray.

Licensed under [GPL-3.0-or-later](LICENSE), without warranty to the extent permitted by law. Keep copyright and license notices and provide corresponding source when redistributing as required by the license.

[Releases and source](https://github.com/csucm/Open-Me/releases) · [Build guide](https://github.com/csucm/Open-Me/blob/dev/BUILDING.md) · [Plugin development](https://github.com/csucm/Open-Me/blob/dev/native/plugin-dev/README.md) · [Upstream credits](README.upstream.md)
