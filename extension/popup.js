'use strict';
const api = globalThis.browser || chrome;
const firefox = typeof api.runtime.getBrowserInfo === 'function' ||
  !!api.runtime.getManifest().browser_specific_settings?.gecko;
const el = id => document.getElementById(id);
let tabId, cfg, result = {}, invalid = false;
const t = (zh, en) => cfg.language === 'zh' || (!cfg.language && /^zh\b/i.test(api.i18n.getUILanguage())) ? zh : en;

function render() {
  const status = !cfg.token ? 'unpaired' : !cfg.enabled ? 'disabled' : result.status;
  const messages = {
    unpaired: t('尚未配对', 'Not paired'),
    disabled: t('已暂停', 'Paused'),
    unchecked: t('尚未确认线路', 'Route not verified'),
    pending: t('正在确认线路…', 'Checking route…'),
    direct: t('直连 · 使用默认时区', 'Direct · Default time zone'),
    ok: t('已应用出口时区', 'Exit time zone applied'),
    display: t('已调整日期显示', 'Date formatting adjusted'),
    offline: t('客户端或内核未连接', 'App or core unavailable'),
    auth: t('配对码已失效', 'Pairing code rejected'),
    ambiguous: t('存在多条线路，未应用', 'Multiple routes detected'),
    blocked: t('浏览器限制，未能确认', 'Browser access unavailable'),
    skipped: t('此页面不适用', 'Not available on this page'),
    canceled: t('已断开，点击刷新恢复', 'Detached · Refresh to resume'),
    error: t('未能确认出口时区', 'Could not verify exit time zone'),
  };
  document.documentElement.lang = t('zh-CN', 'en');
  el('language').textContent = t('English', '简体中文');
  el('title').textContent = t('网页时区跟随出口', 'Follow the page’s exit zone');
  el('status').textContent = messages[status] || messages.unchecked;
  el('status').dataset.tone = ['ok','display'].includes(status) ? 'good' :
    ['blocked','offline','auth','ambiguous','error'].includes(status) ? 'warn' : '';
  el('zone').textContent = cfg.enabled && result.zone ? result.zone : '';
  el('follow').disabled = !cfg.token;
  el('follow').checked = !!cfg.enabled;
  el('refresh').disabled = !cfg.enabled || !Number.isInteger(tabId);
  el('refresh').title = t('重新检测此标签页', 'Check this tab again');
  el('refresh').setAttribute('aria-label', el('refresh').title);
  el('hint').textContent = !cfg.token ?
    t('在客户端「时区」中开启浏览器扩展并复制配对码。配对后自动启用。', 'Under Time zones in the app, enable the browser extension and copy the pairing code. Pairing enables time zone updates.') :
    status === 'auth' ? t('解除配对后输入新配对码。', 'Unpair and enter the new code.') :
    status === 'blocked' ? t('检查网站访问权限或调试器冲突，再刷新网页。', 'Check site permissions and debugger conflicts, then reload the page.') :
    t('仅按主页面线路匹配，已显示的时间可能需刷新页面。', 'Uses the main page route. Reload to refresh dates already displayed.');
  el('pair').hidden = !!cfg.token;
  el('pairTitle').textContent = t('配对码','Pairing code');
  el('token').placeholder = t('粘贴 64 位配对码', 'Paste the 64-character code');
  el('connect').textContent = t('配对并开启', 'Pair & enable');
  el('forget').hidden = !cfg.token;
  el('forget').textContent = t('解除配对', 'Unpair');
  el('error').hidden = !invalid;
  el('error').textContent = t('配对码应为 64 位十六进制字符。','Use a 64-character hexadecimal code.');
  el('scope').textContent =
    t('启用时将页面主机名、端口和浏览器类型发给本机客户端。客户端会经对应节点查询 IP.SB。', 'When enabled, sends the page host, port and browser family to the local app. The app checks IP.SB through the exit. ') +
    (firefox ? t('需允许网站访问。仅调整主页面的默认日期格式化时区，不会改变系统时钟。', 'Grant site access. Only the main page’s default date formatting changes.') :
      t('浏览器会显示调试提示。共享渲染进程的页面可能互相影响。', 'A debugging notice may appear. Pages sharing a renderer can affect each other.'));
}

async function poll(action = 'status') {
  if (!cfg) return;
  if (!cfg.enabled || !Number.isInteger(tabId)) result = {};
  else {
    try { result = await api.runtime.sendMessage({action, tabId}) || {}; }
    catch { result = {status: 'offline'}; }
  }
  render();
}
async function save(changes) {
  await api.storage.local.set(changes);
  Object.assign(cfg, changes);
  if (!changes.language) result = {};
  render();
}
el('pair').onsubmit = async e => {
  e.preventDefault();
  const token = el('token').value.trim().toLowerCase();
  invalid = !/^[0-9a-f]{64}$/.test(token);
  if (!invalid) {
    await save({token, enabled: true});
    el('token').value = '';
  }
  render();
};
el('forget').onclick = () => save({token: '', enabled: false});
el('follow').onchange = () => save({enabled: el('follow').checked});
el('language').onclick = () => save({language: t('en', 'zh')});
el('refresh').onclick = () => poll('check');
async function start() {
  cfg = await api.storage.local.get(['token','enabled','language']);
  const [active] = await api.tabs.query({active: true, currentWindow: true});
  tabId = active?.id;
  await poll();
  setInterval(() => poll(), 1200);
}
start();
