// The real Chrome driver (driver-cdp.js) against a stand-in for chrome.debugger: an input that was
// stopped reports started=false exactly when no input reached the page (#810), whatever stopped it
// (the person's take-over at either announcement, the agent's bar with no room), and a bound input
// (B4, 0.17.0) sends nothing once its check or its guard says no. Made from the planner's review
// script of 0.15.0 (work/browser-a15/review/driver-started.mjs).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {effectTracker, INPUT_CHANGED, INPUT_NOT_ARMED} from './guard.js';

let sent = [], pausedAfter = Infinity, checks = 0, clear = true, guard = {};
const listener = {addListener() {}};
globalThis.chrome = {
  runtime: {getURL: path => 'x://' + path, lastError: null},
  storage: {session: {get: async () => ({})}, local: {get: async () => ({})}},
  tabs: {onRemoved: listener, onUpdated: listener, get: async id => ({id, url: 'https://a.test/'})},
  debugger: {onDetach: listener, onEvent: listener, attach: async () => {},
    sendCommand: async (target, method, params) => {
      sent.push(method);
      if (method === 'Page.getFrameTree') return {frameTree: {frame: {id: 'f', loaderId: 'L'}}};
      if (method === 'Page.createIsolatedWorld') return {executionContextId: 1};
      if (method === 'DOM.resolveNode') return {object: {objectId: 'o1'}};
      if (method === 'DOM.describeNode') return {node: {nodeName: 'BUTTON', backendNodeId: 9}};
      if (method === 'Runtime.callFunctionOn' && /recheck/.test(params.functionDeclaration)) return {result: {value: guard.recheck}};
      if (method === 'Runtime.evaluate') {
        const arm = /__webagentArm\?\.(arm|push|done)/.exec(params.expression || '');
        if (arm) { sent.push('guard.' + arm[1]); return {result: {value: typeof guard[arm[1]] === 'function' ? guard[arm[1]]() : guard[arm[1]]}}; }
        // The focused element (a bound press without a ref).
        if (/activeElement/.test(params.expression || '')) return {result: {objectId: 'a1'}};
        return {result: {value: /clear/.test(params.expression) ? clear : true}};
      }
      return {};
    }},
};
globalThis.fetch = async () => ({text: async () => ''});
const {driver} = await import('./driver-cdp.js');
const effects = effectTracker();
driver.init({userSignal() {}, markEffect: () => effects.mark(), paused: async () => ++checks > pausedAfter});

const at = {x: 5, y: 5};
const ACTIONS = {
  click: () => driver.click(1, 5, at), hover: () => driver.hover(1, 5, at), wheel: () => driver.wheel(1, 5, at, 0, 50),
  touch: () => driver.touch(1, 5, at), pinch: () => driver.pinch(1, 5, at, 2), key: () => driver.key(1, 'Enter'),
  insertText: () => driver.insertText(1, 'ab'), scroll: () => driver.scroll(1, 100),
};
const inputs = () => sent.filter(method => method.startsWith('Input.')).length;
async function attempt(call) {
  sent = []; checks = 0; effects.begin('c');
  let error = null;
  try { await call(); } catch (thrown) { error = thrown; }
  const result = {started: effects.started('c'), inputs: inputs(), error};
  effects.end();
  return result;
}

for (const [label, after, room] of [['the person takes over at the first announcement', 0, true],
  ['the person takes over at the second announcement', 1, true], ['the bar has no room to move', Infinity, false],
  ['nothing stops it', Infinity, true]]) {
  test(`started is true exactly when an input went out: ${label}`, async () => {
    for (const [name, call] of Object.entries(ACTIONS)) {
      pausedAfter = after; clear = !room;
      const {started, inputs: count, error} = await attempt(call);
      assert.equal(started, count > 0, `${name}: started ${started}, ${count} inputs`);
      // No refusal forces the flag: the tracker alone decides (#810 round 1).
      assert.notEqual(error?.started, true, name);
      if (label === 'nothing stops it') assert.equal(error, null, `${name}: ${error?.message}`);
      if (label.endsWith('first announcement')) assert.equal(count, 0, name);
    }
  });
}

test('the bound input is checked last, and a check that fails sends nothing', async () => {
  pausedAfter = Infinity; clear = false;
  const expect = {digest: 'd'.repeat(64), nonce: 'n'.repeat(16), tab: 1, kind: 'click', with_nearby: false};
  const extra = {tab: 1, top: 'https://a.test/'};
  for (const [why, recheck, arm, answer] of [
    ['another element in its place', {same: false, digest: expect.digest}, 'armed', INPUT_CHANGED],
    ['the digest changed', {same: true, digest: 'e'.repeat(64)}, 'armed', INPUT_CHANGED],
    ['the element left the page before arming', {same: true, digest: expect.digest}, 'changed', INPUT_CHANGED],
    ['no guard in its frame', {same: true, digest: expect.digest}, undefined, INPUT_NOT_ARMED],
  ]) {
    guard = {recheck, arm};
    const {started, inputs: count, error} = await attempt(async () => { await driver.bind(1, {focused: true}, expect, extra); await driver.click(1, 5, at); });
    assert.equal(error?.message, answer, why);
    assert.equal(count, 0, why);
    assert.equal(started, false, why);
  }
});

