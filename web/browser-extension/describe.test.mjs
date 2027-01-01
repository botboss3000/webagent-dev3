// Describe and bound input (B4, 0.17.0): describe.js's own parts (digest, canonical form, text
// limits, scripts) and the input guard's rules (guard.js inputGuard), without a browser. Real
// pages: describe.browser.test.mjs.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
import {INPUT_CHANGED, INPUT_NOT_ARMED, INPUT_PRESSED, NO_DIALOG, describeRefusal, expectRefusal, inputAnswer, inputGuard} from './guard.js';

const source = readFileSync(new URL('./describe.js', import.meta.url), 'utf8');
const sandbox = {TextEncoder, WeakRef, Map, URL};
sandbox.window = sandbox;
vm.runInNewContext(source, sandbox);
const {sha256, canon, norm} = sandbox.__webagentDescribe;
// Arrays from the sandbox's realm, compared as plain ones.
const scriptsOf = text => [...sandbox.__webagentDescribe.scriptsOf(text)];

test('the digest is SHA-256 of the UTF-8 bytes, at every block boundary', () => {
  for (const text of ['', 'abc', 'a'.repeat(55), 'a'.repeat(56), 'a'.repeat(63), 'a'.repeat(64), 'a'.repeat(119), 'a'.repeat(1000),
    'Zahlen Sie 12,99 € – Ödeme yap – Оплатить – 支払う 🙂']) {
    assert.equal(sha256(text), createHash('sha256').update(text, 'utf8').digest('hex'), text.slice(0, 20));
  }
});

test('the canonical form sorts keys at every level, has no spaces and leaves undefined out', () => {
  assert.equal(canon({b: 1, a: {d: [1, 'x', null], c: true}, u: undefined}), '{"a":{"c":true,"d":[1,"x",null]},"b":1}');
  assert.equal(canon({text: 'a "quote" é'}), '{"text":"a \\"quote\\" é"}');
});

test('text is NFC with whitespace collapsed, cut by characters, never inside one', () => {
  assert.equal(norm('  Pay\n\t now  ', 200), 'Pay now');
  assert.equal(norm('e\u0301', 10), '\u00e9');
  assert.equal(norm('🙂🙂🙂', 2), '🙂🙂');
  assert.equal(norm(null, 5), '');
});

test('scripts are the sorted set of writing systems; other letters are Unknown, digits none', () => {
  assert.deepEqual(scriptsOf('Pay 12.99 €'), ['Latin']);
  assert.deepEqual(scriptsOf('Оплатить Pay'), ['Cyrillic', 'Latin']);
  assert.deepEqual(scriptsOf('支払う'), ['Han', 'Hiragana']);
  assert.deepEqual(scriptsOf('12 - 34'), []);
  assert.deepEqual(scriptsOf('ᚠᚢᚦ'), ['Unknown']);
});

test('describe and expect arguments are checked before anything happens in a tab', () => {
  const nonce = 'n'.repeat(16);
  assert.equal(describeRefusal({target: {ref: 5}, nonce}), null);
  assert.equal(describeRefusal({target: {focused: true}, nonce}), null);
  assert.equal(describeRefusal({target: {x: 10, y: 20}, nonce}), null);
  assert.equal(describeRefusal({target: {dialog: true}, nonce}), NO_DIALOG);
  assert.match(describeRefusal({target: {ref: 5}, nonce: 'short'}), /nonce/);
  assert.match(describeRefusal({target: {ref: '5'}, nonce}), /ref/);
  assert.match(describeRefusal({target: {}, nonce}), /target/);
  const expect = {digest: 'a'.repeat(64), nonce, tab: 7, kind: 'click', with_nearby: false};
  assert.equal(expectRefusal(undefined, 'click'), null);
  assert.equal(expectRefusal(expect, 'click'), null);
  assert.match(expectRefusal(expect, 'press'), /for a click input, not press/);
  assert.match(expectRefusal(expect, 'hover'), /only taken by click, touch, press and type/);
  assert.match(expectRefusal({...expect, digest: 'x'}, 'click'), /64 hex/);
  assert.match(expectRefusal({...expect, tab: '7'}, 'click'), /tab/);
  assert.match(expectRefusal({...expect, with_nearby: 'yes'}, 'click'), /with_nearby/);
});

