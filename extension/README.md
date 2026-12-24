# Clash Verge Slint browser companion

The companion asks the local desktop client which exit served the **main page**. It changes neither the computer’s time zone nor browser proxy settings. Both extensions ship in the desktop installer. You can load them offline. Start Mihomo and make sure your browser traffic reaches it before checking a page.

## Install and pair

1. Open **Home → Install browser extension** or use the button on **Time zones**. Select Chrome, Edge or Firefox and choose **Copy & open browser**. If the management page does not open, paste the copied address into the address bar and press Enter. **Copy only** works with a browser you already have open.
2. In the client, choose **Open folder and copy path**. Select the indicated item in the browser’s picker. On macOS, press **Command + Shift + G** in the picker and paste the path to reach the files inside the app. On Linux, use **Ctrl + L** in the GTK picker.
3. Grant the requested browser permissions. Go to **Time zones**, enable **Browser extension** and choose **Copy pairing code**. In the extension, paste the code and choose **Pair & enable**. Reset the code and pair again if you accidentally share it.
4. Visit an HTTP(S) site and inspect the extension status. After changing nodes, use the refresh icon to check immediately. Turning off the switch pauses updates and requests removal of active overrides. **Unpair** also clears the saved code.

| Browser | Management page | Load the included files |
| --- | --- | --- |
| [Chrome 125+](https://developer.chrome.com/docs/extensions/get-started/tutorial/hello-world) | `chrome://extensions/` | Enable **Developer mode**, click **Load unpacked** and select the **Chromium** folder. |
| [Edge 125+](https://learn.microsoft.com/en-us/microsoft-edge/extensions-chromium/getting-started/extension-sideloading) | `edge://extensions/` | Enable **Developer mode** and use **Load unpacked** with the **Chromium** folder. |
| [Firefox 140+](https://extensionworkshop.com/documentation/develop/temporary-installation-in-firefox/) | `about:debugging#/runtime/this-firefox` | Click **Load Temporary Add-on** and select **Firefox/manifest.json**. Repeat after restarting Firefox. |

**Upgrading from a standalone ZIP.** Pause the old copy before loading the bundled one. Pair the new copy and verify it before removing the old one. Keep the desktop app in its installed location. After an upgrade, reload the extension in the browser to use the updated files. A managed browser may restrict local extensions.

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

1. 打开「首页 → 安装浏览器扩展」或点击「时区」页的同名按钮。选择 Chrome、Edge 或 Firefox，点击「复制地址并打开浏览器」。若没有跳转到扩展管理页，将复制的地址粘贴到浏览器地址栏并回车。也可以点击「仅复制」，自己打开管理页。
2. 在客户端点击「打开目录并复制路径」。三端安装包均内置完整扩展，无需单独下载或解压。在浏览器的选择窗口中使用复制的路径。macOS 可按 **Command + Shift + G** 粘贴路径以进入应用包内部，Linux 的 GTK 文件选择器可按 **Ctrl + L**。
3. 在浏览器中完成加载并按需授权。进入客户端「时区」页，开启「浏览器扩展」，点击「复制配对码」。粘贴到浏览器扩展，点击「配对并开启」。请勿分享配对码，如有泄露请重置并重新配对。
4. 启动 Mihomo 并确保浏览器流量经过它。打开 HTTP(S) 网站查看扩展状态。切换节点后可点击刷新按钮立即复查。关闭扩展开关会暂停检测并尝试恢复默认时区，「解除配对」还会清除保存的配对码。

| 浏览器 | 管理页地址 | 加载方式 |
| --- | --- | --- |
| Chrome 125 及以上 | `chrome://extensions/` | 开启「开发者模式」，点击「加载已解压的扩展程序」，选择 **Chromium** 目录。 |
| Edge 125 及以上 | `edge://extensions/` | 开启「开发者模式」，点击「加载解压缩的扩展」，选择 **Chromium** 目录。 |
| Firefox 140 及以上 | `about:debugging#/runtime/this-firefox` | 选择「临时载入附加组件」，打开 **Firefox/manifest.json**。重启浏览器后需重新加载。 |

**从独立 ZIP 迁移时**，先暂停旧扩展，加载并配对内置版本，确认生效后再移除旧版本。请保留桌面应用的安装位置。升级桌面客户端后，在浏览器中重新加载扩展即可使用更新后的文件。组织管理的浏览器可能限制本地扩展。

扩展在导航、标签页激活和页面内路由变化时检测，并定期复查活动标签页及已应用时区的页面。只按主页面的主机名和端口匹配，不分别处理每个子请求。直连、无法确认线路和查询失败时尝试恢复默认时区。已关闭的连接可能无法识别。页面可能在检测完成前已显示日期，已有文本和缓存的格式化对象可能不会更新。共享渲染进程、浏览器限制或调试冲突可能影响结果。取消调试后，可点击扩展的刷新按钮恢复。移除扩展后，刷新页面即可立即清除 Firefox 的日期显示调整。

启用后，扩展将主机名、端口和浏览器类型发给本机客户端，不发送网址路径、查询参数、Cookie 或页面内容。客户端可能通过对应节点向 IP.SB 查询出口时区。配对码保存在本机扩展存储中，只发送给本机服务。系统时区、浏览器代理和网页语言均保持不变。
