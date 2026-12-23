# 代码与资源来源

Clash Verge Slint 是独立维护的社区项目。主项目采用 [GNU GPL v3.0](./LICENSE)。以下组件保留各自的许可证及原作者署名。

| 项目 | 版本或来源 | 在本仓库中的用途 |
| --- | --- | --- |
| [Clash Verge](https://github.com/zzzgydi/clash-verge) | 原始项目 | 交互与界面设计来源 |
| [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev/tree/v2.6.0) | v2.6.0，GPL-3.0 | 订阅解析、服务检测、配置迁移、部分 Windows 服务身份逻辑、导航图标和猫头图形。已适配 Slint 并重新配色。 |
| [Clash Verge Service IPC](https://github.com/clash-verge-rev/clash-verge-service-ipc/tree/v2.8.2) | v2.8.2，[许可证](./vendor/service/LICENSE) | [Windows 服务源码](./vendor/service)，定制服务名、按需启动、用户权限、会话回收与安装逻辑 |
| [kode-bridge](https://github.com/KodeBarinn/kode-bridge) | 0.6.1，[Apache-2.0](./vendor/kode-bridge/Licence) | [进程通信](./vendor/kode-bridge)，随仓库提供构建所需的源码 |
| [tracing-estuary](https://github.com/Tunglies/tracing-estuary/tree/14c3a1e98a21f19b70a92cbe9a7a731cdfea612d) | [MIT](./vendor/tracing-estuary/LICENSE-MIT) 或 [Apache-2.0](./vendor/tracing-estuary/LICENSE-APACHE) | [日志组件](./vendor/tracing-estuary) |
| [Slint](https://github.com/slint-ui/slint/tree/v1.19.1) | 1.19.1 | 使用 GPL-3.0 许可选项构建窗口和托盘 |
| [Mihomo](https://github.com/MetaCubeX/mihomo/tree/v1.19.35) | v1.19.35，[上游源代码归档](https://github.com/MetaCubeX/mihomo/archive/refs/tags/v1.19.35.tar.gz) | 安装包内独立运行的代理内核。构建脚本从[官方发行页](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35)下载二进制并校验摘要。 |

本项目的 [Cargo.lock](./Cargo.lock) 和[服务锁文件](./vendor/service/Cargo.lock)记录 Rust 依赖的精确版本。内核文件及上游压缩包的校验值见 [fetch-mihomo.py](./scripts/fetch-mihomo.py)。
