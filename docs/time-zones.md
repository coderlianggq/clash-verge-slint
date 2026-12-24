# Time zones

English · [简体中文](#时区)

Start Mihomo, then open **Time zones** in Clash Verge Slint. Neither option changes the computer’s time zone.

| Goal | Choose | Scope |
| --- | --- | --- |
| Use the exit serving a website | Browser extension | The main page of a tab, once its route is confirmed |
| Run a local program in one time zone | Isolated app launch | Every window and page of a compatible app instance, until it exits |

![Time zones in the desktop client](../preview/en/20-zones.png)

## Set up the browser extension

1. Download the [Chromium ZIP](https://github.com/coderlianggq/clash-verge-slint/releases/download/v0.1.2/Clash-Verge-Slint-0.1.2-Chromium.zip) for Chrome or Edge 125+, or the [Firefox ZIP](https://github.com/coderlianggq/clash-verge-slint/releases/download/v0.1.2/Clash-Verge-Slint-0.1.2-Firefox.zip) for Firefox 140+. Extract the file.
2. In Chrome or Edge, open `chrome://extensions` or `edge://extensions`, enable developer mode, choose **Load unpacked** and select the extracted folder. In Firefox, open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and select `manifest.json`. Repeat after restarting Firefox.
3. Make sure browser traffic reaches this Mihomo instance. In the desktop client, enable **Time zones → Browser extension**. Choose **Copy pairing code**, paste it into the extension popup and choose **Pair & enable**.
4. Open a site. Check the extension status and the desktop **Connections** page. If you change nodes, open a new connection to the page and use the extension’s refresh button. Existing connections may continue on the old node.

The local helper matches the main host and port against active connections, checking the browser family when process information is available. It checks the actual exit node used for the IP.SB lookup against the page route. Results are cached per node and provider for up to five minutes. A rotating exit can still use a different public IP for each request. A direct, ambiguous, closed or unverifiable connection causes the extension to request the browser default.

**Timing matters.** Early scripts may see the system or previous time zone. Existing text and cached formatters can retain earlier values. Chrome and Edge use debugger permission and may show a debugging notice. Shared renderers can limit independence between tabs. Firefox only adjusts the default time zone for new `Intl.DateTimeFormat` and `Date.toLocale*` calls on the main page. Website language and explicitly selected time zones are preserved. See [browser compatibility and permissions](../extension/README.md).

## Launch a desktop app

1. Quit the target app, including any tray process. Run Clash Verge Slint as a regular user. Choose **Add app** and select a trusted local executable or macOS app bundle.
2. Choose **Use exit IP** to query IP.SB through the current mixed proxy port, or **Manual** to enter an IANA name such as `Asia/Tokyo`. Rules can route an app’s other destinations differently.
3. Choose **Launch**. The confirmation explains that all windows and pages of this instance share one time zone. Choose **System** (default) or **English** for this launch and confirm. Each launch starts with **System** selected. Relaunch the target app after changing nodes.

Programs may ignore the supplied environment or reuse an existing instance. This does not provide a security sandbox. Check [platform-specific behavior](./isolated.md) before relying on the app’s settings.

## Privacy and troubleshooting

- The opt-in listener uses `127.0.0.1:17987`. The extension sends the browser family, main host and port with the pairing code. It does not send the full URL, page contents or site cookies. The pairing code cannot launch apps or manage Mihomo. Keep it private. Use **Reset code** and pair again if necessary.
- The client may add a tagged IP.SB rule to the temporary runtime configuration to route a lookup through a specific exit. It preserves the source profile. The lookup sends no page host to IP.SB. The service sees the public IP of the lookup. The browser helper is off by default.
- If the helper cannot listen, check for a port conflict. If the extension reports an unknown route, check **Connections**, reload the site and retry. Close any conflicting debugger. Pause or unpair in the extension to remove overrides.

---

# 时区

启动 Mihomo 后打开「时区」。浏览器扩展按主页面的实际连接匹配出口，隔离启动为整个应用实例指定一个时区。两种方式都保留电脑的系统时区。

## 配对浏览器扩展

1. Chrome 或 Edge 125 及以上下载 [Chromium ZIP](https://github.com/coderlianggq/clash-verge-slint/releases/download/v0.1.2/Clash-Verge-Slint-0.1.2-Chromium.zip)，Firefox 140 及以上下载 [Firefox ZIP](https://github.com/coderlianggq/clash-verge-slint/releases/download/v0.1.2/Clash-Verge-Slint-0.1.2-Firefox.zip)，下载后解压。
2. Chrome 或 Edge 打开 `chrome://extensions` 或 `edge://extensions`，开启「开发者模式」，选择「加载已解压的扩展程序」，选中解压目录。Firefox 打开 `about:debugging#/runtime/this-firefox`，选择「临时载入附加组件」，选中 `manifest.json`。重启 Firefox 后需重新加载。
3. 确认浏览器流量经过本客户端的 Mihomo。开启「时区 → 浏览器扩展」，点击「复制配对码」，粘贴到扩展弹窗并选择「配对并开启」。
4. 打开网站，在扩展中查看状态，在客户端「连接」页核对线路。切换节点后，旧连接可能仍走原节点，可重新连接网站并点击扩展内的刷新按钮。

客户端按主页面的主机名和端口查找活动连接，有进程信息时也会核对浏览器类型。客户端核对时区查询与网页的实际出口节点，按节点和供应商缓存结果，最长五分钟。同一节点如果轮换公网 IP，两次请求的实际 IP 可能不同。直连、线路冲突、连接已关闭或无法核实时，扩展会尝试恢复默认时区。

**页面最早执行的脚本可能读到系统时区或上一个时区**，已生成的日期文本和缓存的格式化对象可能保留原有结果。Chrome 和 Edge 使用调试权限，浏览器可能显示调试提示，共享渲染进程也可能影响不同标签页的独立性。Firefox 仅调整主页面新建的 `Intl.DateTimeFormat` 和 `Date.toLocale*` 的默认时区。保留网页语言和网页明确指定的时区。详见[扩展说明](../extension/README.md#简体中文)。

## 隔离启动普通应用

1. 先完全退出目标应用，包括托盘进程。以普通用户身份运行 Clash Verge Slint，点击「添加应用」，选择可信的本地程序或 macOS 应用包。
2. 「跟随出口 IP」会在启动前通过当前混合代理端口向 IP.SB 查询时区。分流规则可能让应用访问其他地址时使用不同出口。也可选择「手动指定」，填写 `Asia/Tokyo` 等 IANA 时区名称。
3. 点击「启动」，确认框会提示**整个应用实例的所有窗口和页面共用一个时区**。选择「跟随系统」或「English」后确认。每次打开确认框都默认「跟随系统」。更换节点后请退出目标应用再重新启动。

部分应用会忽略启动参数或复用已有进程。隔离启动不提供安全沙箱。请参阅[三端兼容性说明](./isolated.md#应用隔离启动)。

## 隐私与排查

- 浏览器联动默认关闭。开启后，扩展通过配对码访问本机 `127.0.0.1:17987`，只发送浏览器类型、主机名和端口，不发送完整网址、网页内容或站点 Cookie。配对码无法启动应用或操作内核。请妥善保管，泄露后点击「重置配对码」并重新配对。
- 客户端可在临时运行配置中为带有专用标记的 IP.SB 查询添加分流规则，原始订阅保持不变。查询不向 IP.SB 发送网页域名，该服务可见查询请求的公网出口 IP。
- 无法监听时，请检查端口冲突。线路未确认时，请查看「连接」页、重新加载网站并重试。调试冲突时请关闭其他调试会话。暂停扩展或解除配对可请求恢复浏览器默认时区。
