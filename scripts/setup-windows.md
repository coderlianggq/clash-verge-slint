# Windows x64 安装程序

Clash Verge Slint 0.1.3 使用 NSIS 3.13 的标准 x86 Unicode 引导程序，主程序、Mihomo 和三个服务组件均为 x64。安装包和卸载程序以当前用户身份运行。注册或移除虚拟网卡服务时，Windows 会单独请求一次管理员授权。

安装向导启动时可以选择 English 或简体中文。卸载向导使用安装时保存的语言。应用本身默认跟随系统，在「设置 → Verge 设置 → 界面语言」中可以单独切换。

## 安装、升级与修复

1. 先关闭系统代理和虚拟网卡，从托盘退出 Clash Verge Slint。安装位置是 `%LOCALAPPDATA%\Programs\Verge Slint`。
2. 以当前用户身份运行 `Clash-Verge-Slint-0.1.3-Windows-x64-Setup.exe`。安装向导首页默认勾选「创建桌面快捷方式」。取消勾选会保留现有快捷方式，静默安装按默认选项执行。**请使用当前已具备管理员权限的 Windows 帐号批准 UAC。** 服务启动权限授予批准者的 SID。输入其他管理员帐号的凭据会导致当前用户无法按需启动服务。
3. 安装程序会检查当前用户有权启动 `clash_verge_service_slint`，并确认服务处于手动启动、已停止状态。服务仅在启用虚拟网卡时按需启动。安装程序不启动 Mihomo，不切换系统代理，也不调整原版 Clash Verge 的服务。
4. 取消授权或服务安装失败时，安装程序会提示未完成并返回非零退出码。仍可从开始菜单打开 Clash Verge Slint 使用普通代理功能。需要虚拟网卡时，重新运行安装包并按第 2 步批准即可修复。

桌面已存在同名文件时会保留原文件。卸载仅清理由安装程序创建且目标、参数和说明仍匹配的桌面快捷方式。

在 Windows 设置的“已安装的应用”或开始菜单中卸载。先按第 1 步退出程序。移除服务失败或取消授权时，会保留程序和卸载入口，可重新卸载或先修复。首次安装在服务工具启动前就拒绝授权的，卸载普通程序时无需再授权。卸载会保留 `%LOCALAPPDATA%\io.vergeslint.desktop` 内的订阅与设置，仅移除随附文件、快捷方式和匹配本安装路径的登录启动项。

## 安装后的时区功能

以普通用户身份启动客户端。系统代理和虚拟网卡开关直接执行操作，安装、修复和移除服务仍需按 Windows 提示授权。

- 安装包已包含两款[浏览器扩展](../extension/README.md#简体中文)，位于安装目录的 `extensions` 文件夹。点击「首页 → 安装浏览器扩展」，选择浏览器并按指引加载。浏览器权限由用户确认，配对码在[「时区」](../docs/time-zones.md#时区)中复制。
- 要为整个应用实例设置时区，打开[「应用隔离启动」](../docs/isolated.md#应用隔离启动)，添加本机 `.exe`，选择时区并点击「启动」。每次启动确认时可选「跟随系统」（默认）或「English」。直接读取 Windows 系统时区的应用可能仍显示原时区。

## 在 Windows 上构建

在项目根目录用 PowerShell 执行。准备 Python 3.9 或更高版本、Rust、Windows x64 工具链、PATH 中的 `makensis.exe` 和本地 Mihomo v1.19.35。使用新的输出目录，避免覆写上次打包的文件。使用预编译客户端时可设置 `VERGE_BIN` 以跳过主程序构建。

```powershell
$ErrorActionPreference = 'Stop'
$env:VERGE_MIHOMO = 'C:\build\verge-mihomo.exe'
# $env:VERGE_BIN = 'C:\build\verge-slint.exe'
$expected = 'c9fd94ddd922bbf0151d046f3b3db4f4be02da9f8bfc32cf288acde0cd507f27'
if ((Get-FileHash -LiteralPath $env:VERGE_MIHOMO -Algorithm SHA256).Hash -ne $expected) {
    throw 'Unexpected Mihomo binary'
}
.\scripts\package-windows.ps1 -OutDir "$PWD\dist"
$services = @('clash-verge-service', 'clash-verge-service-install', 'clash-verge-service-uninstall')
cargo build --release --locked --manifest-path .\vendor\service\Cargo.toml `
    --target-dir "$PWD\target-service" --features standalone,client `
    --bin clash-verge-service --bin clash-verge-service-install --bin clash-verge-service-uninstall
if ($LASTEXITCODE -ne 0) { throw 'Service build failed' }
$target = "$PWD\target-service"
if ($env:CARGO_BUILD_TARGET) { $target = Join-Path $target $env:CARGO_BUILD_TARGET }
foreach ($name in $services) {
    Copy-Item -LiteralPath "$target\release\$name.exe" -Destination "$PWD\dist\Clash Verge Slint"
}
makensis.exe /WX .\scripts\setup-windows.nsi
if ($LASTEXITCODE -ne 0) { throw 'Installer build failed' }
```

输出为 `dist\Clash-Verge-Slint-0.1.3-Windows-x64-Setup.exe`。请核验安装包来源和校验值后再授权。

## 使用已编译的程序

`PAYLOAD` 目录下直接放置 `verge-slint.exe`、`verge-mihomo.exe`、`clash-verge-service.exe`、`clash-verge-service-install.exe` 和 `clash-verge-service-uninstall.exe`。若手工准备载荷，还需执行 `python extension/package.py --bundle "<PAYLOAD>/extensions"`，在新的目录下生成两个完整扩展。后面三个文件必须从本项目的 `vendor/service` 构建，安装时会放入 `service\` 子目录。

```powershell
makensis.exe /WX "/DPAYLOAD=C:\build\Clash-Verge-Slint" "/DOUTPUT=C:\build\Clash-Verge-Slint-0.1.3-Windows-x64-Setup.exe" .\scripts\setup-windows.nsi
```

在 macOS 或 Linux 上也可将已编译好的 Windows 程序封装成安装包。

```sh
makensis -WX "-DPAYLOAD=$PWD/dist/Clash Verge Slint" \
  "-DOUTPUT=$PWD/dist/Clash-Verge-Slint-0.1.3-Windows-x64-Setup.exe" \
  scripts/setup-windows.nsi
```

安装器只向 Windows 提交本包临时解出的固定服务工具。安装参数固定为 `--install-service --install-core "$INSTDIR\verge-mihomo.exe" --sha256 <固定摘要>`，卸载工具无参数。NSIS 3.13 的 `ExecShellWait` 会丢弃子进程退出码，因此脚本通过 `ShellExecuteExW` 的 `runas` 动词启动工具，等候退出并检查返回码。此流程不下载或执行网络提供的命令。
