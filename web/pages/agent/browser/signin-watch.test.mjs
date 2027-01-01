import test from 'node:test';
import assert from 'node:assert/strict';
import { createSignInWatch, QUIET_MS } from './signin-watch.js';

const SITE = 'https://shop.example';
const TYPED = ['typed', 'once'].join('-');
const field = (selector, value) => ({ selector, value, hint: selector });
const form = { passwords: [field('#pass', TYPED)], user: field('#user', 'ann'), code: false, signOut: false, signIn: false };
const empty = { ...form, passwords: [field('#pass', '')] };
const inside = { passwords: [], user: null, code: false, signOut: true, signIn: false };
const settle = () => new Promise((done) => { setTimeout(done, 5); });

/** One tab at a website, and what the server and the page hear. */
function make({ answers = {}, may = () => true, more = [] } = {}) {
  let during = null;
  const clock = { at: 1e12 };
  const page = { url: SITE + '/login', shows: empty, status: 200, looks: 0 };
  const entry = { id: 1, navigating: 0, loaded: page.url, tab: { url: () => page.url, evaluate: () => { page.looks++; return JSON.stringify(page.shows); }, lastResponse: () => ({ status: page.status }) } };
  const jar = [{ name: 'sid', value: 'a', domain: 'shop.example', path: '/', httpOnly: true, secure: true, hostOnly: true }];
  const sent = [];
  const told = [];
  const says = { ask: { offer: true, saved: null, signs_in: false, owner_only: false }, save: { saved: true, version: 'v1' }, renew: { renewed: true }, ...answers };
  const watch = createSignInWatch({ entries: () => [entry, ...more], may: (origin) => may(origin), cookies: () => jar, now: () => clock.at, wait: async (ms) => { clock.at += ms; during?.(page); }, tell: (cards) => told.push(cards),
    send: async (body) => { sent.push(body); const it = await says[body.action]; if (it instanceof Error) throw it; return it.status ? it : { status: 200, body: it }; } });
  const go = (url, shows, status = 200) => { Object.assign(page, { url, shows, status }); entry.loaded = url; };
  const pass = async (ms) => { for (let spent = 0; spent < ms; spent += 500) { clock.at += 500; watch.step(entry); await settle(); } };
  const type = () => { watch.person(entry, 'insert-text', TYPED, () => { page.shows = form; }); };
  const signIn = async () => { type(); watch.person(entry, 'key-down', { key: 'Enter' }, () => go(SITE + '/home', inside)); await pass(QUIET_MS + 1000); };
  return { meanwhile: (what) => { during = what; }, clock, page, entry, jar, sent, told, says, watch, go, pass, type, signIn, asked: (action) => sent.filter((body) => body.action === action) };
}

test('what was typed is read before Enter sends it, and the card names the website only', async () => {
  const it = make();
  await it.signIn();
  assert.deepEqual(it.told.at(-1), [{ id: 1, tab: 1, origin: SITE, password: true, update: false, ownerOnly: false }]);
  assert.ok(!JSON.stringify([it.told, it.sent]).includes(TYPED));
  assert.deepEqual(await it.watch.answer({ id: 1, yes: true }), { saved: true });
  assert.equal(it.asked('save')[0].replaces, null);
  assert.equal(it.asked('save')[0].login.password.value, TYPED);
  assert.deepEqual(it.told.at(-1), []);
  assert.ok((await it.watch.answer({ id: 1, yes: true })).problem, 'one answer for each card');
  assert.equal(it.asked('save').length, 1);
});

test('nothing is read where nobody typed, and nothing typed is read where the agent may not be', async () => {
  const idle = make();
  await idle.pass(5000);
  assert.equal(idle.page.looks, 0);
  const closed = make({ may: () => false });
  await closed.signIn();
  assert.deepEqual([closed.page.looks, closed.sent.length], [0, 0]);
});

test('a page that hides its form while it still checks brings no card before it stays quiet', async () => {
  const it = make();
  it.type();
  it.watch.person(it.entry, 'pointer-down', {}, () => { it.page.shows = { ...inside, signOut: false }; });
  await it.pass(1000);
  it.page.shows = empty; // the password was wrong
  await it.pass(5000);
  assert.equal(it.sent.length, 0);
});

test('an error page brings none', async () => {
  const it = make();
  it.type();
  it.watch.person(it.entry, 'key-down', { key: 'Enter' }, () => it.go(SITE + '/login', inside, 500));
  await it.pass(5000);
  assert.equal(it.sent.length, 0);
});

test('the server says no: no card, and no second question', async () => {
  const it = make({ answers: { ask: { offer: false } } });
  await it.signIn();
  it.go(SITE + '/login', empty);
  await it.signIn();
  assert.equal(it.asked('ask').length, 1);
  assert.ok(it.told.every((cards) => !cards.length));
});

test('the agent reads a website that is signed in: offered once, and not when a better one is saved', async () => {
  const it = make();
  it.go(SITE + '/home', inside);
  for (let i = 0; i < 2; i++) { it.watch.read(it.entry); await settle(); }
  assert.equal(it.told.at(-1)[0].password, false);
  await it.watch.answer({ id: 1, yes: false });
  it.watch.read(it.entry);
  await settle();
  assert.deepEqual([it.asked('ask').length, it.asked('save').length], [1, 0]);
  const better = make({ answers: { ask: { offer: true, saved: 'v0', signs_in: true } } });
  better.go(SITE + '/home', inside);
  better.watch.read(better.entry);
  await settle();
  assert.equal(better.told.length, 0);
});

