import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {BUILDS, packed} from './builds.js';
import {createSignInCards, QUIET_MS} from './sign-ins.js';
import {LOOK} from '../pages/agent/browser/signin.js';

const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const SHOP = 'https://shop.test', OTHER = 'https://other.test';
const field = (selector, value) => ({selector, value, hint: '', digits: false});
const form = (origin, user, password) => ({url: origin + '/login', passwords: [field('#pw', password)], user: field('#user', user),
  code: false, boxes: false, count: 2, plain: [], signOut: false, signIn: true});
const inside = origin => ({url: origin + '/home', passwords: [], user: null, code: false, boxes: false, count: 0, plain: [], signOut: true, signIn: false});
const settle = async () => { for (let i = 0; i < 12; i += 1) await null; };

// A server, a page and a person around the cards.
function world({offer = () => true, consent = async () => true, status = 200} = {}) {
  const w = {at: 1e6, url: SHOP + '/login', asked: [], sent: [], said: [], card: null, shownAt: 0};
  w.cards = createSignInCards({now: () => w.at, consent,
    ask: async (call, body) => {
      if (body.action === 'ask') { w.asked.push([call, body.origin]); return {status: 200, body: {offer: offer(call, body.origin), saved: null}}; }
      w.sent.push({call, ...body});
      return {status, body: status === 200 ? {saved: true, version: 'v'} : {error: 'no'}};
    },
    show: (_tab, card) => { w.card = card; }, say: (_tab, text) => w.said.push(text), stop: () => { w.stopped = (w.stopped || 0) + 1; }});
  w.hear = async (kind, look, more = {}) => { w.cards.hear(1, {kind, look: look && JSON.stringify(look), mine: true, ...more}, () => w.url, more.loaded ?? true); await settle(); };
  w.signIn = async (origin = SHOP, password = 'typed-word') => {
    w.url = origin + '/login';
    await w.hear('typed', form(origin, 'me', password));
    w.url = origin + '/home';
    await w.hear('look', inside(origin));
    w.at += QUIET_MS + 100;
    await w.hear('look', inside(origin));
  };
  return w;
}

test('the injected look is the one of the browser inside the app, and both builds carry the rules', () => {
  assert.ok(read('signin-look.js').endsWith(`window.__webagentSignInLook = () => ${LOOK};\n`));
  for (const {files} of Object.values(BUILDS)) {
    const source = new TextDecoder().decode(packed('sign-ins.js', new TextEncoder().encode(read('sign-ins.js'))));
    for (const [, name] of source.matchAll(/from '([^']+)'/g)) assert.ok(name.startsWith('./') && name.slice(2) in files, name);
    for (const [, name] of read(files['signin.js']).matchAll(/from '\.\/([^']+)'/g)) assert.ok(name in files, name);
  }
});

test('a sign-in is offered once it worked, and only the login goes out, once', async () => {
  const w = world();
  assert.equal(await w.cards.arm(1, w.url, 'call'), true);
  await w.signIn();
  assert.equal(w.card?.site, 'shop.test');
  assert.ok(!JSON.stringify(w.card).includes('typed-word'));
  const {id} = w.card;
  await w.hear('save', null, {id});
  await w.hear('save', null, {id});
  assert.equal(w.sent.length, 1);
  assert.deepEqual(Object.keys(w.sent[0]).sort(), ['action', 'call', 'login', 'origin', 'replaces']);
  assert.equal(w.sent[0].origin, SHOP);
  assert.ok(JSON.stringify(w.sent[0].login).includes('typed-word'));
  assert.equal(w.cards.holds(1), false);
});

test('nothing is offered where the server says no, for a failed sign-in, or after Not now, leaving, or handing back', async () => {
  const no = world({offer: () => false});
  assert.equal(await no.cards.arm(1, no.url, 'call'), false);
  await no.signIn();
  assert.equal(no.card, null);
  const failed = world();
  await failed.cards.arm(1, failed.url, 'call');
  await failed.hear('typed', form(SHOP, 'me', 'wrong'));
  failed.at += 5000;
  await failed.hear('look', form(SHOP, 'me', ''));
  assert.equal(failed.card, null);
  for (const how of ['refuse', 'leave', 'clear', 'late']) {
    const w = world();
    await w.cards.arm(1, w.url, 'call');
    await w.signIn();
    const {id} = w.card;
    if (how === 'refuse') await w.hear('refuse', null, {id});
    if (how === 'leave') { w.url = OTHER + '/'; await w.hear('look', inside(OTHER)); }
    if (how === 'clear') w.cards.clear();
    if (how === 'late') { w.at += 6 * 60_000; w.cards.sweep(); }
    assert.equal(w.card, null, how);
    await w.hear('save', null, {id});
    assert.deepEqual(w.sent, [], how);
    assert.equal(w.cards.holds(1), false, how);
  }
});

test('without the browser\'s consent, or when the site changed during its question, nothing goes out', async () => {
  let answer;
  for (const how of ['no', 'moved']) {
    const w = world({consent: () => new Promise(done => { answer = done; })});
    await w.cards.arm(1, w.url, 'call');
    await w.signIn();
    await w.hear('save', null, {id: w.card.id});
    if (how === 'moved') w.url = OTHER + '/';
    answer(how !== 'no');
    await settle();
    assert.deepEqual(w.sent, [], how);
  }
});

