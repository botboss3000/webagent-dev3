import test from 'node:test';
import assert from 'node:assert/strict';
import { LOOK, STAND_MS, cookiesFor, createSignIns, HOLD_MS, originOf, seen } from './signin.js';

const SITE = 'https://shop.example';
const field = (selector, value, hint = selector) => ({ selector, value, hint });
const look = (over = {}) => ({ url: SITE + '/login', passwords: [], user: null, code: false, plain: false, signOut: false, signIn: false,
  count: (over.passwords?.length ?? 0) + (over.user ? 1 : 0), texts: over.user ? [over.user.selector] : [], ...over });
const form = (password = 'pw-1', over = {}) => look({ user: field('#user', 'ann'), passwords: [field('#pass', password)], ...over });
const cookie = (over = {}) => ({ name: 'sid', value: 'a', domain: 'shop.example', path: '/', expires: -1, httpOnly: true, secure: true, sameSite: 'Lax', hostOnly: true, ...over });
const inside = look({ url: SITE + '/home', signOut: true });
const ok = { ok: true, cookies: [cookie()] };

function make(allowed = new Set([SITE])) {
  const clock = { at: 1e12 };
  return { clock, allowed, its: createSignIns({ may: (origin) => allowed.has(origin), now: () => clock.at }) };
}
const signedIn = () => { const all = make(); all.its.typed(1, form()); all.card = all.its.offer(1, inside, ok); return all; };

test('a sign-in brings a card, and only Save gives the values out, once', () => {
  const { its, card } = signedIn();
  assert.deepEqual(card, { id: 1, tab: 1, origin: SITE, password: true });
  assert.ok(!JSON.stringify(card).includes('pw-1'));
  const got = its.take(card.id, inside.url, ok.cookies);
  assert.deepEqual(got.login, { url: SITE + '/login', user: { selector: '#user', value: 'ann' }, password: { selector: '#pass', value: 'pw-1' }, two_pages: false });
  assert.equal(its.take(card.id, inside.url, ok.cookies), null);
  assert.equal(its.holds(1), false);
});

test('no card after a wrong password, before a code, on an error page or without cookies', () => {
  for (const [page, state] of [[form(''), ok], [look({ code: true }), ok], [inside, { ...ok, ok: false }], [inside, { ok: true, cookies: [] }]]) {
    const { its } = make();
    its.typed(1, form());
    assert.equal(its.offer(1, page, state), null);
  }
  const { its } = make();
  its.typed(1, form());
  assert.equal(its.offer(1, look({ code: true }), ok), null);
  assert.equal(its.offer(1, inside, ok).password, true, 'after the code it comes');
});

test('codes, cards, new and repeated passwords are never held', () => {
  for (const hint of ['one-time-code', 'otp', 'otp_code', 'user_otp', 'otp1', 'otpcode', 'OTP Input', 'Log In Code', 'user Pin', 'pin_code', 'pincode', 'PIN', 'passcode', 'cc-csc cvc', 'new-password', 'Confirm password']) {
    const { its } = make();
    its.typed(1, form('123456', { passwords: [field('#p', '123456', hint)] }));
    assert.equal(its.holds(1), false, hint);
  }
  const { its } = make();
  its.typed(1, form());
  its.typed(1, form('a', { passwords: [field('#a', 'a'), field('#b', 'b')] }));
  assert.equal(its.holds(1), false);
});