test('a save that fails keeps nothing and says why', async () => {
  for (const [answer, says] of [[new Error('offline'), /could not be saved/], [{ status: 409, body: { error: 'Full.' } }, /^Full\.$/], [{ status: 500, body: { error: 'inner' } }, /could not be saved/]]) {
    const it = make({ answers: { save: answer } });
    await it.signIn();
    assert.match((await it.watch.answer({ id: 1, yes: true })).problem, says);
    it.jar[0].value = 'b';
    await it.pass(15_000);
    assert.equal(it.asked('renew').length, 0);
  }
});

test('a saved session is renewed until the server or the website ends it', async () => {
  const it = make();
  await it.signIn();
  await it.watch.answer({ id: 1, yes: true });
  await it.pass(12_000);
  assert.equal(it.asked('renew').length, 0, 'nothing new');
  it.jar[0].value = 'b';
  await it.pass(21_000);
  assert.deepEqual(it.asked('renew').map(({ version, cookies }) => [version, cookies[0].value]), [['v1', 'b']]);
  it.says.renew = new Error('offline');
  it.jar[0].value = 'c';
  await it.pass(21_000);
  it.says.renew = { renewed: true };
  await it.watch.hidden();
  assert.equal(it.asked('renew').at(-1).cookies[0].value, 'c', 'sent again after a lost connection');
  it.says.renew = { renewed: false }; // removed in the settings
  it.jar[0].value = 'd';
  await it.watch.hidden();
  const sent = it.sent.length;
  it.jar[0].value = 'e';
  await it.watch.hidden();
  assert.equal(it.sent.length, sent);
});

test('hiding the app sends a change once, and only one request is out at a time', async () => {
  const it = make();
  await it.signIn();
  await it.watch.answer({ id: 1, yes: true });
  it.jar[0].value = 'b';
  await it.watch.hidden();
  assert.equal(it.asked('renew').length, 1);
  let arrive;
  it.says.renew = new Promise((done) => { arrive = () => done({ renewed: true }); });
  it.jar[0].value = 'c';
  const first = it.watch.hidden();
  await settle();
  it.jar[0].value = 'd';
  await it.pass(15_000);
  assert.equal(it.asked('renew').length, 2);
  arrive();
  await first;
  await it.pass(15_000);
  assert.deepEqual(it.asked('renew').map(({ cookies }) => cookies[0].value), ['b', 'c', 'd']);
});

test('an Update names the sign-in the card spoke of', async () => {
  const it = make({ answers: { ask: { offer: true, saved: 'v0', signs_in: true } } });
  await it.signIn();
  assert.equal(it.told.at(-1)[0].update, true);
  await it.watch.answer({ id: 1, yes: true });
  assert.equal(it.asked('save')[0].replaces, 'v0');
});

test('a sign-out is never sent: not when the app is hidden right after it, nor with another tab that shows or hides it', async () => {
  const saved = async (more = []) => { const it = make({ more }); await it.signIn(); await it.watch.answer({ id: 1, yes: true }); it.jar[0].value = 'nobody'; return it; };
  const quick = await saved();
  quick.watch.step(quick.entry);
  quick.meanwhile((page) => { page.shows = { ...inside, signOut: false, signIn: true }; });
  await Promise.all([quick.watch.hidden(), quick.watch.hidden()]);
  assert.equal(quick.asked('renew').length, 0);
  const tab = (over, status = 200) => ({ id: 2, navigating: 0, loaded: SITE + '/', tab: { url: () => SITE + '/', evaluate: () => JSON.stringify({ ...inside, ...over }), lastResponse: () => ({ status }) }, ...(over.entry ?? {}) });
  for (const [why, other, sent] of [
    ['signed out there', tab({ signOut: false, signIn: true }), 0], ['an error page', tab({}, 500), 0], ['on its way', tab({ entry: { navigating: 1 } }), 0], ['another page loads', tab({ entry: { loaded: 'x' } }), 0],
    ['asleep', tab({ signIn: true, signOut: false, entry: { asleep: true } }), 1], ['signed in there', tab({}), 1],
  ]) {
    const it = await saved([other]);
    await it.pass(15_000);
    assert.equal(it.asked('renew').length, sent, why);
  }
});

test('the card goes with its tab, its time and the website\u2019s permission', async () => {
  let allowed = true;
  const ends = [(it) => it.watch.drop(it.entry), (it) => { it.clock.at += 300_000; it.watch.sweep(); }, (it) => { allowed = false; it.watch.changed(); }];
  for (const end of ends) {
    allowed = true;
    const it = make({ may: () => allowed });
    await it.signIn();
    assert.equal(it.told.at(-1).length, 1);
    end(it);
    assert.equal(it.told.at(-1).length, 0);
    assert.ok((await it.watch.answer({ id: 1, yes: true })).problem);
    assert.equal(it.asked('save').length, 0);
  }
});