test('a look from one website is never taken for another one\'s, in either order', async () => {
  const w = world();
  await w.cards.arm(1, w.url, 'call');
  await w.hear('typed', form(OTHER, 'me', 'other-word'));
  assert.equal(w.cards.holds(1), false);
  await w.signIn();
  await w.hear('typed', form(OTHER, 'me', 'other-word'));
  await w.hear('save', null, {id: w.card.id});
  assert.ok(!JSON.stringify(w.sent).includes('other-word') && w.sent.length === 1);
});

test('what a page brought along, or a website refused, is not offered', async () => {
  const w = world();
  await w.cards.arm(1, w.url, 'call');
  await w.hear('press', form(SHOP, 'them', 'page-word'), {mine: false});
  assert.equal(w.cards.holds(1), false);
  await w.hear('typed', form(SHOP, 'me', 'typed-word'));
  for (let i = 0; i < 4; i += 1) { w.at += 1000; await w.hear('look', {...inside(SHOP), signOut: false}, {status: 401}); }
  assert.equal(w.card, null);
});

test('the card names the user, comes back on the next page, and not while the browser asks', async () => {
  let answer;
  const w = world({consent: () => new Promise(done => { answer = done; })});
  await w.cards.arm(1, w.url, 'call');
  await w.signIn();
  assert.equal(w.card.user, 'me');
  const {id} = w.card;
  w.card = null;
  await w.hear('look', inside(SHOP), {fresh: true});
  assert.equal(w.card.id, id);
  await w.hear('save', null, {id});
  w.at += 3000;
  await w.hear('look', inside(SHOP), {fresh: true});
  assert.equal(w.card, null);
  await w.hear('save', null, {id});
  answer(true);
  await settle();
  assert.equal(w.sent.length, 1);
  assert.ok(w.stopped);
});

test('a card stands no longer than five minutes after the typing', async () => {
  const w = world();
  await w.cards.arm(1, w.url, 'call');
  await w.hear('typed', form(SHOP, 'me', 'typed-word'));
  w.at += 4 * 60_000;
  await w.hear('look', inside(SHOP));
  w.at += 2000;
  await w.hear('look', inside(SHOP));
  assert.ok(w.card);
  w.at += 60_000;
  w.cards.sweep();
  assert.equal(w.card, null);
  assert.equal(w.cards.holds(1), false);
});

test('whatever order things happen in, only a login typed on that site after a shown card and a press goes out', async () => {
  let seed = 7;
  const random = n => { seed = (seed * 1103515245 + 12345) % 2147483648; return Math.floor(seed / 65536) % n; };
  let saves = 0;
  for (let round = 0; round < 4000; round += 1) {
    const gone = [];
    const w = world({offer: (_call, origin) => origin === SHOP, consent: async () => random(5) > 0});
    let control = false, typedHere = null, pressed = 0, origin = SHOP;
    for (let step = 0; step < 30; step += 1) {
      const before = w.sent.length, shown = w.card;
      const act = random(16);
      if (act === 0) { control = true; await w.cards.arm(1, w.url, 'call-' + random(2)); }
      else if (act === 1) { control = false; w.cards.clear(); typedHere = null; }
      else if (act === 2) { origin = random(2) ? SHOP : OTHER; w.url = origin + '/login'; if (control) await w.cards.arm(1, w.url, 'call-0'); }
      else if (act === 3 || act === 4) { const word = `word-${round}-${step}-${origin === SHOP ? 'shop' : 'other'}`; typedHere = word; await w.hear('typed', form(origin, 'me', word)); }
      else if (act === 5 || act === 6) { w.url = origin + '/home'; await w.hear('look', inside(origin), {loaded: random(4) > 0}); }
      else if (act === 7) w.at += [100, 700, 2000, 400_000][random(4)];
      // A whole sign-in, so that many rounds get as far as a card.
      else if (act >= 11) {
        const word = `word-${round}-${step}-${origin === SHOP ? 'shop' : 'other'}`; typedHere = word;
        await w.signIn(origin, word);
      }
      // A page that lies about its address, and a press for a card that is not there.
      else if (act === 8) await w.hear('look', inside(origin === SHOP ? OTHER : SHOP));
      else if (act === 9) await w.hear('save', null, {id: shown?.id ?? random(9)});
      else if (shown) await w.hear(random(2) ? 'refuse' : 'save', null, {id: shown.id});
      if (w.sent.length > before) {
        pressed += 1; saves += 1;
        const text = JSON.stringify(w.sent.at(-1));
        assert.ok(shown && control, 'only from a shown card while the person has control');
        assert.equal(w.sent.at(-1).origin, SHOP);
        assert.ok(text.includes('-shop') && !text.includes('-other'), text);
        assert.ok(typedHere);
        gone.push(text);
      }
      if (!control) assert.equal(w.cards.holds(1), false);
      if (!control) assert.equal(w.card, null);
      w.cards.sweep();
    }
    assert.equal(w.sent.length, pressed);
    assert.ok(!JSON.stringify([w.said, w.asked, w.card]).includes('word-'));
  }
  assert.ok(saves > 500, `the rounds reach a save (${saves})`);
});
