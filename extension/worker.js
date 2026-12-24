// The only local capability is resolving a top-level HTTP(S) host + port.
// Navigation generations reject stale answers. Mutating a given tab is serial.
const endpoint = 'http://127.0.0.1:17987/v1/zone';
const alarm = 'refresh-zones';
const jobs = new Map();
const lanes = new Map();
const suppressed = new Set();
const canceledKey = id => 'canceled-' + id;
const validKey = key => typeof key === 'string' && /^[0-9a-f]{64}$/.test(key);
const ui = api.runtime.getURL('popup.html');

function siteOf(raw) {
  try {
    const u = new URL(raw);
    if (!['http:', 'https:'].includes(u.protocol)) return null;
    const host = u.hostname.toLowerCase().replace(/\.$/, '');
    const port = Number(u.port || (u.protocol === 'https:' ? 443 : 80));
    if (!host || !port || host === 'localhost' || host.endsWith('.localhost') ||
        /^127\./.test(host) || host === '[::1]') return null;
    return {host, port};
  } catch {
    return null;
  }
}

function classify(data) {
  const {status, zone} = data || {};
  if (['pending', 'direct', 'ambiguous', 'offline'].includes(status)) return {status};
  if (status === 'ok' && typeof zone === 'string' &&
      /^[A-Za-z][\w.+/-]{0,95}$/.test(zone)) {
    try {
      new Intl.DateTimeFormat('en', {timeZone: zone});
      return {status, zone};
    } catch {}
  }
  return {status: 'error'};
}

async function resolveSite(site, token, signal) {
  if (!site || !validKey(token)) return {status: 'disabled'};
  try {
    const response = await fetch(endpoint, {
      method: 'POST', redirect: 'error', credentials: 'omit', cache: 'no-store',
      referrerPolicy: 'no-referrer', signal,
      headers: {'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json'},
      body: JSON.stringify({host: site.host, port: site.port, browser: platform}),
    });
    if ([401, 403].includes(response.status)) return {status: 'auth'};
    if (!response.ok) return {status: 'error'};
    return classify(await response.json());
  } catch {
    return {status: 'offline'};
  }
}

function serial(id, task) {
  const next = (lanes.get(id) || Promise.resolve()).then(task, task);
  lanes.set(id, next);
  return next.finally(() => { if (lanes.get(id) === next) lanes.delete(id); });
}

function cancel(id) {
  const job = jobs.get(id);
  if (job) {
    clearTimeout(job.timer);
    job.abort?.abort();
    jobs.delete(id);
  }
}

const sessionKey = id => 'tab-' + id;
async function remember(id, result) {
  // Retain only status/zone across MV3 worker sleep, never browsing history.
  await api.storage.session.set({[sessionKey(id)]: result});
}
async function readStatus(id) {
  return (await api.storage.session.get(sessionKey(id)))[sessionKey(id)] || {status: 'unchecked'};
}
async function clearTab(id, status) {
  cancel(id);
  await serial(id, async () => {
    const prev = (await readStatus(id)).status;
    if (prev === 'display' || prev === 'ok' || prev === 'blocked') {
      try { await releaseZone(id); } catch { if (status) status = 'blocked'; }
    }
    if (status) await remember(id, {status});
    else await api.storage.session.remove(sessionKey(id));
  });
}
function cancelTab(id) {
  suppressed.add(id);
  void api.storage.session.set({[canceledKey(id)]: true});
  cancel(id);
  void serial(id, () => remember(id, {status: 'canceled'}));
}

async function update(id, job, result) {
  await serial(id, async () => {
    if (jobs.get(id) !== job) return;
    const previous = await readStatus(id);
    if (jobs.get(id) !== job) return;
    try {
      if (result.status === 'ok') {
        const tab = await api.tabs.get(id);
        const site = siteOf(tab.url);
        if (jobs.get(id) !== job) return;
        if (!site || site.host !== job.site.host || site.port !== job.site.port || tab.incognito) {
          result = {status: 'unchecked'};
        } else {
          await applyZone(id, result.zone);
          result = {status: appliedStatus, zone: result.zone};
        }
      }
      if (!result.zone && ['display','ok','blocked'].includes(previous.status)) await releaseZone(id);
    } catch {
      try { await releaseZone(id); } catch {}
      result = {status: 'blocked'};
    }
    // An in-flight apply can finish during a navigation. The next queued task
    // must never inherit its override.
    if (jobs.get(id) !== job) {
      if (result.zone) { try { await releaseZone(id); } catch {} }
      return;
    }
    await remember(id, result);
  });
}

