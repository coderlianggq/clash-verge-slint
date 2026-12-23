# 构建 Clash Verge Slint

使用 Rust 1.100.1 和仓库中的锁文件。Windows 需要 x64 MSVC 工具链与 Windows SDK，macOS 需要 Apple Silicon 和 Xcode Command Line Tools。下载脚本依赖 Python 3 与 curl。构建桌面 UI 无需 Node.js 或 WebView2。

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
cargo test --release --locked --test real_mihomo -- --ignored --test-threads=1
python3 -m venv target/dmgbuild
source target/dmgbuild/bin/activate
python -m pip install dmgbuild==1.6.5
bash scripts/package-mac.sh
bash scripts/package-dmg.sh
```

输出为 `dist/Clash Verge Slint.app` 和同目录的 DMG。脚本在创建镜像前检查架构和本地签名。重复打包时指定新的 `OUT_DIR`。运行 `bash scripts/check-ui.sh` 可在本机进行窗口验收，测试配置只有本地直连节点。验收构建会拦截系统代理、TUN 和自启操作，发布时不要启用 `qa` 特性。

### Windows x64

```powershell
python scripts/fetch-mihomo.py windows-x64
$env:VERGE_MIHOMO = "$PWD\target\mihomo\verge-mihomo.exe"
```

继续执行 [Windows 构建步骤](../scripts/setup-windows.md#在-windows-上构建)，将示例中的内核路径替换为上面下载的文件。完整安装包包括桌面程序、Mihomo、服务及安装和卸载服务的辅助程序。普通开发运行可使用 `cargo run --release --locked`。测试按需服务时需使用完整安装包，并移除调试用的内核路径覆盖。

## 目录

| 路径 | 用途 |
| --- | --- |
| `ui/`、`assets/` | Slint 窗口、托盘、图标与主题 |
| `src/main.rs`、`src/bridge.rs` | 进程入口和面板通信 |
| `src/controller.rs`、`src/engine.rs`、`src/mihomo.rs` | 后台任务、内核生命周期及控制接口 |
| `src/profiles.rs`、`crates/` | 配置、订阅与服务检测 |
| `src/elevation.rs`、`src/tun_config.rs`、`vendor/service/` | Windows 服务、权限与 TUN 配置 |
| `tests/real_mihomo.rs` | 本地回环与配置切换集成测试 |

## 自动发行

1. 更新根目录 `Cargo.toml` 的版本以及 `scripts/setup-windows.nsi` 中的 `VERSION`，运行 Cargo 刷新锁文件并完成测试。
2. 在 `docs/releases/vX.Y.Z.md` 添加版本说明，将更改提交到默认分支。
3. 在该提交创建并推送 `vX.Y.Z` 标签。也可以在默认分支手动运行 [Release 工作流](../.github/workflows/release.yml)。

两个平台构建完成后，工作流会生成 SHA-256 校验文件、检查标签指向的提交并发布安装包。工作流使用仓库内置的 GitHub 令牌。仅发布步骤需要写权限。
