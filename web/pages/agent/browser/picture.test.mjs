// No small picture is made of a page with a secret typed in (picture.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { asksSecret, holdsSecret } from './picture.js';

const input = (type, value, more = {}) => ({ type, value, name: '', id: '', placeholder: '', getAttribute: (name) => more[name] ?? null, ...more });
/** A tab whose page has these fields, run as the engine would run the page's script. */
const tab = (fields, frames = [], shadow = null, words = {}) => {
  const page = (inputs, iframes, all = []) => ({ querySelectorAll: (what) => ({ input: inputs, iframe: iframes, '*': all })[what], getElementById: (id) => (words[id] ? { textContent: words[id] } : null) });
  const document = page(fields, frames.map((inside) => ({ get contentDocument() { if (!inside) throw Error('another website'); return page(inside, []); } })), shadow ? [{ shadowRoot: null }, { shadowRoot: page(shadow, []) }] : []);
  return { evaluate: (code) => new Function('document', `return ${code}`)(document) };
};

test('a filled password, code or card field is a secret, an empty one is not', () => {
  assert.equal(holdsSecret(tab([input('password', 'x')])), true);
  assert.equal(holdsSecret(tab([input('password', ''), input('text', 'Paris')])), false);
  assert.equal(holdsSecret(tab([input('text', 'x', { autocomplete: 'current-password' })])), true, 'a password shown in plain text');
  assert.equal(holdsSecret(tab([input('text', '4111', { name: 'card-number' })])), true);
  assert.equal(holdsSecret(tab([input('text', '123456', { name: 'otp_code' })])), true);
  assert.equal(holdsSecret(tab([input('hidden', 'x', { name: 'otp' })])), false);
  assert.equal(holdsSecret(tab([], [null, [input('password', 'x')]])), true, 'in a frame');
  assert.equal(holdsSecret(tab([], [], [input('password', 'x')])), true, 'in a shadow root');
  assert.equal(holdsSecret(tab([input('text', '4111', { name: 'f1', labels: [{ textContent: 'Card number' }] })])), true, 'named by its label only');
  assert.equal(holdsSecret(tab([input('text', '123', { 'aria-labelledby': 'a b' })], [], null, { b: 'CVC' })), true);
  assert.equal(holdsSecret(tab([input('text', 'Paris', { labels: [{ textContent: 'City' }] })])), false);
});

test('a field named only "code" and the boxes of a code are secrets, also with one box filled in', () => {
  const box = (value) => input('text', value, { maxlength: '1' });
  assert.equal(holdsSecret(tab([input('text', '123', { name: 'code' })])), true);
  assert.equal(holdsSecret(tab([input('text', 'SPRING', { name: 'code', placeholder: 'Discount code' })])), false);
  assert.equal(holdsSecret(tab([box('1'), box(''), box(''), box('')])), true);
  assert.equal(holdsSecret(tab([box('1'), box('2'), box('')])), false, 'too few for a code');
  const forms = [{}, {}, {}];
  assert.equal(holdsSecret(tab(Array.from({ length: 18 }, (_, at) => ({ ...box('1'), form: forms[at % 3] })))), true, 'three forms with six boxes each');
  assert.equal(holdsSecret(tab(Array.from({ length: 18 }, (_, at) => ({ ...box('1'), checkVisibility: () => at < 6 })))), true, 'six boxes show');
  assert.equal(holdsSecret(tab(Array.from({ length: 81 }, () => box('1')))), false, 'a sudoku');
});

test('a page that cannot be asked counts as one with a secret', () => {
  assert.equal(holdsSecret({ evaluate: () => { throw Error('busy'); } }), true);
  assert.equal(holdsSecret({ evaluate: () => 5 }), true);
});

test('an empty field for a secret that shows is one the person has to fill in', () => {
  const shows = { matches: () => false, closest: () => null, checkVisibility: () => true, getBoundingClientRect: () => ({ height: 20 }) };
  assert.equal(asksSecret(tab([input('password', '', shows)])), true);
  assert.equal(asksSecret(tab([input('text', '', { ...shows, id: 'userOtp' })])), true);
  assert.equal(asksSecret(tab([input('text', '', { ...shows, labels: [{ textContent: 'Verification code' }] })])), true);
  for (const field of [input('password', 'x', shows), input('password', '', { ...shows, checkVisibility: () => false }), input('password', '', { ...shows, matches: () => true }), input('password', '', { ...shows, closest: () => ({}) }), input('email', '', { ...shows, name: 'forgot_password_email' }), input('text', '', shows)]) assert.equal(asksSecret(tab([field])), false);
  assert.equal(asksSecret({ evaluate: () => { throw Error('busy'); } }), false);
});
