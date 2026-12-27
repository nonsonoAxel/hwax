<p align="center"><img src="assets/hwax-256.png" width="96" alt=""></p>
<h1 align="center">HWAX</h1>
<p align="center">Every sensor of your Windows PC, live: in a window, over your game, on your Stream Deck.</p>

<p align="center">
<a href="https://github.com/nonsonoAxel/hwax/releases/latest"><img src="https://img.shields.io/github/v/release/nonsonoAxel/hwax?label=release&color=8a12b4" alt="Latest release"></a>
<a href="https://github.com/nonsonoAxel/hwax/actions/workflows/ci.yml"><img src="https://github.com/nonsonoAxel/hwax/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
<img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4" alt="Windows 10 and 11">
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3da639" alt="MIT license"></a>
</p>

<p align="center"><b><a href="https://github.com/nonsonoAxel/hwax/releases/latest">Download</a></b> · <a href="https://youtu.be/XMtsn8jwRRs">Video on YouTube</a> · <a href="https://nonsonoaxel.github.io/hwax/">Website</a> · <a href="docs/settings.md">Features</a> · <a href="docs/hardware.md">Supported hardware</a></p>

<p align="center"><a href="https://youtu.be/XMtsn8jwRRs"><img src="docs/media/demo.webp" width="800" alt="HWAX in motion: the main window with live sensors and a chart, the mini widget over a game, Stream Deck keys changing colour when a threshold is passed"></a></p>

- **Temperatures, load, clocks, power, fans, voltages, drives, network, battery**, with minimum, maximum and average.
- **Alerts:** pick a warning and a critical threshold for any sensor and get a Windows notification.
- **Charts and CSV recording**, also started automatically when you play.
- **Light:** service and app together take about 30 MB of memory and less than 1% of one CPU core. A sensor is read only while something is showing it.
- **Private:** no account, no cloud, no telemetry. English and Italian.

<sub>Memory and CPU measured with version 0.8.0 on a Ryzen 7 9800X3D PC: window open, 120 sensors, PawnIO on, Stream Deck connected.</sub>

## The window

Every sensor by component, with search, favorites and your own order and names. Put up to four on the live chart.

| Dark | Light |
|---|---|
| ![Main window, dark theme](docs/media/main-dark.png) | ![Main window, light theme](docs/media/main-light.png) |

## Over your game

A mini widget with up to six sensors stays on top. Lay it out in a row or a column, make it transparent, and let clicks pass through to the game.

<p align="center"><img src="docs/media/widget.webp" width="800" alt="Mini widget in a row at the top of a racing game, with CPU and GPU temperature, GPU load and power"></p>

## On your Stream Deck

Keys turn amber or red at the thresholds you choose.

<p align="center"><img src="docs/media/streamdeck-alerts.webp" width="800" alt="Eight Stream Deck keys; as the PC heats up the CPU key turns amber, then red"></p>

- **Sensor Display:** one sensor as text, mini bar or mini graph, with your label, colour and refresh interval.
- **Sensor Group:** up to four sensors on one key, each with its own name and thresholds.
- **Stream Deck+ dials:** the sensor shows on the touch strip; rotate to change sensor, press or tap to change style.
- **Language** (English or Italian) and sensor names are the ones set in HWAX.

<p align="center"><img src="docs/media/streamdeck-group.png" width="800" alt="Three Stream Deck keys with two, three and four sensors each"></p>

The setup can add the plugin. It is also on the Releases page as `HWAX-StreamDeck-<version>.streamDeckPlugin`: double-click it. It needs HWAX installed, with "External access" on in its settings.

<sub>Video and pictures show simulated values.</sub>

## Install

Windows 10 or 11, x64, on a PC from 2016 or later. Download `HWAX-Setup-<version>.exe` from [Releases](https://github.com/nonsonoAxel/hwax/releases/latest) and run it.

The setup is not code-signed yet, so Windows SmartScreen may show "Windows protected your PC": choose *More info*, then *Run anyway*. The file is built by GitHub Actions from the tagged source, and GitHub shows its SHA-256 next to it.

The setup installs the `HWAX` service and the app and, if you want, the Stream Deck plugin and the PawnIO driver. You can remove everything from Windows *Installed apps*.

### Do I need the PawnIO driver?

[PawnIO](https://pawnio.eu) is a signed third-party driver. HWAX needs it only for CPU temperature and power, per-core clocks, and motherboard fans, voltages and temperatures. Without it everything else works, and HWAX tells you which sensors are missing. HWAX only reads through it: it never changes fan speeds, voltages or clocks.

Some anti-cheat software (such as FACEIT) blocks drivers of this kind. You can switch PawnIO off in the HWAX settings before playing; Windows unloads it at the next restart.

## What it reads

| Hardware | Without driver | With PawnIO |
|---|---|---|
| CPU | load per thread, clocks | temperatures, power, effective clocks, throttling (AMD Ryzen, Intel Core) |
| NVIDIA, AMD, Intel GPU | load, clocks, VRAM, temperatures, power, fans, where the driver exposes them; PCIe port | |
| Memory | usage, commit | DDR5 and DDR4 module temperatures |
| Drives | temperature, throughput, activity, SMART / NVMe health; port (PCIe, SATA, USB) | |
| Motherboard | | fans, temperatures, voltages (Nuvoton and ITE chips) |
| Network, battery | traffic, port; charge, health, power, time left | |

Boards, chips and what has not been confirmed on a real PC yet: [docs/hardware.md](docs/hardware.md). Is a sensor missing or wrong? Open an [issue](https://github.com/nonsonoAxel/hwax/issues) and paste the text of Settings → Diagnostics → *Copy diagnostics* (no serial numbers, user name, host name or paths in it).

## Privacy and security

- Everything runs on your PC. The service listens only on `127.0.0.1` and refuses browser pages from other sites.
- Once a day the app asks `api.github.com` whether there is a new version; nothing about you or your PC is sent. You can turn it off in Settings. An update, or PawnIO, is downloaded only when you click, and its hash is checked before it runs.
- The service runs as LocalSystem because PawnIO requires it. It lives in `C:\Program Files\HWAX`, where only administrators can change files.

## More

- [Settings and features](docs/settings.md)
- [Supported hardware and sensors](docs/hardware.md)
- [Building, components, release signing](docs/building.md)
- [Protocol and design](SPEC.md) (in Italian)

## License

MIT, see [LICENSE](LICENSE). The bundled PawnIO modules are LGPL-2.1. `crates/hwax-daemon/src/providers/superio_boards.rs` contains board tables transcribed from LibreHardwareMonitor and is MPL-2.0.