test('a code in a field that does not say so is never held', () => {
  const code = (value, over = {}) => look({ passwords: [{ ...field('#x', value, 'x'), ...over }] });
  const read = (its, page, ...values) => { for (const value of values) its.typed(1, page(value)); return its.take(its.offer(1, inside, ok)?.id, inside.url, ok.cookies)?.login ?? null; };
  const mail = look({ url: SITE + '/who', user: field('#mail', 'ann@x.example') });
  // A user name, and then a code: read at any moment while it is typed.
  for (const [why, page, ...values] of [['digits', code, '1', '12'], ['8 digits', code, '12345678'], ['a field for digits', (value) => code(value, { digits: true }), 'a1']]) {
    const { its } = make();
    its.typed(1, mail);
    assert.equal(read(its, page, ...values), null, why);
  }
  const user = { user: field('#user', 'ann') };
  for (const [why, page, ...values] of [
    ['letters', code, 'A', 'A7', 'A7K2QX'], ['digits first', code, '4821', '4821A7'], ['nothing first', code, '', 'A7K2'], ['the user name still shows', (value) => look({ ...user, passwords: [field('#x', value)] }), 'A7K2'],
    ['a field of the same name', (value) => look({ passwords: [field('#pass', value, 'Enter what we sent you')] }), 'A7K2'], ['an empty user name', (value) => look({ user: field('#user', ''), passwords: [field('#x', value)] }), 'A7K2'],
  ]) {
    const { its } = make();
    its.typed(1, form());
    assert.equal(read(its, page, ...values), null, why);
    its.typed(1, code('R2D2', { selector: '#rec' }));
    assert.equal(its.offer(1, inside, ok)?.password ?? false, false, why + ': nor another one after it');
  }
  const { its } = make();
  its.typed(1, form());
  its.typed(1, code('A7K2'));
  its.typed(1, form('pw-2'));
  assert.equal(read(its, form, 'pw-2').password.value, 'pw-2', 'the next sign-in is asked about');
});

test('a password is held whole, also when it begins with digits, is long, or is typed again', () => {
  const pass = (value) => look({ url: SITE + '/pass', passwords: [field('#pass', value)] });
  for (const values of [['2024', '2024Summer'], ['123456789'], ['wrong', 'right-1'], ['', 'pw']]) {
    const { its } = make();
    its.typed(1, look({ url: SITE + '/who', user: field('#mail', 'ann') }));
    for (const value of values) its.typed(1, pass(value));
    const { login } = its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies);
    assert.deepEqual([login.user.value, login.password.value, login.url, login.two_pages], ['ann', values.at(-1), SITE + '/who', true]);
  }
  const { its } = make();
  its.typed(1, form('2024'));
  its.typed(1, pass('2024Summer'));
  assert.equal(its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies).login.two_pages, false, 'one page, tried again');
  const other = make().its;
  other.typed(1, form());
  other.typed(1, form('pw-2', { user: field('#user', 'bob'), passwords: [field('#p2', 'pw-2')] }));
  assert.equal(other.take(other.offer(1, inside, ok).id, inside.url, ok.cookies).login.user.value, 'bob', 'somebody else signs in');
});

test('another user name after going back is the one that is saved', () => {
  const who = (name, at) => look({ url: SITE + at, user: field('#mail', name) });
  const pass = (value, selector = '#pass') => look({ url: SITE + '/pass', passwords: [field(selector, value)] });
  for (const between of [[pass('wrong')], [pass('pw-1'), pass('A7K2', '#x')]]) {
    const { its } = make();
    for (const page of [who('ann', '/u'), ...between, who('bob', '/u?retry=1'), pass('pw-2')]) its.typed(1, page);
    const { login } = its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies);
    assert.deepEqual([login.user.value, login.password.value], ['bob', 'pw-2']);
  }
});

test('a name typed in another field after the sign-in keeps the card, and a password after it is nobody\'s', () => {
  const pass = (value) => look({ url: SITE + '/pass', passwords: [field('#pass', value)] });
  const { its } = make();
  for (const page of [look({ url: SITE + '/u', user: field('#mail', 'ann') }), pass('pw-1'), look({ url: SITE + '/home', user: field('#nick', 'Annie') })]) its.typed(1, page);
  const first = its.take(its.offer(1, inside, ok)?.id, inside.url, ok.cookies).login;
  assert.deepEqual([first.user.value, first.password.value, first.url], ['ann', 'pw-1', SITE + '/u']);
  for (const name of ['#mail2', '#help_email']) {
    const again = make().its;
    for (const page of [look({ url: SITE + '/u', user: field('#mail', 'ann') }), pass('wrong'), look({ url: SITE + '/other', user: field(name, 'bob') }), pass('p'), pass('pw-2')]) again.typed(1, page);
    assert.equal(again.offer(1, inside, ok), null, 'whose password it is stays open');
  }
});

