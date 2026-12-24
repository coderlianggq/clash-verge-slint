// Isolated WebExtension doubles. No real network, browser profile or machine
// time-zone access is required for these lifecycle and API-contract tests.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { readFileSync } from 'node:fs';

const source = name => readFileSync(new URL('../' + name + '.js', import.meta.url), 'utf8');
const pairingCode = 'ac'.repeat(32);
const tabId = 8;
const tick = () => new Promise(resolve => setImmediate(resolve));

function setup({firefox = false, enabled = true} = {}) {
  const hits = [], actions = [], store = {}, config = {token: pairingCode, enabled};
  const callbacks = {};
  const event = name => ({addListener(fn) { callbacks[name] = fn; }});
  const tab = {id: tabId, url: 'https://example.org/secret?key=abc#token', active: true};
  const api = {
    runtime: {
      getURL: file => 'mock://' + file, onStartup: event('startup'),
      onInstalled: event('installed'), onMessage: event('message'),
    },
    tabs: {
      get: async () => tab, query: async () => [tab],
      onActivated: event('active'), onRemoved: event('removed'),
    },
    webNavigation: {
      onBeforeNavigate: event('before'), onCommitted: event('commit'),
      onHistoryStateUpdated: event('history'), onErrorOccurred: event('error'),
    },
    alarms: {
      onAlarm: event('alarm'), clear: async () => {}, get: async () => null, create: async () => {},
    },
    storage: {
      local: {get: async () => config},
      session: {
        get: async () => ({...store}), set: async record => Object.assign(store, record),
        remove: async key => { for (const k of [key].flat()) delete store[k]; },
      },
      onChanged: event('change'),
    },
    debugger: {
      onDetach: event('detach'),
      attach: async target => actions.push(['attach',target.tabId]),
      sendCommand: async ({tabId}, name, params) => actions.push([name, tabId, params.timezoneId]),
      detach: async target => actions.push(['detach',target.tabId]),
    },
    scripting: {
      executeScript: async ({world, args, target}) => {
        actions.push([world, target.tabId, args[0]]);
        return [{result: true}];
      },
    },
  };
  const server = {reply: async () => ({status:'ok', zone:'Asia/Tokyo'})};
  const sandbox = vm.createContext({
    chrome:api, browser:api, setTimeout, clearTimeout, AbortController, URL,
    async fetch(url, opts) {
      hits.push({url, opts});
      const data = await server.reply(opts.signal);
      return {ok: !data.http, status: data.http || 200, json: async () => data};
    },
    importScripts() { vm.runInContext(source('worker'), sandbox); },
  });
  if (firefox) vm.runInContext(source('firefox') + '\n' + source('worker'), sandbox);
  else vm.runInContext(source('chromium'), sandbox);
  return {worker:sandbox, callbacks, api, store, config, tab, actions, hits, server,
    check: () => sandbox.check(tabId), state: () => store['tab-' + tabId]};
}

test('lookup sends only the normalized host and port, never credentials, path or query', async () => {
  const s = setup();
  s.tab.url = 'https://user:password@BÜCHER.example:9443/private?token=secret#value';
  await s.check();
  const [{url,opts}] = s.hits;
  assert.equal(url, 'http://127.0.0.1:17987/v1/zone');
  assert.deepEqual(JSON.parse(opts.body),{host:'xn--bcher-kva.example', port:9443, browser:'chromium'});
  assert.equal(opts.headers.Authorization,'Bearer ' + pairingCode);
  assert.equal(opts.credentials,'omit');
  assert.equal(opts.redirect,'error');
  assert.equal(opts.referrerPolicy,'no-referrer');
  assert.deepEqual(s.actions,[['attach',8],['Emulation.setTimezoneOverride',8,'Asia/Tokyo']]);
  assert.equal(s.state().status,'ok');
  assert.equal(JSON.stringify(s.store).includes('example'),false);
});

