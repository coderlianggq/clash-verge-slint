# Clash Verge Slint browser companion

The companion asks the local desktop client which exit served the **main page**. It changes neither the computer’s time zone nor browser proxy settings. Start Mihomo and make sure browser traffic reaches it before pairing.

## Install and pair

1. Get the browser ZIP matching your desktop release from [GitHub Releases](https://github.com/coderlianggq/clash-verge-slint/releases/latest). Extract it to a folder you keep.
2. **Chrome or Edge 125+** — open `chrome://extensions` or `edge://extensions`, enable Developer mode, choose **Load unpacked**, and select the extracted Chromium folder containing `manifest.json`. Chromium uses the browser’s debugger permission to apply a time zone. A debugging notification may appear.
3. **Firefox 140+** — open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on**, and select `manifest.json` in the Firefox folder. Grant access to the relevant sites and the local client when prompted. Temporary add-ons need to be loaded again after restarting Firefox. This version adjusts date formatting only.
4. In Clash Verge Slint, open **Time zones**, enable **Browser extension** and choose **Copy pairing code**. Paste it into the extension and choose **Pair & enable**. Treat the code as a local credential. If disclosed, reset it in the client and pair again.
5. Visit an HTTP(S) site and inspect the extension status. When you change nodes, open the popup and click the refresh icon to check immediately. Turning off the switch pauses updates and requests removal of active overrides. **Unpair** also clears the saved code.

## What to expect

- Navigation, tab activation and route changes on single-page sites trigger checks. The extension periodically rechecks active tabs and tabs with an applied zone. Browser scheduling can delay checks. A route that has already closed may be impossible to identify. A direct connection, an unconfirmed route or a failed lookup causes the extension to request the default time zone.
- A document may load before its route is known. Existing date strings and cached formatters can retain their original values. Embedded frames, workers, private windows, browser settings and restricted pages are outside the guarantee. One page may contact many destinations. Only its top-level host and port are considered.
- Chromium applies [time zone emulation](https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride) through the [debugger API](https://developer.chrome.com/docs/extensions/reference/api/debugger). Shared renderers, other debuggers and managed browser policies can prevent independent time zones. If you dismiss the debugger, use the popup refresh button to resume on that tab.
- Firefox uses the [scripting API](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/API/scripting/executeScript) to set the default zone for new `Intl.DateTimeFormat` formatters and `Date.toLocale*` calls in the top-level document. Explicit time zones are preserved. This does not change Date getters, the native clock or worker contexts. A page may modify or block the formatting helper. Reload the page after removing the extension to discard changes immediately.

## Privacy

The enabled extension sends the main host, port and browser family to the desktop helper at `127.0.0.1:17987`. It sends no URL paths, queries, cookies, page content or credentials from sites. The app may query IP.SB through the proxy exit to identify its time zone. The pairing code is saved in local extension storage and sent only to the loopback helper. No page receives the pairing code or the Mihomo controller secret. The extension keeps tab status and resolved zones in session storage. The popup language follows the browser by default and can be switched manually without changing website languages.

## Build and test

From the repository root, use Python 3 and Node.js 20 or later.

```sh
python3 extension/package.py --out dist
node --test extension/tests/*.test.mjs
```

The build creates separate Chromium and Firefox ZIPs with the version from `Cargo.toml`. The tests run against local WebExtension API doubles, without contacting sites or using personal browser profiles.

---

## 简体中文

1. 下载与客户端版本对应的扩展 ZIP 并解压，保留解压目录。
2. **Chrome / Edge 125 及以上**　打开 `chrome://extensions` 或 `edge://extensions`，开启「开发者模式」，点击「加载已解压的扩展程序」，选择包含 `manifest.json` 的 Chromium 目录。扩展通过调试权限设置时区，浏览器可能显示调试提示。
3. **Firefox 140 及以上**　打开 `about:debugging#/runtime/this-firefox`，点击「临时载入附加组件」，选择 Firefox 目录中的 `manifest.json`。允许访问对应网站及本机客户端，重启浏览器后需要重新载入。Firefox 版仅调整主页面默认的日期格式化时区，无法改变原生时钟或 Date 的各类取值方法。
4. 启动 Mihomo 并确保浏览器流量经过它。在客户端「时区」中开启「浏览器扩展」，点击「复制配对码」，粘贴到扩展并点击「配对并开启」。请勿分享配对码。如有泄露，请在客户端重置配对码并重新配对。
5. 打开 HTTP(S) 网站，查看扩展状态。切换节点后可点击扩展中的刷新按钮立即复查。关闭开关会暂停检测并尝试恢复默认时区，「解除配对」还会清除保存的配对码。

扩展在导航、标签页激活和页面内路由变化时检测，并定期复查活动标签页及已应用时区的页面。只按主页面的主机名和端口匹配，不分别处理每个子请求。直连、无法确认线路和查询失败时尝试恢复默认时区。已关闭的连接可能无法识别。页面可能在检测完成前已显示日期，已有文本和缓存的格式化对象可能不会更新。共享渲染进程、浏览器限制或调试冲突可能影响结果。取消调试后，可点击扩展的刷新按钮恢复。移除扩展后，刷新页面即可立即清除 Firefox 的日期显示调整。

启用后，扩展将主机名、端口和浏览器类型发给本机客户端，不发送网址路径、查询参数、Cookie 或页面内容。客户端可能通过对应节点向 IP.SB 查询出口时区。配对码保存在本机扩展存储中，只发送给本机服务。系统时区、浏览器代理和网页语言均保持不变。
