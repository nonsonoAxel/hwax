# Settings and features

From the gear icon, the bottom bar, or the right-click menu of a sensor.

- **Theme:** dark, light or follow Windows.
- **Language:** Italian, English or follow Windows.
- **External access:** allow or block the Stream Deck plugin and other local apps (the UI always works). This is a convenience switch, not a security barrier: the service only accepts connections from this PC and from local web pages, but it cannot tell the HWAX UI from another program running on the same PC that claims to be it, which could then read the sensors and change these settings.
- **PawnIO driver:** on/off, plus install / uninstall from Settings (official signed installer from GitHub, SHA-256, Authenticode signature and publisher checked, UAC prompt).
- **Close to tray** (off by default): the window close button hides HWAX in the notification area. Only one HWAX window runs at a time; launching it again brings the open one to the front.
- **Tray menu:** right-click the tray icon to open HWAX, show the mini widget, switch it vertical/horizontal, toggle click-through, or pick the value shown in the icon (automatic, none, or one of your Favorites).
- **Start with Windows:** opens HWAX hidden in the notification area when you sign in (the installer offers the same option).
- **Alert notifications:** right-click a sensor to set separate warning and critical thresholds ("Warning threshold (amber)…" / "Critical threshold (red)…") with Windows notifications (re-armed after dropping 3 % below, at most one every 5 minutes).
- **Favorites, hidden sensors & custom order:** star sensors into the Favorites filter, hide unused sensors (toggle visibility anytime from the eye button in the bottom bar), and reorder groups or top-level sensors with animated drag-and-drop or the context menu (`Move up` / `Move down` / reset).
- **Compact layout & multi-sensor chart:** category pills and search sit on one row at the top; controls (`Sparkline`, `Reset`, `Record`, hidden toggle, `F5` hardware refresh, mini widget, settings) sit on the right of the bottom status bar. Right-click up to 4 sensors to open the live bottom chart panel with stats and threshold lines.
- **Refresh interval:** configurable polling interval (`250 ms`–`2 s`) from Settings.
- **Recording:** "Record" writes every sensor once per update to `Documents\HWAX\hwax-<date>-<time>.csv` (separator and decimal mark follow the Windows regional settings, so Excel opens it directly), also while the window is hidden.
- **Value in the tray icon:** show a live number (default: CPU temperature) instead of the logo.
- **Min / Max / Avg:** every sensor keeps its minimum, maximum and average since HWAX started; "Reset" clears them. Hidden in narrow windows.
- **Total power (estimated):** CPU package power plus GPU board power, usable in the tray icon and recordings.
- **Mini widget:** the widget or tray button turns the window into an always-on-top panel with up to 6 sensors (badged in the main table); supports colored row icons, vertical/horizontal layout toggle and configurable opacity. Drag it anywhere, double-click or × to go back. In horizontal layout each value gets a short tag (CPU, GPU, RAM…, or your rename if short; can be turned off). Optional click-through lets mouse clicks pass to the window below (e.g. a game); turn it off from the tray menu. The main window reopens where you left it.
- **Record gaming sessions automatically** (off by default): starts a recording when GPU load stays at 70 % or more for 60 s, stops it after 120 s below 30 %. Manual recordings are never stopped.
- **Copy diagnostics:** Settings → Diagnostics → "Copy diagnostics" copies to the clipboard the same information as `hwax-daemon.exe --dump` (HWAX and Windows version, service and driver status, a hardware probe report explaining what is not read, every sensor with its value; no serial numbers, user name, host name or paths). The probe report lists CPU family/model, motherboard, PawnIO modules, the Super I/O chips with their raw ids (unknown ones too), the SMBus controller and answering DIMM addresses, and each GPU with the vendor API in use. It works without needing administrator rights: paste it into your report when you report a hardware or missing-sensor issue.
- **Diagnostics:** "Export log" bundles the service and UI logs into `Documents\HWAX\hwax-log-<date>-<time>.txt` and shows it in Explorer. Optional "Show technical IDs in tooltips" reveals internal sensor IDs (e.g. `gpu.0.load.core`) alongside localized sensor descriptions.
- **Service not running:** when the UI cannot reach the HWAX service it offers a "Start / repair service" button (UAC prompt). "Service not responding" means that it is running but has sent no readings for 15 seconds or more; the values on screen are old until it clears.
- **Auto refresh:** sensors are re-detected after resuming from sleep and when devices are plugged in or removed.
- **Check for updates:** once a day the UI asks GitHub (`api.github.com`) for the latest release (again after a few minutes if there is no connection); nothing else is sent. It can be turned off ("Check for updates") and is the only request HWAX makes on its own; downloading an update or PawnIO happens only when you click. "Install" downloads the installer from the GitHub release, checks its SHA-256 against the digest GitHub publishes and runs it (UAC prompt), then HWAX reopens.

## Files

Settings of the service live in `%ProgramData%\HWAX`; the ones of the UI in `%APPDATA%\HWAX` (`ui.json`, `labels.json`; a file that cannot be read is kept as `.json.bad` and HWAX starts with the defaults). The service log is `C:\Program Files\HWAX\service-logs\hwax-daemon.log`, the UI log is `logs\hwax-ui.log` in the UI folder.