test('direct, ambiguous, offline and invalid replies remove the previous zone', async () => {
  for (const [data, status] of [
    [{status:'direct'}, 'direct'], [{status:'offline'},'offline'], [{status:'ambiguous'},'ambiguous'],
    [{status:'ok',zone:'No/Such_Zone'},'error'], [{http:401},'auth'], [null, 'offline'],
  ]) {
    const s = setup();
    await s.check();
    s.server.reply = async () => { if (!data) throw Error('offline'); return data; };
    await s.check();
    assert.equal(s.state().status,status);
    assert.equal(s.state().zone,undefined);
    assert.deepEqual(s.actions.slice(-2),[['Emulation.setTimezoneOverride',8,''],['detach',8]]);
  }
});

test('disabled, private, internal, loopback and iframe contexts never contact the helper', async () => {
  const s = setup({enabled:false});
  await s.check();
  s.config.enabled = true;
  s.tab.incognito = true;
  await s.check();
  s.tab.incognito = false;
  for (const url of ['about:config','chrome://settings','file:///site.txt','http://127.0.0.1:17987/','http://localhost/']) {
    s.tab.url = url;
    await s.check();
  }
  s.callbacks.commit({tabId,frameId:3,url:'https://subframe.example/'});
  await tick();
  assert.equal(s.hits.length,0);
});

test('late answers cannot cross a redirect or restore a stale zone', async () => {
  const s = setup();
  let release;
  s.server.reply = () => new Promise(res => { release = res; });
  const stale = s.check();
  await tick();
  s.tab.url = 'https://second.example/';
  s.server.reply = async () => ({status:'ok',zone:'Europe/Berlin'});
  await s.check();
  release({status:'ok',zone:'America/Chicago'});
  await stale;
  assert.equal(s.state().zone,'Europe/Berlin');
  assert.deepEqual(s.actions,[['attach',8],['Emulation.setTimezoneOverride',8,'Europe/Berlin']]);
});

test('an unresolved route is retried, then a changed route updates the same tab', async () => {
  const s = setup();
  s.server.reply = async () => s.hits.length === 1 ? {status:'pending'} : {status:'ok',zone:'Asia/Kolkata'};
  await s.check();
  assert.equal(s.state().status,'pending');
  await new Promise(resolve => setTimeout(resolve,550));
  assert.equal(s.state().zone,'Asia/Kolkata');
  s.server.reply = async () => ({status:'ok',zone:'America/Denver'});
  s.callbacks.alarm({name:'refresh-zones'});
  await tick();
  assert.equal(s.state().zone,'America/Denver');
  assert.equal(s.actions.filter(a => a[0] === 'attach').length,1);
  s.config.enabled = false;
  await s.worker.refresh(true);
  await tick();
  assert.deepEqual(s.actions.at(-1),['detach',8]);
  assert.equal(s.state(),undefined);

  const batch = setup();
  let active = 0, peak = 0;
  batch.server.reply = async () => {
    peak = Math.max(peak, ++active);
    await tick();
    active--;
    return {status:'direct'};
  };
  await Promise.all(Array.from({length: 14}, (_, i) => batch.worker.check(i)));
  assert.equal(peak,4);
  assert.equal(batch.hits.length,14);
});

test('user cancellation stays detached until explicitly resumed', async () => {
  const s = setup();
  await s.check();
  s.callbacks.detach({tabId},'canceled_by_user');
  await s.check();
  await tick();
  assert.equal(s.hits.length,1);
  assert.equal(s.state().status,'canceled');
  s.callbacks.message({action:'check',tabId},{url:'mock://popup.html'},()=>{});
  await tick();
  assert.equal(s.hits.length,2);
  assert.equal(s.state().status,'ok');
});

test('a busy debugger fails closed and never reports success', async () => {
  const s = setup();
  s.api.debugger.sendCommand = async () => {throw Error('another override');};
  await s.check();
  assert.equal(s.state().status,'blocked');
  assert.deepEqual(s.actions.at(-1),['detach',8]);
});

test('Firefox injects only one display-zone string in the main frame and restores on DIRECT', async () => {
  const s = setup({firefox:true});
  await s.check();
  assert.equal(s.state().status,'display');
  assert.equal(JSON.parse(s.hits[0].opts.body).browser,'firefox');
  s.server.reply = async () => ({status:'direct'});
  await s.check();
  assert.deepEqual(s.actions,[['MAIN',8,'Asia/Tokyo'],['MAIN',8,'']]);
});