test('each event of a bound input opens the guard first; the person or a lost guard stops the rest', async () => {
  pausedAfter = Infinity; clear = false;
  const expect = {digest: 'd'.repeat(64), nonce: 'n'.repeat(16), tab: 1, kind: 'click', with_nearby: false};
  const bindAnd = call => async () => { await driver.bind(1, {focused: true}, expect, {tab: 1, top: 'https://a.test/'}); await call(); };
  guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: 'armed', done: 'done'};
  let run = await attempt(bindAnd(() => driver.click(1, 5, at)));
  assert.equal(run.error, null);
  // Three mouse events, each after its own push.
  const pushes = sent.filter((method, i) => method === 'guard.push' && sent[i + 1]?.startsWith('Input.')).length;
  assert.equal(run.inputs, 3);
  assert.equal(pushes, 3);
  assert.equal(await driver.unbind(1), 'done');
  for (const [state, message] of [['person', /took over/], ['expired', /^not_armed: /], ['not_armed', /^not_armed: /], ['changed', /^changed: /]]) {
    guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: state};
    run = await attempt(bindAnd(() => driver.click(1, 5, at)));
    assert.match(run.error?.message || '', message, state);
    assert.equal(run.inputs, 0, state);
    assert.equal(run.started, false, state);
    await driver.unbind(1);
  }
});

test('after a cancelled event only the release of what was pressed still goes, and the guard cancels it too', async () => {
  pausedAfter = Infinity; clear = false;
  const expect = {digest: 'd'.repeat(64), nonce: 'n'.repeat(16), tab: 1, kind: 'click', with_nearby: false};
  // The move and the press pass; the guard cancels the press (another element under it), so the
  // release is told 'changed': it still goes, so no button stays down, and the guard cancels it.
  const states = ['armed', 'armed', 'changed'];
  guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: () => states.shift() ?? 'changed', done: 'changed'};
  await driver.bind(1, {focused: true}, expect, {tab: 1, top: 'https://a.test/'});
  sent = [];
  await driver.click(1, 5, at);
  assert.deepEqual(sent.filter(method => method.startsWith('Input.')), ['Input.dispatchMouseEvent', 'Input.dispatchMouseEvent', 'Input.dispatchMouseEvent']);
  assert.equal(await driver.unbind(1), 'changed');
  // A new press after a cancel does not go at all.
  guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: 'changed', done: 'changed'};
  await driver.bind(1, {focused: true}, expect, {tab: 1, top: 'https://a.test/'});
  sent = [];
  await assert.rejects(driver.key(1, 'Enter'), /^Error: changed: /);
  assert.equal(inputs(), 0);
  assert.equal(await driver.unbind(1), 'changed');
});

test('every dropped binding closes the page\'s guard, after a release still sent; later input goes unjudged (0.17.1)', async () => {
  pausedAfter = Infinity; clear = false;
  const expect = {digest: 'd'.repeat(64), nonce: 'n'.repeat(16), tab: 1, kind: 'click', with_nearby: false};
  const bind = () => driver.bind(1, {focused: true}, expect, {tab: 1, top: 'https://a.test/'});
  for (const [states, message, after] of [
    [['armed', 'armed', 'person'], /took over/, 'Input.dispatchMouseEvent'],
    [['armed', 'armed', 'expired'], /not_armed: the guard of this input ended/, 'Input.dispatchMouseEvent'],
    [['not_armed'], /not_armed: /, null],
    [['person'], /took over/, null],
  ]) {
    guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: () => states.shift() ?? 'armed', done: 'done'};
    await bind();
    sent = [];
    await assert.rejects(driver.click(1, 5, at), message);
    const closed = sent.lastIndexOf('guard.done');
    assert.ok(closed >= 0, String(states));
    // The release (when the press went) is sent before the guard is closed.
    if (after) assert.ok(sent.lastIndexOf(after) < closed, String(sent));
    // A later input without expect asks the guard nothing.
    sent = [];
    await driver.click(1, 5, at);
    assert.equal(sent.filter(m => m.startsWith('guard.')).length, 0);
    assert.equal(inputs(), 3);
  }
  // type and press bind twice: the second bind closes the first in the page.
  guard = {recheck: {same: true, digest: expect.digest}, arm: 'armed', push: 'armed', done: 'done'};
  await bind();
  sent = [];
  await bind();
  assert.ok(sent.indexOf('guard.done') >= 0 && sent.indexOf('guard.done') < sent.indexOf('guard.arm'));
  await driver.unbind(1);
});
