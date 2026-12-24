# Isolated app launch

English · [简体中文](#应用隔离启动)

Use this feature to launch a trusted desktop app with its own time zone, language preference and proxy settings. It leaves the computer’s clock and system settings alone. **This feature provides no security sandbox.** The program runs with your user permissions and can access your files and network.

1. Run Clash Verge Slint as a regular user and start Mihomo. Quit any existing copy of the target app, including its tray process.
2. In **Time zones → Isolated app launch**, select **Add app**. Choose a local Windows `.exe`, macOS `.app` bundle, or Linux executable such as an AppImage.
3. Choose **Use exit IP** to query [IP.SB](https://ip.sb/api/) through the mixed proxy port at launch. The provider sees the exit IP of that request. Rules may route the app’s own connections differently. Choose **Manual** to specify an IANA name such as `Asia/Tokyo` without this lookup.
4. Select **Launch**. Under **Language for this launch**, leave **System** selected or choose **English**. Select **Launch** again to confirm. Each new launch defaults to **System**. The Clash Verge Slint interface language is independent.
5. The time zone applies to the whole app instance. After changing nodes, time zone or language, quit the target app and launch it again. Removing a list entry leaves the program and its files intact.

For time zone changes by website, see the [browser extension](../extension/README.md) and [time zone guide](./time-zones.md). The extension leaves the browser language unchanged.

## Compatibility

- macOS requests a new instance through Launch Services. Linux starts the selected executable. Programs that read `TZ` can use the IANA zone, including seasonal changes. An app might reuse an existing process or use its own preferences.
- On Windows, compatible [C runtime](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/tzset) programs receive the current UTC offset, including daylight saving at launch. Relaunch after a seasonal clock change. Native Windows apps that query the [system time zone](https://learn.microsoft.com/en-us/windows/win32/api/timezoneapi/nf-timezoneapi-getdynamictimezoneinformation) may keep the host setting.
- Compatible Java programs receive the IANA name when `JAVA_TOOL_OPTIONS` is unset. Programs that ignore locale variables or lack English resources may keep their own language.
- Apps that honor proxy variables receive HTTP, HTTPS and SOCKS settings for the local mixed port. Localhost is excluded. Apps that ignore those variables may connect directly. Verify traffic in **Connections**. The launcher never changes the system proxy or TUN.
- Separate configuration, data, cache and temporary folders are offered under `isolated/` in the client data folder. The same executable path reuses these folders across launches. Apps using their own storage APIs can still share regular profiles, cookies and credentials. Close the app before manually cleaning these folders.

## 应用隔离启动

此功能为受信任的本机程序单独设置启动时区、语言偏好和代理环境，不调整电脑时钟或系统设置。**此功能不提供安全沙箱**。程序以当前用户权限运行，仍可访问个人文件和网络。

1. 以普通用户身份运行 Clash Verge Slint，启动 Mihomo。先退出目标程序，包括它的托盘进程。
2. 打开「时区 → 应用隔离启动」，点击「添加应用」。选择 Windows 本机 `.exe`、macOS `.app` 应用包，或 Linux 可执行文件（含 AppImage）。
3. 选择「跟随出口 IP」后，每次启动应用前，客户端会通过混合代理端口查询 [IP.SB](https://ip.sb/api/)。该服务能看到本次请求的出口 IP。规则分流可能让应用连接使用其他出口。选择「手动指定」可直接填写 `Asia/Tokyo` 等 IANA 时区名称，跳过此次查询。
4. 点击「启动」，在确认窗口的「本次启动语言」中保留「跟随系统」或选择「English」，再次点击「启动」。语言只对本次启动生效，下次默认「跟随系统」，与 Clash Verge Slint 的界面语言相互独立。
5. 时区作用于整个应用实例。更换节点、时区或语言后，请完全退出目标程序再从这里启动。移除列表项会保留程序和数据。

如需按网页切换时区，请参阅[浏览器扩展](../extension/README.md#简体中文)和[时区指南](./time-zones.md)。扩展不会更改浏览器语言。

### 兼容性

- macOS 通过系统启动服务请求新实例，Linux 直接启动所选程序。读取 `TZ` 的兼容程序可使用包含夏令时规则的 IANA 时区。单实例程序可能继续使用已有进程，部分程序有独立的偏好设置。
- Windows 上，兼容微软 C 运行库的程序使用启动时的 UTC 偏移量，已计入当时的夏令时。夏令时切换后需重新启动。直接调用系统时区接口的程序可能沿用系统时区。
- 若未预设 `JAVA_TOOL_OPTIONS`，兼容的 Java 程序会收到完整 IANA 时区名称。忽略语言环境变量或没有英文资源的程序可能沿用原有语言。
- 兼容代理环境变量的程序会收到指向本机混合端口的 HTTP、HTTPS 和 SOCKS 配置，本机回环地址除外。忽略代理环境变量的程序可能直连，请在「连接」页核对。启动器不会改动系统代理或虚拟网卡。
- 客户端数据目录的 `isolated/` 下按程序路径提供独立的配置、数据、缓存及临时目录。同一路径的程序再次启动时会复用这些目录。自行管理存储的应用仍可能共享原配置、Cookie 和登录凭据。手动清理目录前请先退出目标程序。