// Leave connection capacity for other browser profiles using the same helper.
// A suspended tab or a second navigation can invalidate a queued lookup.
const queued = [];
let activeLookups = 0;
const retries = [450, 1200, 3000];
async function lookUp(id, job, attempt = 0) {
  if (jobs.get(id) !== job) return;
  if (activeLookups < 4) activeLookups++;
  else await new Promise(resolve => queued.push(resolve));
  let result;
  try {
    if (jobs.get(id) !== job) return;
    const controller = new AbortController();
    job.abort = controller;
    const timer = setTimeout(() => controller.abort(), 8000);
    try {
      result = await resolveSite(job.site, job.token, controller.signal);
    } finally {
      clearTimeout(timer);
    }
  } finally {
    if (queued.length) queued.shift()();
    else activeLookups--;
  }
  if (jobs.get(id) !== job) return;
  if (result.status === 'pending' && attempt >= retries.length) result = {status: 'unchecked'};
  await update(id, job, result);
  if (jobs.get(id) !== job) return;
  if (result.status === 'pending') {
    job.timer = setTimeout(() => lookUp(id, job, attempt + 1), retries[attempt]);
  } else {
    jobs.delete(id);
  }
}

async function check(id, raw) {
  if (id < 0 || suppressed.has(id)) return;
  cancel(id);
  const job = {};
  jobs.set(id, job);
  try {
    const [tab, cfg, cancellations] = await Promise.all([
      api.tabs.get(id), api.storage.local.get(['enabled','token']), api.storage.session.get(canceledKey(id)),
    ]);
    if (jobs.get(id) !== job) return;
    if (!cfg.enabled || !validKey(cfg.token)) return clearTab(id);
    if (cancellations[canceledKey(id)]) {
      suppressed.add(id);
      return clearTab(id, 'canceled');
    }
    const site = siteOf(raw || tab.url);
    if (tab.incognito || !site) return clearTab(id, 'skipped');
    job.site = site;
    job.token = cfg.token;
    await lookUp(id, job);
  } catch {
    if (jobs.get(id) === job) await clearTab(id, 'blocked');
  }
}

async function refresh(reset = false) {
  const cfg = await api.storage.local.get(['enabled', 'token']);
  const enabled = cfg.enabled && validKey(cfg.token);
  if (!enabled) await api.alarms.clear(alarm);
  else if (!(await api.alarms.get(alarm))) await api.alarms.create(alarm, {periodInMinutes: 1});
  const tabs = await api.tabs.query({});
  const states = await api.storage.session.get(null);
  if (reset || !enabled) {
    const canceled = Object.keys(states).filter(key => key.startsWith('canceled-'));
    if (canceled.length) await api.storage.session.remove(canceled);
  }
  for (const tab of tabs) {
    const id = tab.id;
    const previous = states[sessionKey(id)];
    if (reset || !enabled) {
      suppressed.delete(id);
      void clearTab(id);
    }
    if (enabled && (tab.active || previous?.zone) && !tab.discarded) void check(id);
  }
}

api.webNavigation.onBeforeNavigate.addListener(d => {
  if (d.frameId === 0 && d.tabId >= 0) void clearTab(d.tabId);
});
api.webNavigation.onCommitted.addListener(d => {
  if (d.frameId === 0) void check(d.tabId, d.url);
});
api.webNavigation.onHistoryStateUpdated.addListener(d => {
  if (d.frameId === 0) void check(d.tabId, d.url);
});
api.webNavigation.onErrorOccurred.addListener(d => {
  if (d.frameId === 0 && d.tabId >= 0) void clearTab(d.tabId);
});
api.tabs.onActivated.addListener(({tabId}) => { void check(tabId); });
function forgetTab(id) {
  suppressed.delete(id);
  void api.storage.session.remove(canceledKey(id));
  void clearTab(id);
}
api.tabs.onRemoved.addListener(forgetTab);
api.tabs.onReplaced?.addListener((added, removed) => {
  forgetTab(removed);
  void check(added);
});
api.alarms.onAlarm.addListener(a => { if (a.name === alarm) void refresh(); });
api.runtime.onStartup.addListener(() => { void refresh(); });
api.runtime.onInstalled.addListener(() => { void refresh(true); });
api.storage.onChanged.addListener((changes, area) => {
  if (area !== 'local') return;
  const changed = key => changes[key] && changes[key].newValue !== changes[key].oldValue;
  if (changed('enabled') || changed('token')) {
    for (const id of jobs.keys()) cancel(id);
    void refresh(true);
  }
});
api.runtime.onMessage.addListener((request, sender, respond) => {
  if (sender.url !== ui || !Number.isInteger(request?.tabId)) return;
  const id = request.tabId;
  if (request.action === 'check') {
    suppressed.delete(id);
    void api.storage.session.remove(canceledKey(id)).then(() => check(id));
    respond({status: 'pending'});
    return;
  }
  (suppressed.has(id) ? Promise.resolve({status: 'canceled'}) :
    jobs.has(id) ? Promise.resolve({status: 'pending'}) : readStatus(id)).then(respond);
  return true;
});
