import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import {DRAFT_ACTIONS, DRAFT_IDLE_MS, draftOf, draftRules, draftTabs, inDraft, requestRules} from './draft.js';
import {siteAllowed} from './guard.js';

const APP = 'https://app.example', COOKIE = 'c'.repeat(43);
const call = (extra = {}) => ({draft_check: {cookie: COOKIE, host: 'app.example', ends: 100, ...extra}});

test('a check counts only for the app this browser is linked to', () => {
  assert.deepEqual(draftOf(call(), APP), {cookie: COOKIE, host: 'app.example', ends: 100000});
  for (const wrong of [{}, {draft_check: null}, call({host: 'other.example'}), call({host: ''}), call({cookie: 'x; y=1' + COOKIE}), call({cookie: null}), call({ends: 0})]) {
    assert.equal(draftOf(wrong, APP), null, JSON.stringify(wrong));
  }
});

test('its tab is for this app over https and nothing else', () => {
  const draft = draftOf(call(), APP);
  assert.ok(inDraft(APP + '/app?tab=builds', draft));
  for (const url of ['http://app.example/', 'https://app.example.evil.example/', 'https://x.app.example/', 'about:blank', '']) assert.ok(!inDraft(url, draft), url);
  assert.ok(!inDraft(APP, null));
  const rules = draftRules({sites: ['shop.example'], blocked: ['app.example'], consent: [], draft});
  assert.ok(siteAllowed(APP + '/app', rules.sites, rules.blocked));
  for (const url of ['https://shop.example/', 'https://127.0.0.1/']) assert.ok(!siteAllowed(url, rules.sites, rules.blocked), url);
});

test('it only looks', () => {
  for (const action of ['click', 'type', 'press', 'touch', 'pinch', 'hover', 'wheel', 'describe', 'screen_size']) assert.ok(!DRAFT_ACTIONS.has(action), action);
});

test('the tab asks with the check\'s sign-in and sends nothing but reading', () => {
  const [change, stop, live] = requestRules(7, 3, {cookie: COOKIE, host: 'app.example'});
  assert.deepEqual([change.id, stop.id, live.id], [10, 11, 12]);
  for (const rule of [change, stop, live]) {
    assert.deepEqual(rule.condition.tabIds, [7]);
    assert.equal(rule.condition.urlFilter, '||app.example^');
  }
  for (const kind of ['main_frame', 'sub_frame', 'xmlhttprequest', 'ping']) for (const rule of [change, stop]) assert.ok(rule.condition.resourceTypes.includes(kind), kind);
  assert.deepEqual([live.action.type, live.condition.resourceTypes], ['block', ['websocket']]);
  assert.deepEqual(change.action.requestHeaders[0], {header: 'cookie', operation: 'set', value: 'v3_session=' + COOKIE});
  assert.deepEqual(change.action.responseHeaders, [{header: 'set-cookie', operation: 'remove'}]);
  assert.equal(stop.action.type, 'block');
  assert.deepEqual(stop.condition.excludedRequestMethods, ['get', 'head']);
  assert.ok(stop.priority > change.priority);
});

test('each tab keeps its own rules until it is gone', async () => {
  const store = {}, rules = new Map();
  const tabs = draftTabs({get: async key => store[key], set: async (key, value) => { store[key] = value; }},
    {updateSessionRules: async ({removeRuleIds, addRules = []}) => {
      removeRuleIds.forEach(id => rules.delete(id));
      for (const rule of addRules) { assert.ok(!rules.has(rule.id)); rules.set(rule.id, rule); }
    }});
  const one = {cookie: COOKIE, host: 'app.example', ends: 1e9}, two = {...one, cookie: 'd'.repeat(43)};
  await Promise.all([tabs.put(5, one, 1000), tabs.put(6, one, 1000)]);
  assert.deepEqual([...rules.values()].map(rule => rule.condition.tabIds[0]), [5, 5, 5, 6, 6, 6]);
  await tabs.put(5, two, 2000);
  assert.equal(rules.size, 6);
  assert.match(rules.get(1).action.requestHeaders[0].value, /=d+$/);
  await tabs.drop(5);
  assert.deepEqual([await tabs.has(5), await tabs.has(6), rules.size], [false, true, 3]);
  await tabs.put(9, two, 3000);
  assert.equal(rules.size, 6);
  assert.deepEqual(await tabs.over(3000), []);
  assert.deepEqual(await tabs.over(2000 + DRAFT_IDLE_MS), [6]);
  assert.deepEqual(await tabs.over(1e9 + 1), [6, 9]);
});

test('a tab gets its rules before the app is asked for anything', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const [opened, ruled, acted] = ["openTab('about:blank'", 'await drafts.put(tab.id', 'return actInTab(args, rules);'].map(text => core.indexOf(text));
  assert.ok(opened > 0 && opened < ruled && ruled < acted);
});