test('a password shown in plain letters is no user name, and the one from before is not offered', () => {
  const ann = (at) => look({ url: SITE + at, user: field('#mail', 'ann') });
  const secret = (at, value, over) => look({ url: SITE + at, passwords: [field('#user_password', value)], ...over });
  const plain = (at, value) => look({ url: SITE + at, user: field('#user_password', value) });
  const both = secret('/login', 'wrong', { user: field('#user', 'ann') });
  for (const [why, ...pages] of [
    ['on the second page', ann('/u'), secret('/pass', 'Sum'), plain('/pass', 'Summer'), plain('/pass', 'Summer2024')],
    ['at another address', both, plain('/session', 'right')],
    ['in a field that is not read as a name', ann('/u'), secret('/pass', 'Sum'), look({ url: SITE + '/pass' })],
  ]) {
    const { its } = make();
    for (const page of pages) its.typed(1, page);
    assert.equal(its.offer(1, inside, ok)?.password ?? false, false, why);
  }
  const { its } = make();
  for (const page of [ann('/u'), secret('/pass', 'Sum'), plain('/pass', 'Summer'), secret('/pass', 'Summer2024')]) its.typed(1, page);
  const { login } = its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies);
  assert.deepEqual([login.user.value, login.password.value], ['ann', 'Summer2024'], 'hidden again');
});

test('a password shown in plain letters at another address, or in the field of the name, is not paired wrongly', () => {
  const ann = look({ url: SITE + '/u', user: field('#mail', 'ann') });
  const pass = (at, value, selector = '#pass') => look({ url: SITE + at, passwords: [field(selector, value)] });
  const both = look({ url: SITE + '/login', user: field('#user', 'ann'), passwords: [field('#pass', 'wrong')] });
  const one = (value) => look({ user: field('#field', value) });
  for (const [why, ...pages] of [
    ['one page', both, look({ url: SITE + '/session' })],
    ['two pages', ann, pass('/p', 'wrong'), look({ url: SITE + '/p?e=1' })],
    ['one field for both', one('ann'), pass('/login', 'wrong', '#field'), one('bob'), pass('/login', 'pw-2', '#field')],
  ]) {
    const { its } = make();
    for (const page of pages) its.typed(1, page);
    const card = its.offer(1, inside, ok), login = card && its.take(card.id, inside.url, ok.cookies)?.login;
    assert.ok(!login || login.user?.value !== 'ann', why);
  }
  const { its } = make();
  for (const page of [ann, pass('/p', 'Sum'), look({ url: SITE + '/p' }), pass('/p', 'Summer24')]) its.typed(1, page);
  const { login } = its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies);
  assert.deepEqual([login.user.value, login.password.value], ['ann', 'Summer24'], 'shown, hidden again');
});

test('a search right after signing in keeps the card where the page shows a way to sign out', () => {
  const { its } = make();
  its.typed(1, form());
  its.typed(1, look({ url: SITE + '/home', signOut: true }));
  assert.equal(its.offer(1, inside, ok).password, true);
});

test('a password shown in plain letters is wiped beside a hidden sign-out or a field for a code too', () => {
  const pass = (value, over) => look({ user: field('#user', 'ann'), passwords: [field('#pass', value)], ...over });
  for (const over of [{ signIn: true, signOut: true }, { code: true }, { boxes: true }]) {
    const { its } = make();
    its.typed(1, pass('wrong', over));
    its.typed(1, look({ user: field('#user', 'ann'), ...over }));
    assert.equal(its.offer(1, inside, ok), null, JSON.stringify(over));
  }
});

test('the first name given again ends the doubt about another one', () => {
  const { its } = make();
  for (const page of [form('wrong'), look({ url: SITE + '/other', user: field('#mail2', 'bob') }), look({ url: SITE + '/login', user: field('#user', 'ann') }), look({ passwords: [field('#pass', 'pw-2')] })]) its.typed(1, page);
  const { login } = its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies);
  assert.deepEqual([login.user.value, login.password.value], ['ann', 'pw-2']);
});