test('a refusal\'s answer is read from its message, the same words in Chrome and Firefox', () => {
  assert.equal(inputAnswer(INPUT_CHANGED), 'changed');
  assert.equal(inputAnswer(INPUT_NOT_ARMED), 'not_armed');
  assert.equal(inputAnswer('The control is covered'), null);
  const page = readFileSync(new URL('./page.js', import.meta.url), 'utf8');
  assert.ok(page.includes(INPUT_CHANGED.replace(/'/g, "\\'")), 'page.js CHANGED');
  assert.ok(page.includes(INPUT_NOT_ARMED.replace(/'/g, "\\'")), 'page.js NOT_ARMED');
  assert.ok(page.includes(INPUT_PRESSED), 'page.js PRESSED');
});

// A window with the input guard, a described element and fake events.
function guarded(ms = 2000) {
  const listeners = {}, signals = [];
  const win = {addEventListener: (type, fn, capture) => { assert.equal(capture, true); (listeners[type] ??= []).push(fn); },
    __webagentUser: payload => signals.push(payload)};
  inputGuard(ms, undefined, win);
  const doc = {activeElement: null};
  const node = parentNode => ({parentNode, isConnected: true, ownerDocument: doc, labels: []});
  const root = node(null), el = node(root), inner = node(el), other = node(root);
  win.__webagentMarks = new Map([['nonce-a', new WeakRef(el)]]);
  // describe.js's recheck, as the guard calls it: the element's plain digest now.
  const digest = {value: 'plain-a'};
  win.__webagentDescribe = {recheck: (target, nonce) => ({same: win.__webagentMarks.get(nonce)?.deref() === target, plain: digest.value}),
    // describe.js's Enter rule, reduced: the form's first submit control.
    enterSubmit: field => { const button = field.form?.elements?.find(c => c.tagName === 'BUTTON') || null; return {submits: !!button, button}; }};
  const fire = (type, target, {trusted = true, ago = 0, key, code} = {}) => {
    const event = {type, target, key, code, isTrusted: trusted, timeStamp: performance.now() - ago, cancelled: false,
      composedPath: () => [target], preventDefault() { this.cancelled = true; }, stopImmediatePropagation() { this.stopped = true; }};
    for (const fn of listeners[type] || []) fn(event);
    return event;
  };
  const arm = {...win.__webagentArm, arm: nonce => win.__webagentArm.arm(nonce, 'plain-a', {})};
  return {win, arm, el, inner, other, doc, fire, signals, digest, node, root};
}

test('the guard lets the agent\'s events for the described element through', () => {
  const g = guarded();
  assert.equal(g.arm.arm('nonce-a'), 'armed');
  for (const type of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']) {
    assert.equal(g.arm.push('nonce-a'), 'armed');
    assert.equal(g.fire(type, g.inner).cancelled, false, type);
  }
  // Keys and typing: the focused element is the described one.
  g.doc.activeElement = g.el;
  for (const type of ['keydown', 'keypress', 'beforeinput', 'input', 'keyup']) assert.equal(g.fire(type, g.el).cancelled, false, type);
  // The page's own events (not trusted) are not input and are never judged.
  assert.equal(g.fire('click', g.other, {trusted: false}).cancelled, false);
  assert.equal(g.arm.done('nonce-a'), 'done');
});

test('a swap between press and release cancels the release and every later event, and says so at once', () => {
  const g = guarded();
  g.arm.arm('nonce-a');
  assert.equal(g.fire('pointerdown', g.el).cancelled, false);
  const up = g.fire('pointerup', g.other);
  assert.equal(up.cancelled, true);
  assert.equal(up.stopped, true);
  assert.deepEqual(g.signals, ['guard-changed:nonce-a']);
  // The rest of the input is cancelled too, even on the right element.
  assert.equal(g.fire('click', g.el).cancelled, true);
  assert.equal(g.arm.push('nonce-a'), 'changed');
  // The press had reached the element: the answer says so (a menu that opens on press).
  assert.equal(g.arm.done('nonce-a'), 'pressed');
});

test('a key or typing that goes to another focused element is cancelled', () => {
  const g = guarded();
  g.arm.arm('nonce-a');
  g.doc.activeElement = g.other;
  assert.equal(g.fire('keydown', g.other).cancelled, true);
  assert.equal(g.arm.done('nonce-a'), 'changed');
});

test('the person\'s own input is never cancelled: it ends the guard', () => {
  const g = guarded();
  g.arm.arm('nonce-a');
  // Handled now but it happened 1 s before the guard was armed: the person's.
  const event = g.fire('pointerdown', g.other, {ago: 1000});
  assert.equal(event.cancelled, false);
  assert.equal(g.arm.push('nonce-a'), 'person');
  assert.equal(g.arm.done('nonce-a'), 'person');
});

test('a described element no longer on the page cannot be armed, and nothing arms itself after its window', async () => {
  const g = guarded(30);
  g.el.isConnected = false;
  assert.equal(g.arm.arm('nonce-a'), 'changed');
  assert.equal(g.arm.arm('unknown-nonce-xx'), 'changed');
  g.el.isConnected = true;
  assert.equal(g.arm.arm('nonce-a'), 'armed');
  await new Promise(done => setTimeout(done, 80));
  assert.equal(g.arm.push('nonce-a'), 'expired');
  assert.equal(g.arm.push('other-nonce-xxxx'), 'not_armed');
});

test('a submit is the described element\'s own form; a change is the element itself', () => {
  const g = guarded();
  const form = {parentNode: null};
  g.el.form = form;
  g.arm.arm('nonce-a');
  assert.equal(g.fire('submit', form).cancelled, false);
  assert.equal(g.fire('change', g.el).cancelled, false);
  assert.equal(g.fire('submit', {parentNode: null}).cancelled, true);
});

test('browser-made follow-ups of the agent\'s input pass: a field left behind, the Enter click, Tab\'s keyup, a label\'s control', () => {
  const g = guarded();
  const form = {parentNode: null, tagName: 'FORM'};
  const field = g.node(g.root), button = g.node(form);
  Object.assign(button, {tagName: 'BUTTON', type: 'submit', form});
  form.elements = [g.el, field, button];
  g.el.form = form;
  g.arm.arm('nonce-a');
  // Typing in another field before: leaving it fires its change.
  assert.equal(g.fire('change', field).cancelled, false);
  assert.equal(g.fire('pointerdown', g.el).cancelled, false);
  g.arm.done('nonce-a');
  // Enter in the field: the browser clicks the form's default button, then submits.
  g.arm.arm('nonce-a');
  g.doc.activeElement = g.el;
  assert.equal(g.fire('click', button).cancelled, true, 'no click on another control before the Enter');
  g.arm.done('nonce-a');
  g.arm.arm('nonce-a');
  assert.equal(g.fire('keydown', g.el, {key: 'Enter', code: 'Enter'}).cancelled, false);
  assert.equal(g.fire('click', button).cancelled, false);
  assert.equal(g.fire('submit', form).cancelled, false);
  assert.equal(g.arm.done('nonce-a'), 'done');
  // Tab: the keyup lands on the next field.
  g.arm.arm('nonce-a');
  assert.equal(g.fire('keydown', g.el, {key: 'Tab', code: 'Tab'}).cancelled, false);
  g.doc.activeElement = field;
  assert.equal(g.fire('keyup', field, {key: 'Tab', code: 'Tab'}).cancelled, false);
  assert.equal(g.fire('keydown', field, {key: 'a', code: 'KeyA'}).cancelled, true, 'a new key elsewhere');
  assert.equal(g.arm.done('nonce-a'), 'pressed');
  // A label described as itself: its control's click passes.
  const control = g.node(g.root);
  Object.assign(g.el, {tagName: 'LABEL', control});
  g.arm.arm('nonce-a');
  assert.equal(g.fire('click', g.el).cancelled, false);
  assert.equal(g.fire('click', control).cancelled, false);
  assert.equal(g.arm.done('nonce-a'), 'done');
});

test('the plain digest is checked again at the press, a key, a click and a submit', () => {
  for (const [type, extra] of [['pointerdown', {}], ['click', {}], ['keydown', {key: 'a', code: 'KeyA'}]]) {
    const g = guarded();
    g.doc.activeElement = g.el;
    g.arm.arm('nonce-a');
    // A link whose address changed on hover.
    g.digest.value = 'plain-b';
    assert.equal(g.fire(type, g.el, extra).cancelled, true, type);
    assert.equal(g.arm.done('nonce-a'), 'changed');
  }
  const g = guarded();
  const form = {parentNode: null};
  g.el.form = form;
  g.arm.arm('nonce-a');
  g.digest.value = 'plain-b';
  assert.equal(g.fire('submit', form).cancelled, true);
});

test('an event late from a busy page is judged by the window it happened in, after that window closed', async () => {
  const g = guarded(30);
  g.arm.arm('nonce-a');
  const stamp = performance.now();
  await new Promise(done => setTimeout(done, 80));
  assert.equal(g.arm.push('nonce-a'), 'expired');
  // It happened inside the window: still the agent's, and for another element, so cancelled.
  const late = g.fire('pointerdown', g.other, {ago: performance.now() - stamp});
  assert.equal(late.cancelled, true);
});

test('after every way an input ends, a later trusted event outside its window passes untouched', async () => {
  const endings = {
    done: g => g.arm.done('nonce-a'),
    changed: g => { g.fire('pointerdown', g.other); g.arm.done('nonce-a'); },
    replaced: g => { g.win.__webagentMarks.set('nonce-b', new WeakRef(g.el)); g.win.__webagentArm.arm('nonce-b', 'plain-a', {}); g.win.__webagentArm.done('nonce-b'); },
    person: g => { g.fire('pointerdown', g.other, {ago: 5000}); g.arm.push('nonce-a'); g.arm.done('nonce-a'); },
    expired: async g => { await new Promise(done => setTimeout(done, 80)); },
  };
  for (const [name, finish] of Object.entries(endings)) {
    const g = guarded(name === 'expired' ? 30 : 2000);
    g.arm.arm('nonce-a');
    await finish(g);
    await new Promise(done => setTimeout(done, 20));
    for (const type of ['pointerdown', 'click', 'keydown']) assert.equal(g.fire(type, g.other).cancelled, false, `${name} ${type}`);
  }
});

test('the guard cannot be replaced or switched off by a second copy', () => {
  const g = guarded();
  const first = g.win.__webagentArm;
  inputGuard(2000, undefined, g.win);
  assert.equal(g.win.__webagentArm, first);
  assert.throws(() => { 'use strict'; g.win.__webagentArm.arm = () => 'armed'; });
});