test('Firefox localized formatting preserves explicit zones, instants and original methods', () => {
  const realm = vm.createContext({window:{addEventListener(){},removeEventListener(){}}, setTimeout,clearTimeout});
  const run = code => vm.runInContext(code,realm);
  run(source('firefox').split('const api = browser;')[0]);
  run("const old = Intl.DateTimeFormat, oldLocale = Date.prototype.toLocaleString, when = new Date(0)");
  try {
    assert.equal(run("displayZone('Asia/Tokyo')"), true);
    assert.equal(run("Intl.DateTimeFormat().resolvedOptions().timeZone"),'Asia/Tokyo');
    assert.equal(run("new Intl.DateTimeFormat('en',{timeZone:'UTC'}).resolvedOptions().timeZone"),'UTC');
    assert.equal(run("when.toLocaleTimeString('en-GB',{hourCycle:'h23'})"),'09:00:00');
    assert.equal(run("when.getTime()"),0);
  } finally { run("displayZone('')"); }
  assert.equal(run('old === Intl.DateTimeFormat && oldLocale === Date.prototype.toLocaleString'),true);
});

test('a navigation while the debugger is applying a zone is rolled back', async () => {
  const s = setup();
  let release;
  s.api.debugger.sendCommand = async ({tabId},name,{timezoneId}) => {
    s.actions.push([name,tabId,timezoneId]);
    if (timezoneId) await new Promise(resolve => {release = resolve;});
  };
  const first = s.check();
  await tick();
  s.callbacks.before({tabId,frameId:0});
  release();
  await first;
  await tick();
  assert.deepEqual(s.actions.slice(-2),[['Emulation.setTimezoneOverride',8,''],['detach',8]]);
  assert.equal(s.state(),undefined);
});

test('page-origin messages and invalid codes cannot start a lookup', async () => {
  const s = setup();
  const request = {action:'check',tabId,zone:'America/Denver'};
  s.callbacks.message(request,{url:'https://example.org/'},()=>assert.fail('page received response'));
  await tick();
  assert.equal(s.hits.length,0);
  s.config.token = 'not-a-valid-pairing-code';
  await s.check();
  assert.equal(s.hits.length,0);
});

test('popup requires an explicit pairing action, toggles independently and forgets its code', async () => {
  const html = readFileSync(new URL('../popup.html',import.meta.url),'utf8');
  const elements = Object.fromEntries(Array.from(html.matchAll(/id="([^"]+)"/g),([,name]) =>
    [name,{dataset:{},setAttribute(){}}]));
  const saved = {};
  const realm = vm.createContext({
    chrome:{
      runtime:{getManifest:()=>({}),sendMessage:async () => ({status:'ok',zone:'Asia/Tokyo'})},
      storage:{local:{get:async()=>({...saved}),set:async patch=>Object.assign(saved,patch)}},
      i18n:{getUILanguage:()=> 'zh-CN'},
      tabs:{query:async()=>[{id:tabId}]},
    },
    document:{documentElement:{},getElementById:name=>elements[name]},
    setInterval(){},
  });
  vm.runInContext(source('popup'),realm);
  await tick();
  assert.equal(elements.follow.disabled,true);
  assert.equal(elements.status.textContent,'尚未配对');
  elements.token.value = 'invalid';
  await elements.pair.onsubmit({preventDefault(){}});
  assert.equal(saved.enabled,undefined);
  elements.token.value = pairingCode;
  await elements.pair.onsubmit({preventDefault(){}});
  assert.equal(saved.enabled,true);
  assert.equal(elements.token.value,'');
  await elements.language.onclick();
  await realm.poll();
  assert.equal(elements.status.textContent,'Exit time zone applied');
  assert.equal(elements.zone.textContent,'Asia/Tokyo');
  elements.follow.checked = false;
  await elements.follow.onchange();
  assert.equal(saved.enabled,false);
  assert.equal(elements.zone.textContent,'');
  await elements.forget.onclick();
  assert.equal(saved.token,'');
  assert.equal(elements.status.textContent,'Not paired');
});
