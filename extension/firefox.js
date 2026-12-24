// Firefox exposes no native WebExtension time-zone override. Only format dates
// without an explicit zone. Do not change the clock, Date getters or workers.
// This function runs in the page. Pass it only the validated zone, never a key.
function displayZone(zone) {
  const key = Symbol.for('clash-verge-slint.display-zone');
  if (window[key]) window[key]();
  if (!zone) return true;
  const Native = Intl.DateTimeFormat;
  const date = Date.prototype;
  const methods = ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString'];
  const saved = methods.map(name => date[name]);
  const optionsFor = options => {
    if (options === null || options?.timeZone !== undefined) return options;
    const copy = Object.create(options === undefined ? null : Object(options));
    Object.defineProperty(copy, 'timeZone', {value: zone});
    return copy;
  };
  function DisplayFormat(locales, options) {
    return Reflect.construct(Native, [locales, optionsFor(options)], new.target || Native);
  }
  Object.setPrototypeOf(DisplayFormat, Native);
  DisplayFormat.prototype = Native.prototype;
  const localized = saved.map(fn => function(locales, options) {
    return fn.call(this, locales, optionsFor(options));
  });
  let timer;
  function restore() {
    clearTimeout(timer);
    window.removeEventListener('pagehide', restore);
    if (Intl.DateTimeFormat === DisplayFormat) Intl.DateTimeFormat = Native;
    methods.forEach((name, i) => {
      if (date[name] === localized[i]) date[name] = saved[i];
    });
    if (window[key] === restore) delete window[key];
  }
  try {
    Object.defineProperty(window, key, {configurable: true, value: restore});
    Intl.DateTimeFormat = DisplayFormat;
    methods.forEach((name, i) => { date[name] = localized[i]; });
    window.addEventListener('pagehide', restore, {once: true});
    // Bound the change if the extension is removed or permissions are revoked.
    timer = setTimeout(restore, 150000);
    return methods.every((name,i) => date[name] === localized[i]) && Intl.DateTimeFormat === DisplayFormat;
  } catch {
    restore();
    return false;
  }
}

const api = browser;
const platform = 'firefox';
const appliedStatus = 'display';
async function applyZone(tabId, zone) {
  const [result] = await api.scripting.executeScript({
    target: {tabId, frameIds: [0]}, world: 'MAIN', func: displayZone, args: [zone],
  });
  if (result?.result !== true) throw Error('unsupported');
}
async function releaseZone(tabId) {
  await applyZone(tabId, '');
}
