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
  · <a href="#quick-start">Quick start</a>
  · <a href="#build-from-source">Build from source</a>
  · <a href="https://github.com/coderlianggq/clash-verge-slint/issues">Report an issue</a>
</p>

Clash Verge Slint is an independent community project based on [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev), the successor to [Clash Verge](https://github.com/zzzgydi/clash-verge). It keeps the familiar proxy groups, subscriptions and rules in a native interface that runs without WebView2. Closing the window releases the UI process while the tray and active proxy core keep running.

## Screenshots

| Dashboard · Dark | Dashboard · Light |
| :---: | :---: |
| [![Dashboard in dark mode](./preview/en/13-dark.png)](./preview/en/13-dark.png) | [![Dashboard in light mode](./preview/en/13-light.png)](./preview/en/13-light.png) |
| **Proxy groups and nodes** | **Service availability** |
| [![Proxy selection and latency](./preview/en/06-nodes.png)](./preview/en/06-nodes.png) | [![Service availability checks](./preview/en/17-services.png)](./preview/en/17-services.png) |

The screenshots use the [local example profile](./examples/local.yaml), which contains only direct and reject rules. Bring your own profile to connect to a proxy server.

## Installation

Choose an installer from [GitHub Releases](https://github.com/coderlianggq/clash-verge-slint/releases/latest). All three packages include [Mihomo v1.19.35](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35). Use the release's `SHA256SUMS.txt` to verify your download.

| Platform | Filename ends in | Install |
| --- | --- | --- |
| Windows 10 or later · x64 | `Windows-x64-Setup.exe` | Choose English or Simplified Chinese in the installer. A desktop shortcut is selected by default. Approve the administrator prompt to install the on-demand TUN service. |
| macOS · Apple Silicon | `macOS-arm64.dmg` | Open the disk image and drag Clash Verge Slint into Applications. Launch it from there. |
| Linux · Ubuntu / Debian x86_64 | `linux-amd64.deb` | In the download directory, run `sudo apt install ./Clash-Verge-Slint-0.1.1-linux-amd64.deb`. |

If another client manages your system proxy or TUN device, turn those features off and exit that client before switching.

## Language

The app follows your system language by default. It uses Simplified Chinese for Chinese locales and English for all others. In [**Settings → App settings → Language**](./preview/en/09-language.png), choose **System**, **简体中文** or **English**. The window and tray menu switch immediately, and the choice persists across restarts. Profile and node names keep their original spelling.

## Quick start

1. Open **Profiles**. Paste a subscription URL or import a local YAML profile. To migrate from Clash Verge Rev, choose **Import from Rev** and select its `profiles.yaml`.
2. Start the core, open **Proxies**, expand a group and choose a node. You can test a single node or sort a group by latency.
3. Enable **System proxy** for compatible applications. To route just one application, point its HTTP or SOCKS proxy at `127.0.0.1:17897`. Linux system proxy integration uses GNOME settings.
4. For TUN routing, enable **TUN mode**. Windows starts the installed service on demand. macOS and Linux request system authorization for a temporary network helper. Turning TUN off restores the ordinary core. Existing connections may briefly reconnect.

Reopen the window from the tray or launch the application again. To stop the core and close the tray, choose **Quit** in Settings. A Linux desktop needs StatusNotifier support to show the tray icon and a polkit agent to display the TUN prompt.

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

Pushing a matching `vX.Y.Z` tag or running the [Release workflow](./.github/workflows/release.yml) from the default branch builds and tests all three installers, generates SHA-256 checksums and publishes a GitHub Release.

## Credits and license

Thanks to the contributors to [Clash Verge](https://github.com/zzzgydi/clash-verge), [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev), [Mihomo](https://github.com/MetaCubeX/mihomo), [Clash Verge Service IPC](https://github.com/clash-verge-rev/clash-verge-service-ipc) and [Slint](https://github.com/slint-ui/slint).

Clash Verge Slint is distributed under [GPL-3.0-only](./LICENSE). See [third-party notices](./NOTICE.md) for the sources of the bundled components, icons and upstream code.
