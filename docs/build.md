# 构建 Clash Verge Slint

使用 Rust 1.100.1 和仓库中的锁文件。Windows 需要 x64 MSVC 工具链与 Windows SDK，macOS 需要 Apple Silicon 和 Xcode Command Line Tools。下载脚本依赖 Python 3 与 curl。三端打包还需要 Python 3.9 或更高版本生成内置扩展。构建桌面 UI 无需 Node.js 或 WebView2。

## 编译与测试

```sh
cargo build --release --locked
cargo test --workspace --release --locked
```

主程序的内部文件名为 `verge-slint`。默认配置目录、新旧客户端的共存限制和系统代理恢复方式见[使用指南](./guide.md)。本地调试时可将 `VERGE_DATA_DIR` 指向单独的测试目录。Windows 按需服务只接受随附内核和默认数据目录。

### macOS arm64

```sh
python3 scripts/fetch-mihomo.py macos-arm64
export VERGE_MIHOMO="$PWD/target/mihomo/verge-mihomo"
cargo test --release --locked --test real_mihomo -- --ignored --skip isolated_linux_tun_cycle --test-threads=1
python3 -m venv target/dmgbuild
source target/dmgbuild/bin/activate
python -m pip install dmgbuild==1.6.5
bash scripts/package-mac.sh
bash scripts/package-dmg.sh
```

输出为 `dist/Clash Verge Slint.app` 和同目录的 DMG。打包脚本先生成随附网卡助手并将 SHA-256 写入客户端，创建镜像前再次核验。重复打包时指定新的 `OUT_DIR`。运行 `bash scripts/check-ui.sh` 可在本机进行窗口验收，测试配置只有本地直连节点。验收构建会拦截系统代理、TUN 和自启操作，发布时不要启用 `qa` 特性。

### Linux amd64

发布流程使用 Ubuntu 22.04 x86_64。请先安装桌面和打包依赖，完整清单见 [Release 工作流](../.github/workflows/release.yml)。

```sh
sudo apt install build-essential pkg-config dpkg-dev desktop-file-utils libssl-dev libglib2.0-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libfontconfig1-dev libx11-xcb-dev libxdo-dev libayatana-appindicator3-dev gsettings-desktop-schemas
python3 scripts/fetch-mihomo.py linux-x64
export VERGE_MIHOMO="$PWD/target/mihomo/verge-mihomo"
cargo test --workspace --release --locked
cargo test --release --locked --test real_mihomo -- --ignored --skip isolated_linux_tun_cycle --test-threads=1
bash scripts/package-linux.sh
```

安装包位于 `dist/`。网卡助手由安装包放到 `/usr/lib/clash-verge-slint/verge-tun`。Linux CI 在临时网络命名空间里单独验证网卡与路由的创建和回收。

### Windows x64

```powershell
python scripts/fetch-mihomo.py windows-x64
$env:VERGE_MIHOMO = "$PWD\target\mihomo\verge-mihomo.exe"
```

继续执行 [Windows 构建步骤](../scripts/setup-windows.md#在-windows-上构建)，将示例中的内核路径替换为上面下载的文件。完整安装包包括桌面程序、Mihomo、服务及安装和卸载服务的辅助程序。普通开发运行可使用 `cargo run --release --locked`。测试按需服务时需使用完整安装包，并移除调试用的内核路径覆盖。

## 浏览器扩展

三个打包脚本使用 `extension/package.py --bundle` 生成同一份文件清单。Windows 和 Linux 以可执行文件所在目录为基准读取 `extensions`，macOS 使用 `Contents/Resources/extensions`。开发时可以在编译后执行 `python3 extension/package.py --bundle target/release/extensions`。传入新的目标目录，避免改动其他副本。

安装 Node.js 20 或更高版本和 Python 3.9 或更高版本。在仓库根目录运行以下命令，分别生成 Chromium 和 Firefox 的 ZIP 文件，再核对开发目录中的两个内置扩展。安装步骤见[时区指南](./time-zones.md#时区)。

```sh
node --test extension/tests/*.test.mjs
python3 extension/package.py --out dist
bundle=$(mktemp -d)/extensions
python3 extension/package.py --bundle "$bundle"
python3 extension/package.py --out dist --verify-bundle "$bundle"
```

## 目录

| 路径 | 用途 |
| --- | --- |
| `ui/`、`assets/` | Slint 窗口、托盘、图标与主题 |
| `src/main.rs`、`src/bridge.rs` | 进程入口和面板通信 |
| `src/controller.rs`、`src/engine.rs`、`src/mihomo.rs` | 后台任务、内核生命周期及控制接口 |
| `src/profiles.rs`、`crates/` | 配置、订阅与服务检测 |
| `src/elevation.rs`、`src/tun_config.rs`、`vendor/service/` | Windows 服务、权限与 TUN 配置 |
| `src/elevation_unix.rs`、`src/bin/verge-tun.rs`、`src/tun_device.rs`、`src/tun_ipc.rs` | macOS 和 Linux 按需授权、设备传递与路由管理 |
| `src/browser_setup.rs`、`src/zones.rs`、`src/isolated.rs`、`extension/` | 本机配对、出口时区识别、应用隔离启动与浏览器扩展 |
| `tests/real_mihomo.rs` | 本地回环与配置切换集成测试 |

## 自动发行

1. 更新根目录 `Cargo.toml` 的版本以及 `scripts/setup-windows.nsi` 中的 `VERSION`，运行 Cargo 刷新锁文件并完成测试。
2. 在 `docs/releases/vX.Y.Z.md` 添加包含 `## What's new` 和 `## 更新内容` 两个标题的双语版本说明，将更改提交到默认分支。
3. 在该提交创建并推送 `vX.Y.Z` 标签。也可以在默认分支手动运行 [Release 工作流](../.github/workflows/release.yml)。

三个平台构建完成后，工作流会核对每个安装包内置的扩展与独立 ZIP 文件内容一致，生成 SHA-256 校验文件、检查标签指向的提交并发布三个安装包和两个扩展。工作流使用仓库内置的 GitHub 令牌。仅发布步骤需要写权限。
