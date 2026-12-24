// MV3 service worker. Never evaluate JavaScript in the page or inspect its data.
const api = chrome;
const platform = 'chromium';
const appliedStatus = 'ok';
const attached = new Set();

async function applyZone(tabId, timezoneId) {
  const target = {tabId};
  if (!attached.has(tabId)) {
    await api.debugger.attach(target, '1.3');
    attached.add(tabId);
  }
  await api.debugger.sendCommand(target, 'Emulation.setTimezoneOverride', {timezoneId});
}

async function releaseZone(tabId) {
  if (!attached.delete(tabId)) return;
  const target = {tabId};
  // Detaching also ends emulation if the page no longer accepts commands.
  try {
    await api.debugger.sendCommand(target, 'Emulation.setTimezoneOverride', {timezoneId: ''});
  } catch {}
  await api.debugger.detach(target);
}

importScripts('worker.js');
api.debugger.onDetach.addListener(({tabId}, reason) => {
  if (!attached.delete(tabId)) return;
  if (reason === 'canceled_by_user') cancelTab(tabId);
});
