// node --test web/browser-extension/secret.test.mjs
// secret.js gives the same answers as the browser inside the app (agent-rules.js), and finds the fields
// of Chrome's DevTools tree, closed shadow roots and frames included.
import assert from 'node:assert/strict';
import test from 'node:test';
import * as app from '../pages/agent/browser/agent-rules.js';
import {readFile} from 'node:fs/promises';
import './secret.js';

const own = globalThis.__webagentSecret;
const NAMES = ['otp_code', 'otpCode', 'OTPInput', 'logInCode', '1-time code', 'userPin', 'PIN code', 'Enter the 6-digit code', 'card_cvv',
  'onetimepin', 'totp', 'mfaCode', 'auth_code', 'Digit 1 of 6', 'cc_number', 'user_pwd', 'passwd', 'code', 'token', 'Code:', 'txtCode',
  'Enter the code we sent to your email', 'Comment', 'postcode', 'zipCode', 'countryCode', 'Discount code', 'shippingCode', 'timezone Time zone',
  'time1', 'Best phone time to call', 'cc-email', 'cc-recipients', 'hotpot', 'spinner opinion', 'Code name', 'source_code', 'promoCode', 'encode',
  'barcode', 'tokens', 'Token name', 'Confirmation code', 'accessCode', 'Company code', 'confirmation_email', 'Search by code or name', 'First name', 'Email address', 'Street', 'verify-phone', 'phone', 'confirm_mobile', 'Code from your phone', 'The code you received by SMS', 'Phone code', 'smsTAN', 'mpin', 'userpin', 'cardnum', 'card_num', 'Código de verificación', 'Bestätigungscode', 'Vendor code', 'mountain', ''];

test('the same rule as in the browser inside the app', () => {
  let secret = 0;
  for (const a of NAMES) for (const b of ['', ...NAMES]) for (const type of ['', 'text', 'tel', 'search', 'email', 'password']) for (const autocomplete of ['', 'postal-code', 'one-time-code', 'billing cc-number']) {
    const names = [a, b].filter(Boolean), field = {type, autocomplete, hint: names.join(' '), names};
    assert.equal(own.isSecret(field), app.isSecret(field), JSON.stringify(field));
    secret += own.isSecret(field) ? 1 : 0;
  }
  assert.ok(secret > 1000);
  for (const field of [{maxlength: '1'}, {maxlength: '2'}, {pattern: '[0-9]'}, {pattern: '\\d{1}'}, {pattern: '[0-9]*'}, {type: 'email', maxlength: '1'}, {type: 'number', maxlength: '1'}]) assert.equal(own.oneSign(field), app.oneSign(field));
  for (let n = 0; n < 100; n += 1) assert.equal(own.isRow(n), app.isRow(n));
});

test('a code stays one beside another name, and an ordinary code is none', () => {
  const secret = (...names) => own.isSecret({type: 'text', autocomplete: '', hint: names.join(' '), names});
  for (const names of [['verify-phone', 'Code'], ['confirm_mobile', 'code'], ['phone', 'code'], ['Code from your phone'], ['the code you received by SMS'], ['smsTAN'], ['mpin'], ['userpin'], ['card_num'], ['Código de verificación'], ['Bestätigungscode']]) assert.ok(secret(...names), names.join('|'));
  for (const names of [['code', 'Company code'], ['code', 'Vendor code'], ['code', 'Student code'], ['code', 'ICD-10 code'], ['code', 'Country code'], ['mountain'], ['spin']]) assert.ok(!secret(...names), names.join('|'));
});

// Firefox runs content scripts with a `globalThis` that is not `window`.
test('the other scripts find it on the window', async () => {
  const source = await readFile(new URL('./secret.js', import.meta.url), 'utf8');
  const window = {};
  new Function('window', 'document', 'globalThis', source)(window, undefined, {});
  assert.equal(typeof window.__webagentSecret.of, 'function');
});

let ids = 0;
const el = (nodeName, attributes = {}, children = [], more = {}) => ({nodeType: 1, nodeName, backendNodeId: ids += 1, attributes: Object.entries(attributes).flat(), children, ...more});
const text = nodeValue => ({nodeType: 3, nodeName: '#text', nodeValue});
const found = (...children) => own.inTree({nodeType: 9, nodeName: '#document', children}).size;

test('the fields of a DevTools tree', () => {
  assert.equal(found(el('INPUT', {type: 'PASSWORD'}), el('INPUT', {name: 'city'}), el('INPUT', {type: 'hidden', name: 'otp'}), el('BUTTON', {name: 'otp'})), 1);
  assert.equal(found(el('LABEL', {for: 'a'}, [text('Verification '), el('B', {}, [text('code')])]), el('INPUT', {id: 'a'})), 1);
  assert.equal(found(el('LABEL', {}, [text('PIN'), el('INPUT')])), 1);
  assert.equal(found(el('SPAN', {id: 's'}, [text('CVC')]), el('INPUT', {'aria-labelledby': 'x s'})), 1);
  assert.equal(found(el('SELECT', {autocomplete: 'cc-exp-month'}), el('SELECT', {name: 'code'}), el('TEXTAREA', {name: 'code'})), 1);
  assert.equal(found(el('DIV', {contenteditable: '', 'aria-label': 'One-time code'})), 1);
  const shadow = (type, ...children) => el('X-BOX', {}, [], {shadowRoots: [{nodeType: 11, nodeName: '#document-fragment', shadowRootType: type, children}]});
  assert.equal(found(shadow('closed', el('INPUT', {name: 'otp'}))), 1);
  assert.equal(found(...Array.from({length: 6}, () => shadow('open', el('INPUT', {maxlength: '1'})))), 6);
  assert.equal(found(...Array.from({length: 3}, () => el('INPUT', {maxlength: '1'}))), 0);
  const six = () => Array.from({length: 6}, () => el('INPUT', {maxlength: '1'}));
  assert.equal(found(el('FORM', {}, six()), el('FORM', {}, six()), el('FORM', {}, six())), 18);
  assert.equal(found(...Array.from({length: 81}, () => el('INPUT', {maxlength: '1'}))), 0);
  assert.equal(found(el('IFRAME', {}, [], {contentDocument: {nodeType: 9, nodeName: '#document', children: [el('INPUT', {name: 'code'})]}})), 1);
});

test('names without what a field holds, the browser\'s own parts, and a field that was secret once', () => {
  const names = new Map(), seen = [];
  const day = el('DIV', {id: 'day'}), date = el('INPUT', {type: 'date', name: 'birthday'}, [], {shadowRoots: [{nodeType: 11, nodeName: '#document-fragment', shadowRootType: 'user-agent', children: [day]}]});
  const button = el('DIV', {role: 'button'}, [text('Card '), el('B', {}, [text('number')]), el('TEXTAREA', {name: 'otp'}, [text('777111')])]);
  const radio = el('INPUT', {type: 'radio', id: 'r'}), label = el('LABEL', {for: 'r'}, [text('Text me a code '), el('INPUT', {name: 'otp'})]), city = el('INPUT', {name: 'city'});
  const root = {nodeType: 9, nodeName: '#document', children: [date, button, radio, label, city]};
  const nodes = own.inTree(root, {seen: node => seen.push(node), known: node => node === city, named: (node, name) => names.set(node, name)});
  assert.ok(seen.includes(day) && !nodes.has(day) && !nodes.has(date) && nodes.has(city));
  assert.equal(names.get(button), 'Card number');
  assert.equal(names.get(radio), 'Text me a code');
});
