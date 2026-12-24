<h1 align="center">
  <img src="./assets/128x128.png" width="108" alt="Clash Verge Slint" />
  <br />
  Clash Verge Slint
</h1>

<p align="center">
  <strong>English</strong> · <a href="./README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  A native Mihomo desktop client for Windows, macOS and Linux, built with Rust and Slint.
</p>

<p align="center">
  <a href="https://github.com/coderlianggq/clash-verge-slint/releases/latest"><strong>Download the latest release</strong></a>
  · <a href="#highlights">Highlights</a>
  · <a href="#quick-start">Quick start</a>
  · <a href="#build-from-source">Build from source</a>
  · <a href="https://github.com/coderlianggq/clash-verge-slint/issues">Report an issue</a>
</p>

## Highlights

**Use your proxy’s time zone without changing the system clock.** Open **Home** to set up your browser or launch a desktop app.

| From Home | What it does |
| --- | --- |
| [**Install browser extension**](./extension/README.md) | Chrome, Edge and Firefox extensions come with every desktop installer. Pick a browser, load the included files and pair. No extra download or extraction. |
| [**Isolated app launch**](./docs/isolated.md) | Launch a compatible app with the exit IP time zone or your own IANA zone. Choose **System** or **English** each time. All windows in that instance share the same time zone. |
| **System proxy and TUN** | Switch either on or off directly. Windows starts its service on demand. macOS and Linux request permission for a temporary helper. |

**A lightweight native desktop.** Rust and Slint render the interface without WebView2. Closing the window ends the UI process while the tray and active Mihomo core keep running.

For example, one tab can show Tokyo time and another New York time when Mihomo routes them through different verified exits. Direct or unconfirmed connections fall back to the browser default. Firefox adjusts date formatting only and needs reloading after a browser restart. [How route matching works](./docs/time-zones.md)

## Screenshots

| Home | Install browser extension |
| :---: | :---: |
| [![Time zone shortcuts on Home](./preview/en/21-home.png)](./preview/en/21-home.png) | [![Browser setup](./preview/en/22-install.png)](./preview/en/22-install.png) |
| **Time zones and isolated apps** | **Proxy groups and nodes** |
| [![Time zones](./preview/en/20-zones.png)](./preview/en/20-zones.png) | [![Proxy selection and latency](./preview/en/06-nodes.png)](./preview/en/06-nodes.png) |

The screenshots use the [local example profile](./examples/local.yaml) with direct and reject rules. Bring your own profile to connect to a proxy server.