test('no card while the password may still show in plain letters, and none that stays when they type on', () => {
  const pass = (value, over) => look({ url: SITE + '/pass', passwords: [field('#pass', value)], ...over });
  const ann = look({ url: SITE + '/who', user: field('#mail', 'ann') });
  for (const [why, page] of [
    ['its own field', { url: SITE + '/other', texts: ['#pass'], count: 1 }], ['one named like a password', { url: SITE + '/other', texts: ['#p2'], plain: true, count: 3 }],
    ['one nothing tells of', { url: SITE + '/pass?show=1', texts: ['#p2'], count: 1 }],
  ]) {
    const { its } = make();
    its.typed(1, ann);
    its.typed(1, pass('Sum'));
    assert.equal(its.offer(1, look(page), ok), null, why);
    its.typed(1, pass('Summer24'));
    assert.equal(its.take(its.offer(1, inside, ok).id, inside.url, ok.cookies).login.password.value, 'Summer24', why + ', hidden again');
  }
  // The field was away for a moment, so the card came.
  for (const [why, page] of [['the same page', { url: SITE + '/pass', count: 1 }], ['another address', { url: SITE + '/other', texts: ['#pass'], count: 1 }]]) {
    const { its } = make();
    its.typed(1, ann);
    its.typed(1, pass('Sum'));
    const card = its.offer(1, look({ url: SITE + '/pass' }), ok);
    assert.equal(card.password, true);
    its.typed(1, look(page));
    assert.equal(its.stands(1, card.id), false, why);
    assert.equal(its.offer(1, inside, ok), null, why);
  }
  for (const over of [{}, { signIn: true, signOut: true }]) {
    const { its } = make();
    its.typed(1, ann);
    its.typed(1, pass('Sum'));
    const card = its.offer(1, look({ url: SITE + '/pass', ...over, signIn: false }), ok);
    assert.equal(its.offer(1, look({ url: SITE + '/pass', texts: ['#p2'], count: 1, ...over }), ok), null, 'it shows again');
    assert.equal(its.stands(1, card.id), false);
    assert.equal(its.offer(1, inside, ok)?.password, true, 'and nothing more was typed');
  }
  // Another name while a card that came too early stands.
  const { its } = make();
  its.typed(1, ann);
  its.typed(1, pass('Sum'));
  its.offer(1, look({ url: SITE + '/pass' }), ok);
  its.typed(1, look({ url: SITE + '/other', user: field('#mail2', 'bob') }));
  its.typed(1, look({ url: SITE + '/pass', texts: ['#p2'], count: 1 }));
  assert.equal(its.offer(1, inside, ok), null);
});

test('a card goes when they type on at its address, also with fewer fields', () => {
  const { its } = make();
  its.typed(1, form());
  const card = its.offer(1, look(), ok);
  its.typed(1, look({ texts: ['#p2'], count: 1 }));
  assert.equal(its.stands(1, card.id), false);
});

test('another name while the password shows never gets the first one\'s, nor the other way round', () => {
  const alone = look({ passwords: [field('#pass', 'pw-2')] }), bob = { user: field('#user', 'bob') };
  const end = (its) => { const card = its.offer(1, inside, ok), login = card && its.take(card.id, inside.url, ok.cookies)?.login; return login && [login.user.value, login.password.value]; };
  for (const shown of [{ ...bob, texts: ['#user', '#pass'], count: 2 }, { ...bob, plain: true }]) {
    const { its } = make();
    for (const page of [form('wrong'), look(shown), alone]) its.typed(1, page);
    assert.deepEqual(end(its), ['bob', 'pw-2']);
  }
  const { its } = make();
  for (const page of [form('wrong'), look({ user: field('#mail2', 'bob'), plain: true }), alone]) its.typed(1, page);
  assert.equal(end(its), null, 'in another field: whose it is stays open');
  // After a card that came too early.
  const early = make().its, pass = (over) => look({ url: SITE + '/pass', ...over });
  early.typed(1, look({ url: SITE + '/who', user: field('#mail', 'ann') }));
  early.typed(1, pass({ passwords: [field('#pass', 'Sum')] }));
  early.offer(1, pass(), ok);
  for (const page of [look({ url: SITE + '/other', user: field('#mail2', 'bob') }), pass({ texts: ['#pass'], count: 1 }), pass({ passwords: [field('#pass', 'pw-2')] })]) early.typed(1, page);
  assert.equal(end(early), null);
});

