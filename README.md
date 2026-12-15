<p align="center"><img src="assets/hwax-256.png" width="96" alt="HWAX"></p>

# HWAX

Ultra-light hardware monitor for Windows 10/11 x64 (hardware from 2016 on): a background service that reads CPU, GPU, RAM, storage and network sensors and serves them over a local WebSocket to a minimal desktop UI and an Elgato Stream Deck plugin.

- **Light:** the service uses ~6â€“8 MB private memory and polls a sensor only while some client is subscribed to it.
- **Local only:** everything talks over `ws://127.0.0.1:17321/ws`; browser pages from other origins are refused.
- **Kernel driver optional:** CPU temperature and package power come from the signed [PawnIO](https://pawnio.eu) driver when it is installed and enabled. Without it HWAX runs in user mode and tells clients which sensors are hidden. PawnIO can be switched off from the UI settings (the driver is released and unloaded), e.g. before playing games whose anti-cheat blocks it.

## Components

| Path | What |
|---|---|
| `crates/hwax-protocol` | Shared JSON message types (see `SPEC.md` Â§4) |
| `crates/hwax-daemon` | Windows service / console daemon, hardware providers, WebSocket server |
| `crates/hwax-ui` | Desktop UI (`hwax.exe`), egui rendered on the CPU |
| `streamdeck-plugin` | Stream Deck plugin (TypeScript, `@elgato/streamdeck`) with a "Sensor Display" key |
| `installer` | Inno Setup script and build script |

## Install

Download `HWAX-Setup-<version>.exe` from the Releases page, or build it (below). The installer registers the `HWAX` service, installs the UI and, optionally, the Stream Deck plugin and the PawnIO driver (via `winget`).

## Build

Requirements: Rust (stable), Node.js 24+, [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the installer.

```powershell
cargo build --release                       # daemon + UI
target\release\hwax-daemon.exe --console    # run the daemon in a terminal
target\release\hwax.exe                     # UI

cd streamdeck-plugin; npm install; npm run build; npm test
powershell -ExecutionPolicy Bypass -File installer\build.ps1   # -> installer\Output\HWAX-Setup-<version>.exe
```

Service management (administrator): `hwax-daemon.exe --install-service` / `--uninstall-service`. Logs and settings live in `%ProgramData%\HWAX`.

## Settings

From the UI (gear icon):
- **Theme:** dark, light or follow Windows.
- **External access:** allow or block the Stream Deck plugin and other local apps (the UI always works).
- **PawnIO driver:** on/off.

## License

MIT, see `LICENSE`. The bundled PawnIO modules are LGPL-2.1.
