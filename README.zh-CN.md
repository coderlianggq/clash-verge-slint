<h1 align="center">
  <img src="./assets/128x128.png" width="108" alt="Clash Verge Slint" />
  <br />
  Clash Verge Slint
</h1>

<p align="center">
  <a href="./README.md">English</a> · <strong>简体中文</strong>
</p>

<p align="center">
  用 Rust 和 Slint 编写的 Mihomo 桌面客户端，支持 Windows、macOS 和 Linux。
</p>

<p align="center">
  <a href="https://github.com/coderlianggq/clash-verge-slint/releases/latest"><strong>下载最新版</strong></a>
  · <a href="./docs/guide.md">使用指南</a>
  · <a href="./docs/build.md">从源码构建</a>
  · <a href="https://github.com/coderlianggq/clash-verge-slint/issues">反馈问题</a>
</p>

<p align="center">
  原版 <a href="https://github.com/zzzgydi/clash-verge">Clash Verge</a>
  · 续作 <a href="https://github.com/clash-verge-rev/clash-verge-rev">Clash Verge Rev</a>
</p>

Clash Verge Slint 是基于 Clash Verge Rev 的独立社区项目。它保留了熟悉的代理组、订阅和规则页面，使用 Slint 原生界面，无需 WebView2。关闭窗口时，界面进程会退出，托盘和正在使用的代理内核继续运行。

## 界面预览

| 深色 · 首页 | 浅色 · 首页 |
| :---: | :---: |
| [![深色首页](./preview/13-dark.png)](./preview/13-dark.png) | [![浅色首页](./preview/13-light.png)](./preview/13-light.png) |
| **代理组与节点** | **服务解锁测试** |
| [![代理节点](./preview/06-nodes.png)](./preview/06-nodes.png) | [![服务测试](./preview/17-services.png)](./preview/17-services.png) |

截图使用[本地示例配置](./examples/local.yaml)。示例只有直连与拒绝规则，不包含代理服务器。

## 下载安装

从 [GitHub Releases](https://github.com/coderlianggq/clash-verge-slint/releases/latest) 获取对应平台的安装包。三个安装包均内置 [Mihomo v1.19.35](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35)。

| 平台 | 选择文件 | 安装方法 |
| --- | --- | --- |
| Windows 10 及以上 · x64 | `Windows-x64-Setup.exe` 结尾 | 退出旧版后运行安装向导。默认创建桌面快捷方式。安装 TUN 服务时需要管理员授权。 |
| macOS · Apple Silicon | `macOS-arm64.dmg` 结尾 | 打开镜像，将 Clash Verge Slint 拖入「应用程序」。 |
| Linux · Ubuntu / Debian x86_64 | `linux-amd64.deb` 结尾 | 在下载目录运行 `sudo apt install ./Clash-Verge-Slint-0.1.1-linux-amd64.deb`。 |

下载后可使用发布页的 `SHA256SUMS.txt` 核对安装包。Linux 桌面集成及各平台的授权方式见[使用指南](./docs/guide.md)。

## 界面语言

默认跟随系统，中文系统显示简体中文，其他系统显示英文。在[「设置 → Verge 设置 → 界面语言」](./preview/09-language.png)选择「跟随系统」「简体中文」或「English」，主窗口和托盘菜单立即切换，重启后保留选择。订阅和节点名称保持原样。Windows 安装向导的语言可以单独选择。

## 第一次使用

1. 在「订阅」中粘贴订阅地址或导入本地 YAML。使用过 Clash Verge Rev 的用户也可以选择「迁移原版配置」，打开原配置目录中的 `profiles.yaml`。
2. 点击「启动」，在「代理」中展开代理组，选择节点或进行延迟测试。
3. 按需打开「系统代理」。只想让某个应用使用代理时，可把它的 HTTP 或 SOCKS 代理指向 `127.0.0.1:17897`。

三端都可以在首页或设置中开启「虚拟网卡模式」。Windows 在安装时授权，按需启动 TUN 服务。macOS 和 Linux 在开启 TUN 时申请系统授权，使用临时网卡助手。关闭 TUN 后恢复普通内核。

## 功能

- **首页**　查看流量曲线、连接数、内核内存和规则数，按需测试网站或查询出口 IP。
- **节点**　分组卡片展示当前选择和延迟，支持搜索、单节点测速、整组测速与延迟排序。
- **配置**　支持本地 YAML、远程订阅、定时更新、编辑配置副本和导入原版索引。
- **诊断**　查看连接、规则、日志及代理集合，按需测试 13 项服务的可用性。
- **桌面集成**　托盘切换节点与代理模式、登录自启、静默启动。界面主题默认跟随系统，可手动选择浅色或深色。

更多细节见[使用指南](./docs/guide.md)与[验证记录](./VALIDATION.md)。脚本和 Merge 增强链、WebDAV 同步及内核在线更新暂未实现。

## 开发与发行

安装 Rust 工具链后，可使用以下命令编译客户端并运行单元测试。

```sh
cargo build --release --locked
cargo test --workspace --release --locked
```

运行代理功能需要随附内核。请参阅[构建指南](./docs/build.md)和 [Windows 安装器说明](./scripts/setup-windows.md)。推送与项目版本一致的 `vX.Y.Z` 标签后，[GitHub Actions](./.github/workflows/release.yml) 会构建三个平台的安装包，生成校验文件并发布 Release。

## 致谢与许可

感谢 [Clash Verge](https://github.com/zzzgydi/clash-verge)、[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)、[Mihomo](https://github.com/MetaCubeX/mihomo)、[Clash Verge Service IPC](https://github.com/clash-verge-rev/clash-verge-service-ipc) 和 [Slint](https://github.com/slint-ui/slint) 的开发者与贡献者。

本项目以 [GPL-3.0-only](./LICENSE) 发布。上游代码、图标、服务组件及内核的来源见[第三方组件说明](./NOTICE.md)。