test('a card that is taken back does not bring the old name back', () => {
  const who = (at, selector, name) => look({ url: SITE + at, user: field(selector, name) });
  const pass = (value) => look({ url: SITE + '/p', passwords: [field('#pass', value)] }), shown = look({ url: SITE + '/p', texts: ['#pass'], count: 1 });
  const typed = (page) => (its) => its.typed(1, page), pause = (page) => (its) => its.offer(1, page, ok);
  for (const steps of [
    [typed(who('/u', '#mail', 'ann')), typed(pass('pw-1')), pause(look({ url: SITE + '/p' })), typed(who('/u', '#mail', 'bob')), pause(shown), typed(pass('pw-2'))],
    [typed(who('/u', '#mail', 'ann')), typed(pass('pw-1')), typed(who('/u2', '#mail2', 'bob')), pause(look({ url: SITE + '/wait' })), typed(shown), typed(pass('pw-2'))],
  ]) {
    const { its } = make();
    for (const step of steps) step(its);
    const card = its.offer(1, inside, ok), login = card && its.take(card.id, inside.url, ok.cookies)?.login;
    assert.notEqual(login?.user.value, 'ann');
  }
});

test('a sign-out that stood beside the password already says nothing later', () => {
  const pass = (over) => look({ url: SITE + '/pass', signOut: true, ...over }), shown = pass({ texts: ['input[type="text"]'], count: 1 });
  for (const steps of [(its) => its.offer(1, shown, ok), (its) => { its.offer(1, pass(), ok); its.typed(1, shown); }]) {
    const { its } = make();
    its.typed(1, look({ url: SITE + '/who', user: field('#mail', 'ann') }));
    its.typed(1, pass({ passwords: [field('input[type="password"]', 'Sum')] }));
    steps(its);
    assert.equal(its.holdsCard(1), false);
    its.typed(1, shown);
    assert.equal(its.offer(1, inside, ok), null);
  }
});

test('a card stays while they type elsewhere, and where the page shows a way to sign out', () => {
  for (const page of [look({ url: SITE + '/search', texts: ['#q'], count: 1 }), look({ url: SITE + '/login' }), look({ signOut: true, texts: ['#q'], count: 2 })]) {
    const { its } = make();
    its.typed(1, form());
    const card = its.offer(1, inside, ok);
    its.typed(1, page);
    assert.equal(its.stands(1, card.id), true);
  }
});

test('the page says which fields for text show and whether one is named like a password', () => {
  const page = answerOf({ id: 'q' }, { id: 'password', value: 'Sum' }, { type: 'password', id: 'p' });
  assert.deepEqual([page.count, page.plain, page.texts.length], [1, true, 1]);
  for (const its of [{ id: 'passport' }, { id: 'passenger' }, { type: 'email', name: 'forgot_password' }]) assert.equal(answerOf(its).plain, false, JSON.stringify(its));
});

test('a field named like a password is no user name', () => {
  for (const its of [{ id: 'user_password' }, { id: 'login_pw_text' }, { name: 'userPass' }, { id: 'user_secret' }, { id: 'loginHeslo' }]) assert.equal(answerOf({ ...its, value: 'Summer' }).user, null, JSON.stringify(its));
  assert.equal(answerOf({ id: 'username', value: 'ann' }).user.value, 'ann');
});

test('after a code nothing holds back what the agent finds', () => {
  const { its } = make();
  its.typed(1, form());
  its.typed(1, look({ passwords: [field('#x', 'A7K2')] }));
  assert.equal(its.offer(1, inside, ok), null);
  assert.equal(its.holds(1), false);
  assert.equal(its.offer(1, inside, { ...ok, agent: true }).password, false);
});

test('boxes for digits wait for a way to sign out: a code is typed there, or a postal code', () => {
  const { its } = make();
  its.typed(1, form());
  const boxes = look({ url: SITE + '/home', boxes: true });
  assert.equal(its.offer(1, boxes, ok), null);
  its.typed(1, { ...boxes, url: SITE + '/login' });
  assert.equal(its.offer(1, { ...boxes, signOut: true }, ok).password, true);
});

/** LOOK in a page with these fields: { type, name, ... } with the attributes as written. */
function answerOf(...fields) {
  const made = fields.map((its) => ({ type: 'text', name: '', id: '', value: '', placeholder: '', autocomplete: '', form: null, labels: [], checkVisibility: () => true, getBoundingClientRect: () => ({ height: 20 }), compareDocumentPosition: () => 4, getAttribute: (key) => its[key] ?? null, ...its }));
  const page = { querySelectorAll: (what) => (what === 'input' ? made : []) };
  return seen(new Function('document', 'location', 'CSS', 'return ' + LOOK)(page, { href: SITE }, { escape: (it) => it }), SITE);
}