Clash Verge Slint is an independent community project based on [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev), the successor to [Clash Verge](https://github.com/zzzgydi/clash-verge).

## Installation

Choose an installer from [GitHub Releases](https://github.com/coderlianggq/clash-verge-slint/releases/latest). All three packages include [Mihomo v1.19.35](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35). Use the release's `SHA256SUMS.txt` to verify your download.

| Platform | Filename ends in | Install |
| --- | --- | --- |
| Windows 10 or later · x64 | `Windows-x64-Setup.exe` | Choose English or Simplified Chinese in the installer. A desktop shortcut is selected by default. Approve the administrator prompt to install the on-demand TUN service. |
| macOS · Apple Silicon | `macOS-arm64.dmg` | Open the disk image and drag Clash Verge Slint into Applications. Launch it from there. |
| Linux · Ubuntu / Debian x86_64 | `linux-amd64.deb` | In the download directory, run `sudo apt install ./Clash-Verge-Slint-0.1.3-linux-amd64.deb`. |

If another client manages your system proxy or TUN device, turn those features off and exit that client before switching.

### Set up a browser

1. Choose **Home → Install browser extension**. Select Chrome, Edge or Firefox and click **Copy & open browser**. Paste the address into the browser if needed.
2. Choose **Open folder and copy path**. In Chrome or Edge 125+, enable **Developer mode** and use **Load unpacked** to select the copied folder. In Firefox 140+, choose **Load Temporary Add-on** and select the copied `manifest.json` path.
3. Open **Time zones**, enable **Browser extension**, then choose **Copy pairing code**. Paste it into the extension and select **Pair & enable**. Route browser traffic through Mihomo to start matching pages.

The browser controls installation and permissions. Use the [setup guide](./extension/README.md) if you previously loaded an extension from a ZIP.

## Language

The app follows your system language by default. It uses Simplified Chinese for Chinese locales and English for all others. In [**Settings → App settings → Language**](./preview/en/09-language.png), choose **System**, **简体中文** or **English**. The window and tray menu switch immediately, and the choice persists across restarts. Profile and node names keep their original spelling.

## Quick start

1. Open **Profiles**. Paste a subscription URL or import a local YAML profile. To migrate from Clash Verge Rev, choose **Import from Rev** and select its `profiles.yaml`.
2. Start the core, open **Proxies**, expand a group and choose a node. You can test a single node or sort a group by latency.
3. Enable **System proxy** for compatible applications. To route just one application, point its HTTP or SOCKS proxy at `127.0.0.1:17897`. Linux system proxy integration uses GNOME settings.
4. For TUN routing, enable **TUN mode**. Windows starts the installed service on demand. macOS and Linux request system authorization for a temporary network helper. Turning TUN off restores the ordinary core. Existing connections may briefly reconnect.

**System proxy** and **TUN mode** switches now take effect without a second confirmation in the app. You may still see an authorization prompt from your operating system.

Reopen the window from the tray or launch the application again. To stop the core and close the tray, choose **Quit** in Settings. A Linux desktop needs StatusNotifier support to show the tray icon and a polkit agent to display the TUN prompt.

**Time zones.** The extension checks the main page’s active connection and preserves site language. Early scripts may read the default or previous time zone. [Isolated apps](./docs/isolated.md) need relaunching after changing nodes. The launcher supplies per-process settings to compatible apps and provides no security sandbox.

## Features

- **Dashboard** shows traffic history, active connections, core memory usage and rule counts. Check websites or look up your exit IP on demand.
- **Proxy groups** highlight the selected node and display latency. Search, test and sort nodes within each group.
- **Profiles** support local YAML files, subscriptions, scheduled refreshes, editable copies and imports from Clash Verge Rev.
- **Diagnostics** include connections, rules, logs, providers and availability tests for 13 services.
- **Desktop integration** includes tray controls, launch at login and silent startup. The theme follows the system by default, with light and dark overrides.

See the [user guide](./docs/guide.md) and [validation notes](./VALIDATION.md) in Chinese for platform details and current limitations.

## Build from source

Install Rust and the [platform dependencies](./docs/build.md), then run the following commands.

```sh
cargo build --release --locked
cargo test --workspace --release --locked
```

The desktop executable is named `verge-slint`. To run the proxy, place the matching Mihomo binary alongside it as `verge-mihomo` (`verge-mihomo.exe` on Windows). The [build guide](./docs/build.md) covers core downloads, integration tests and packaging. Windows service builds are described in the [installer guide](./scripts/setup-windows.md).

Pushing a matching `vX.Y.Z` tag or running the [Release workflow](./.github/workflows/release.yml) from the default branch builds and tests all three installers with both bundled extensions, checks their contents against the optional standalone ZIPs, generates SHA-256 checksums and publishes a GitHub Release.

## Credits and license

Thanks to the contributors to [Clash Verge](https://github.com/zzzgydi/clash-verge), [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev), [Mihomo](https://github.com/MetaCubeX/mihomo), [Clash Verge Service IPC](https://github.com/clash-verge-rev/clash-verge-service-ipc) and [Slint](https://github.com/slint-ui/slint).

Clash Verge Slint is distributed under [GPL-3.0-only](./LICENSE). See [third-party notices](./NOTICE.md) for the sources of the bundled components, icons and upstream code.
