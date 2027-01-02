import test from 'node:test';
import assert from 'node:assert/strict';
import { createWebsitePass } from './website-pass.js';

/** The pass part with a website that answers `site.pass` (or is silent) and a server that lets in `site.user`. */
function fixture(site, kept = {}) {
  const store = { getItem: (key) => kept[key] ?? null, setItem: (key, value) => { kept[key] = value; }, removeItem: (key) => { delete kept[key]; } };
  const log = [];
  const pass = createWebsitePass({
    on: site.on !== false, key: 'person', askFor: 30, store: () => store,
    post: (type, data) => { log.push(type); if (site.pass !== undefined) queueMicrotask(() => pass.answer({ id: data.id, pass: site.pass, failed: site.failed })); },
    enter: async (given) => { log.push('enter ' + given); if (site.status) throw Object.assign(Error('no'), { status: site.status }); return { token: 't', expires_at: Date.now() / 1000 + 3600, user: { user_id: site.user } }; },
    shown: () => site.shown || '',
    arrived: async (value, same) => { log.push('arrived ' + value.user.user_id + (same ? ' again' : '')); },
    clear: async (last) => { log.push('clear ' + last); },
    restart: async (last) => { log.push('restart ' + last); },
    hide: (hidden) => { log.push(hidden ? 'hide' : 'show'); },
    renew: async () => { log.push('renew'); },
  });
  return { pass, log, kept };
}

test('a person comes in, is renewed in place, and is known on the next page', async () => {
  const site = { pass: 'p1', user: 'ann' };
  const { pass, log, kept } = fixture(site);
  assert.equal(pass.known(), false);
  assert.equal(await pass.attempt(), 'in');
  assert.equal(pass.here, true);
  site.shown = 'ann';
  assert.equal(await pass.attempt(), 'in');
  pass.stop();
  assert.deepEqual(log, ['pass-request', 'enter p1', 'arrived ann', 'pass-request', 'enter p1', 'arrived ann again']);
  assert.equal(fixture({}, kept).pass.known(), true);
});

test('somebody else: what the last person left is cleared before the new chat is drawn', async () => {
  const quiet = fixture({ pass: 'p', user: 'bob' }, { person: 'ann' });
  assert.equal(await quiet.pass.attempt(), 'in');
  quiet.pass.stop();
  assert.deepEqual(quiet.log, ['pass-request', 'enter p', 'clear ann', 'arrived bob']);
  // With a chat of somebody else on screen the chat loads again instead.
  const shown = fixture({ pass: 'p', user: 'bob', shown: 'guest' });
  await shown.pass.attempt();
  assert.deepEqual(shown.log, ['pass-request', 'enter p', 'restart ']);
  assert.equal(shown.kept.person, 'bob');
});

test('nobody signed in on the website ends the chat of the person who was', async () => {
  const site = { pass: 'p', user: 'ann' };
  const { pass, log, kept } = fixture(site);
  await pass.attempt();
  site.pass = null;
  assert.equal(await pass.attempt(), 'nobody');
  assert.equal(log.at(-1), 'restart ann');
  assert.equal(kept.person, undefined);
  assert.equal(pass.known(), false);
  const next = fixture({ pass: null }, { person: 'ann' });
  assert.equal(await next.pass.attempt(), 'nobody');
  assert.deepEqual(next.log, ['pass-request', 'clear ann']);
});

test('an error, silence or a refusal signs nobody out and lets nobody in', async () => {
  for (const [site, result] of [[{}, 'failed'], [{ pass: null, failed: true }, 'failed'], [{ pass: 7 }, 'failed'], [{ pass: 'p', status: 500 }, 'failed'], [{ pass: 'p', status: 403 }, 'refused']]) {
    const { pass, log, kept } = fixture(site, { person: 'ann' });
    assert.equal(await pass.attempt(), result, JSON.stringify(site));
    assert.equal(pass.here, false);
    assert.equal(kept.person, 'ann');
    assert.equal(log.some((line) => /clear|restart|arrived/.test(line)), false);
  }
});

test('after word of a sign-in the chat is hidden until a pass names the same person', async () => {
  for (const [change, result, last] of [[{}, 'in', 'show'], [{ user: 'bob', shown: 'ann' }, 'in', 'restart ann'], [{ status: 403 }, 'refused', 'restart ann'], [{ pass: null }, 'nobody', 'restart ann'], [{ status: 500 }, 'failed', 'enter p'], [{ pass: null, failed: true }, 'failed', 'pass-request']]) {
    const site = { pass: 'p', user: 'ann' };
    const { pass, log } = fixture(site);
    await pass.attempt();
    Object.assign(site, change);
    pass.doubt();
    assert.equal(log.at(-1), 'hide');
    assert.equal(pass.confirmed, false);
    assert.equal(await pass.attempt(), result, JSON.stringify(change));
    pass.stop();
    assert.equal(log.at(-1), last, JSON.stringify(change));
    assert.equal(pass.confirmed, result === 'in');
  }
  // Without anybody here there is nothing to hide, and a renewal by time hides nothing.
  const quiet = fixture({ pass: 'p', user: 'ann' });
  quiet.pass.doubt();
  await quiet.pass.attempt();
  quiet.pass.stop();
  assert.equal(quiet.log.includes('hide'), false);
});

test('another tab signed out or has somebody else: this one ends and leaves what that tab wrote', async () => {
  for (const next of ['', 'bob']) {
    const { pass, log, kept } = fixture({ pass: 'p', user: 'ann' });
    await pass.attempt();
    await pass.elsewhere('ann');
    assert.equal(pass.here, true);
    if (next) kept.person = next; else delete kept.person;
    await pass.elsewhere(next);
    assert.equal(log.at(-1), 'restart ann');
    assert.equal(kept.person, next || undefined);
  }
});

test('a sign-out in another tab wins over a sign-in under way in this one', async () => {
  const { pass, log } = fixture({ pass: 'p', user: 'ann' }, { person: 'ann' });
  const running = pass.attempt();
  await pass.elsewhere('');
  assert.equal(await running, 'nobody');
  assert.equal(log.some((line) => line.startsWith('arrived')), false);
  // Without one under way, and nobody here, there is nothing to end.
  const idle = fixture({ pass: 'p', user: 'ann' });
  await idle.pass.elsewhere('');
  assert.deepEqual(idle.log, []);
});

test('a sign-out while the server answers wins', async () => {
  const site = { pass: 'p', user: 'ann' };
  const { pass, log } = fixture(site);
  const running = pass.attempt();
  await pass.leave();
  assert.equal(await running, 'nobody');
  assert.equal(log.some((line) => line.startsWith('arrived')), false);
});

test('switched off: no pass is asked for, and what the last person left goes', async () => {
  const { pass, log } = fixture({ on: false }, { person: 'ann' });
  assert.equal(await pass.attempt(), 'nobody');
  await pass.switchedOff();
  assert.deepEqual(log, ['clear ann']);
});