test('what the page is asked tells codes from postal codes', () => {
  for (const its of [{ name: 'otp_code' }, { name: 'userOtp' }, { id: 'OTPInput' }, { id: 'OTPcode' }, { id: 'SMScode' }, { autocomplete: 'one-time-code' }]) assert.equal(answerOf(its).code, true, JSON.stringify(its));
  for (const its of [{ name: 'pincode' }, { placeholder: 'Enter PIN code' }, { name: 'zip', inputmode: 'numeric', maxlength: '5' }]) assert.equal(answerOf(its).code, false, JSON.stringify(its));
  for (const its of [{ inputmode: 'numeric', maxlength: '6' }, { pattern: '[0-9]*', maxlength: '6' }, { pattern: '\\d{6}', maxlength: '6' }, { pattern: '^[0-9]{6}$', maxlength: '6' }]) assert.equal(answerOf(its).boxes, true, JSON.stringify(its));
  assert.equal(answerOf(...Array(6).fill({ maxlength: '1' })).boxes, true);
  assert.equal(answerOf({ name: 'q' }, { name: 'amount', inputmode: 'numeric' }).boxes, false);
  const [a, b] = answerOf({ type: 'password', name: 'userPIN', inputmode: 'numeric' }, { type: 'password', name: 'pw' }).passwords;
  assert.deepEqual([a.hint, a.digits, b.digits], ['user PIN', true, false]);
});

test('words that only contain those letters are a password all the same', () => {
  for (const hint of ['current-password', 'shopping_password', 'spinner', 'hotpass', 'current-password pw Opinion']) {
    const { its } = make();
    its.typed(1, form('pw', { passwords: [field('#p', 'pw', hint)] }));
    assert.equal(its.holds(1), true, hint);
  }
});

test('a password shown in plain letters meanwhile is dropped, as it may have been changed', () => {
  const { its } = make();
  its.typed(1, form('pw'));
  its.typed(1, look({ user: field('#user', 'ann') }));
  assert.equal(its.offer(1, inside, ok), null);
});

test('a code at the same address is the next step, not the password in plain letters', () => {
  const { its } = make();
  its.typed(1, form());
  its.typed(1, look({ code: true, user: field('#code', '123456', 'one-time-code') }));
  assert.equal(its.offer(1, inside, ok).password, true);
});

test('a user name on the page before belongs to the password', () => {
  const { its } = make();
  its.typed(1, look({ user: field('#mail', 'ann@x.example') }));
  for (const password of ['p', 'pw']) its.typed(1, look({ url: SITE + '/login/2', passwords: [field('#pass', password)] }));
  const card = its.offer(1, inside, ok);
  assert.deepEqual(its.take(card.id, inside.url, ok.cookies).login, { url: SITE + '/login', user: { selector: '#mail', value: 'ann@x.example' }, password: { selector: '#pass', value: 'pw' }, two_pages: true });
});

test('a password of another address, or without a user name, is not saved, the session is', () => {
  const other = make(new Set([SITE, 'https://accounts.example']));
  other.its.typed(1, form('pw', { url: 'https://accounts.example/' }));
  assert.equal(other.its.offer(1, inside, ok).password, false);
  const { its } = make();
  its.typed(1, form('pw', { user: null }));
  const card = its.offer(1, inside, ok);
  assert.equal(its.take(card.id, inside.url, ok.cookies).login, null);
});

test('a website already signed in is offered only when the agent reads it and it shows a way out', () => {
  const { its } = make();
  assert.equal(its.offer(1, inside, ok), null);
  assert.equal(its.offer(1, look({ url: SITE + '/' }), { ...ok, agent: true }), null);
  assert.equal(its.offer(1, inside, { ...ok, agent: true }).password, false);
});

