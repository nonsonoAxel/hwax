<p align="center"><img src="assets/hwax-256.png" width="96" alt=""></p>
<h1 align="center">HWAX</h1>
<p align="center">Every sensor of your Windows PC, live: in a window, over your game, on your Stream Deck.</p>

<p align="center"><img src="docs/media/demo.webp" width="800" alt="HWAX in motion: the main window with live sensors and a chart, the mini widget over a game, Stream Deck keys changing colour when a threshold is passed"></p>

- **Temperatures, load, clocks, power, fans, voltages, drives, network, battery**, with minimum, maximum and average.
- **Mini widget** that stays on top of your game and can let clicks pass through.
- **Elgato Stream Deck plugin** for keys and Stream Deck+ dials.
- **Alerts:** pick a warning and a critical threshold for any sensor and get a Windows notification.
- **Charts and CSV recording**, also started automatically when you play.
- **Light:** the service takes about 10 MB of memory. A sensor is read only while something is showing it.
- **Private:** no account, no cloud, no telemetry. English and Italian.

| Dark | Light |
|---|---|
| ![Main window, dark theme](docs/media/main-dark.png) | ![Main window, light theme](docs/media/main-light.png) |

<sub>Video and screenshots show the real interface with simulated values.</sub>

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
| NVIDIA, AMD, Intel GPU | load, clocks, VRAM, temperatures, power, fans, where the driver exposes them | |
| Memory | usage, commit | DDR5 and DDR4 module temperatures |
| Drives | temperature, throughput, activity, SMART / NVMe health | |
| Motherboard | | fans, temperatures, voltages (Nuvoton and ITE chips) |
| Network, battery | traffic; charge, health, power, time left | |

Boards, chips and what has not been confirmed on a real PC yet: [docs/hardware.md](docs/hardware.md). Is a sensor missing or wrong? Open an [issue](https://github.com/nonsonoAxel/hwax/issues) and paste the text of Settings → Diagnostics → *Copy diagnostics* (no serial numbers, user name, host name or paths in it).

## Stream Deck

![Stream Deck keys showing sensors as text, bar and graph](docs/media/streamdeck.png)

The setup can add the plugin. It is also on the Releases page as `HWAX-StreamDeck-<version>.streamDeckPlugin`: double-click it. It needs HWAX installed, with "External access" on in its settings.

- **Keys:** text, mini bar or mini graph, custom label, colour and refresh interval.
- **Sensor Group:** up to four sensors on one key, each with its own name and thresholds.
- **Stream Deck+ dials:** the sensor shows on the touch strip; rotate to change sensor, press or tap to change style.
- **Thresholds** turn the value amber or red.
- **Language** (English or Italian) is the one set in HWAX.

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