test('not allowed: nothing is held or offered, also when that changes before Save', () => {
  const none = make(new Set());
  none.its.typed(1, form());
  assert.equal(none.its.holds(1), false);
  assert.equal(none.its.offer(1, inside, { ...ok, agent: true }), null);
  const atSave = signedIn();
  atSave.allowed.clear();
  assert.equal(atSave.its.take(atSave.card.id, inside.url, ok.cookies), null);
  atSave.allowed.add(SITE);
  assert.equal(atSave.its.take(atSave.card.id, inside.url, ok.cookies), null, 'wiped, not only refused');
  const waiting = signedIn();
  waiting.allowed.clear();
  waiting.its.sweep();
  assert.equal(waiting.its.holds(1), false);
});

test('a card ends with its page, its time, a new password or Not now', () => {
  const moved = signedIn();
  assert.equal(moved.its.take(moved.card.id, 'https://other.example/', ok.cookies), null);
  assert.equal(moved.its.holds(1), false);
  const late = signedIn();
  late.clock.at += HOLD_MS;
  assert.equal(late.its.take(late.card.id, inside.url, ok.cookies), null);
  const again = signedIn();
  again.its.typed(1, form('pw-2'));
  assert.equal(again.its.take(again.card.id, inside.url, ok.cookies), null);
  const no = signedIn();
  assert.equal(no.its.refuse(no.card.id), SITE);
  assert.equal(no.its.holds(1), false);
  no.its.typed(1, form());
  assert.equal(no.its.offer(1, inside, ok), null);
  assert.equal(no.its.holds(1), false, 'nor is anything held for it');
  const left = signedIn();
  left.its.sweep();
  assert.equal(left.its.holds(1), true);
  left.its.drop(1);
  assert.equal(left.its.take(left.card.id, inside.url, ok.cookies), null);
});

/** What is sent when the same is seen twice, as the second look decides. */
const renew = ({ its, clock }, page, cookies) => its.renew(SITE, [page], cookies) ?? (clock.at += STAND_MS, its.renew(SITE, [page], cookies));

test('only a saved session that is still signed in is renewed', () => {
  const start = () => { const all = signedIn(); all.its.saved(all.its.take(all.card.id, inside.url, ok.cookies), 'v1'); return all; };
  const newer = [cookie({ value: 'b' })];
  assert.equal(renew(signedIn(), inside, newer), null, 'not before Save');
  const good = start();
  assert.equal(renew(good, inside, ok.cookies), null, 'nothing new');
  assert.equal(good.its.renew(SITE, [inside], newer), null, 'not at the first sight of a change');
  assert.equal(good.its.renew(SITE, [inside], newer), null, 'nor in the same moment');
  good.clock.at += STAND_MS;
  assert.equal(good.its.renew(SITE, [inside], newer).cookies[0].value, 'b');
  assert.equal(renew(good, inside, newer), null);
  for (const [why, page, cookies] of [
    ['password field', form(''), newer],
    ['sign in where sign out stood', look({ signIn: true }), newer],
    ['the protected cookie is empty', inside, [cookie({ value: '' })]],
    ['the protected cookie is gone', inside, [cookie({ name: 'visitor', httpOnly: false })]],
  ]) {
    const all = start();
    assert.equal(renew(all, page, cookies), null, why);
    assert.equal(renew(all, inside, [cookie({ value: 'c' })]), null, why + ': it does not start again by itself');
  }
  const unsure = start();
  const neither = look({ url: SITE + '/' });
  assert.equal(renew(unsure, neither, newer), null, 'a page that shows neither may be one after a sign-out');
  for (const other of [neither, look({ url: SITE + '/', signIn: true, signOut: true })]) assert.equal(unsure.its.renew(SITE, [inside, other], newer) ?? (unsure.clock.at += STAND_MS, unsure.its.renew(SITE, [inside, other], newer)), null, 'nor with one of several');
  unsure.its.renew(SITE, [inside], newer);
  unsure.its.renew(SITE, [neither], newer);
  unsure.clock.at += STAND_MS;
  assert.equal(unsure.its.renew(SITE, [inside], newer), null, 'the time counts anew');
  assert.equal(renew(unsure, inside, newer).cookies[0].value, 'b', 'signed in all the same: it goes on');
  const gone = start();
  gone.allowed.clear();
  assert.equal(renew(gone, inside, newer), null);
  gone.allowed.add(SITE);
  assert.equal(renew(gone, inside, newer), null);
  for (const end of ['clear', 'stop']) { const all = start(); all.its[end](SITE, 'v1'); assert.equal(renew(all, inside, newer), null, end); }
  const other = start();
  other.its.typed(1, form('', { passwords: [field('#a', 'a'), field('#b', 'b')] })); // no password to hold, yet one is typed
  assert.equal(other.its.renews(SITE), false);
  other.its.typed(1, form('pw-2'));
  assert.equal(renew(other, inside, newer), null, 'signing in again may be another account');
  assert.equal(other.its.offer(1, inside, ok).password, true);
});

test('a sign-out seen in any tab, or between two looks, ends it before anything is sent', () => {
  const start = () => { const all = signedIn(); all.its.saved(all.its.take(all.card.id, inside.url, ok.cookies), 'v1'); return all.its; };
  const out = look({ url: SITE + '/', signIn: true });
  const anonymous = [cookie({ value: 'nobody' })];
  const between = start();
  assert.equal(between.renew(SITE, [inside], anonymous), null);
  assert.equal(between.renew(SITE, [out], anonymous), null);
  assert.equal(between.renews(SITE), false);
  const old = start();
  assert.equal(old.renew(SITE, [inside, out], anonymous), null);
  assert.equal(old.renews(SITE), false);
});

test('a password typed while Save is on its way keeps the next account out of this one', () => {
  const { its, card } = signedIn();
  const sent = its.take(card.id, inside.url, ok.cookies);
  its.typed(1, form('pw-2'));
  its.saved(sent, 'v1');
  assert.equal(its.renews(SITE), false);
});

test('a card for the session alone goes when the website no longer shows a way out', () => {
  const { its } = make();
  assert.equal(its.offer(1, inside, { ...ok, agent: true }).password, false);
  assert.equal(its.offer(1, look({ url: SITE + '/' }), ok), null);
  assert.equal(its.holds(1), false);
});

test('what the device keeps holds the answers and no typed value', () => {
  const { its, card } = signedIn();
  its.typed(2, form('pw-3'));
  its.saved(its.take(card.id, inside.url, ok.cookies), 'v1');
  const kept = its.keeps();
  assert.ok(!/pw-|"a"/.test(JSON.stringify(kept)), JSON.stringify(kept));
  const clock = { at: 1e12 };
  const next = createSignIns({ may: () => true, kept, now: () => clock.at });
  assert.equal(renew({ its: next, clock }, inside, ok.cookies).version, 'v1');
  its.stop(SITE, 'v0');
  assert.equal(its.renews(SITE), true);
});

test('a page that offers to sign in has not been signed in to', () => {
  const { its } = make();
  its.typed(1, form());
  assert.equal(its.offer(1, look({ url: SITE + '/', signIn: true }), ok), null);
  assert.equal(its.holds(1), true);
});

test('the address is the tab\u2019s, whatever the page says of itself', () => {
  const says = JSON.stringify({ ...form(), url: 'https://bank.example/' });
  assert.equal(seen(says, SITE + '/login').url, SITE + '/login');
  for (const odd of ['', 'null', '{}', '{"passwords":1}', undefined]) assert.equal(seen(odd, SITE), null);
});

test('only cookies this website gets go along', () => {
  const names = cookiesFor([
    cookie({ name: 'own' }), cookie({ name: 'top', domain: '.example', hostOnly: false }), cookie({ name: 'parent', domain: '.shop.example', hostOnly: false }), cookie({ name: 'parents-own', domain: 'example' }),
    cookie({ name: 'below', domain: 'a.shop.example' }), cookie({ name: 'other', domain: 'bad.example' }), cookie({ name: 'like', domain: 'hop.example', hostOnly: false }),
    cookie({ name: 'old', expires: 1 }), cookie({ name: 'part', partitionKey: 'x' }),
  ], SITE).map(({ name }) => name);
  assert.deepEqual(names, ['own', 'parent']);
  assert.equal(cookiesFor([cookie({ hostOnly: false })], SITE)[0].domain, '.shop.example');
  assert.equal(cookiesFor(Array.from({ length: 200 }, () => cookie()), SITE).length, 150);
  for (const url of ['http://shop.example/', 'https://' + 'a:b' + '@shop.example/', 'about:blank', 'no']) assert.equal(originOf(url), '');
});
