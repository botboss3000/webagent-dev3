// Browser fixture: people signed in on a client's website use its chat as themselves (docs/website-sign-in.md), in a
// phone's and a computer's frame. The website and the app stand on two origins and load the shipped loader and chat;
// the server is a stand-in that lets in the person a pass names. What a shared computer keeps is looked at directly.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { CONFIG, start, withChat } from '../chat/sharing/__fixtures__/shared-chat.mjs';

const plain = { left: [], center: [], right: [] };
const DESCRIPTOR = { agent: { id: 'a', name: 'Fixture' }, config: {}, visitors: true, guests_only: true, guest_scope: 'group-1', sign_in: { website: true }, welcome: null, guest_notice: null,
  widget: { layout: 'floating', window: { width: 440, width_unit: 'px', height: 620, height_unit: 'px', min_width: 300, min_height: 320, resizable: true, movable: true },
    launcher: { mode: 'button', shape: 'circle', position: 'right', icon: 'bot', accent: '#4f46e5', label: 'Chat', aria_label: 'Open chat', draggable: false } },
  web_chat: { 'chat-shell.json': { ...CONFIG['chat-shell'], chat_is: 'embed', narrow_follows_mobile: false }, 'chat-header.json': { controls: CONFIG['chat-header'].controls, rows: [{ ...plain, right: ['session-title', 'window-minimize', 'window-close'] }, plain, plain] }, 'chat-footer.json': CONFIG['chat-footer'], 'chat-messages.json': CONFIG['chat-messages'] } };
const SAID = { ann: 'Where is the order of Ann?', bob: 'Where is the order of Bob?', guest: 'A visitor asks' };
const ends = (seconds = 3600) => Date.now() / 1000 + seconds;

/** `state.who` is signed in on the website; `state.tag` is added to the loader's tag. */
async function onWebsite({ width, state = {} }, body) {
  let site = null;
  const at = { who: 'ann', tag: 'data-identify="chatPass"', seconds: 3600, ...state };
  const api = ({ method, at: path, body: sent, url }) => {
    if (path.endsWith('/descriptor')) return [200, { ...DESCRIPTOR, ...at.descriptor }];
    if (path.endsWith('/access-mode')) return [200, { guest_access: true }];
    if (path.endsWith('/identify')) {
      if (at.refuse) return [at.refuse, { error: 'This sign-in was not accepted.' }];
      at.user = sent.pass.replace('pass-of-', '');
      return [200, { token: 'token-' + at.user, expires_at: ends(at.seconds), user: { user_id: at.user, user: at.user, is_guest: false } }];
    }
    if (path.endsWith('/sign-out')) return [200, { signed_out: true }];
    if (path.endsWith('/guest') || path.endsWith('/resume')) { at.user = 'guest'; return [200, { token: 'token-guest', resume_token: 'kept-guest', expires_at: ends(), user: { user_id: 'guest', is_guest: true } }]; }
    if (path.endsWith('/main-chat/open')) return at.ended ? [401, { error: 'Authentication required' }] : [200, {}];
    const session = { id: 'chat-' + at.user, agent_id: 'a', title: 'Chat of ' + at.user, history_revision: 1 };
    if (path === '/sessions') return [200, { sessions: [session] }];
    if (path.endsWith('/messages') && method === 'POST') { at.sent = [...(at.sent || []), [at.user, sent.text]]; return [200, { id: 'sent', run_id: 'run' }]; }
    if (path === `/sessions/${session.id}`) return [200, { session, messages: [{ id: 'm-' + at.user, seq: 1, role: 'user', content: SAID[at.user], created_at: 1766740000 }], first_seq: 1, last_seq: 1, history_revision: 1, runs: [], components: [], access: { can_send: true, can_control: true, can_manage_queue: true } }];
    if (path.endsWith('/sharing')) return [200, { ...start().sharing, participants: [] }];
    if (url.searchParams.get('view') === 'news') return [404, { error: 'Session not found' }];
    return null;
  };
  try {
    await withChat({ phone: width < 800, width, api, state: {}, open: async ({ page, base }) => {
      const app = base.replace('127.0.0.1', 'localhost');
      site = createServer((request, response) => {
        if (request.url === '/chat-pass') { at.asked = (at.asked || 0) + 1; response.writeHead(at.broken ? 500 : 200, { 'content-type': 'application/json' }); response.end(JSON.stringify({ pass: at.who ? 'pass-of-' + at.who : null })); return; }
        response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        response.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Client</title>
          <script>async function chatPass() { const r = await fetch('/chat-pass'); if (!r.ok) throw Error('No pass'); return (await r.json()).pass; }</script>
          <h1>Shop</h1><script src="${app}/web/embed/loader.js" data-agent="a" ${at.tag}></script>`);
      });
      await new Promise((resolve) => site.listen(0, '127.0.0.1', resolve));
      at.url = `http://127.0.0.1:${site.address().port}/`;
      await page.goto(at.url);
    } }, async (given) => {
      const { page, press, calls } = given;
      const frame = page.frameLocator('iframe');
      const inside = () => page.frames().find((one) => one.url().includes('/embed/a'));
      const count = (end) => calls.filter((call) => call.path.endsWith(end)).length;
      const launch = async () => { await press(page.locator('.wa-launcher-main')); await frame.locator('.composer-input').waitFor(); };
      const said = (who) => frame.getByText(SAID[who]);
      /** Everything the chat keeps in this browser, as one text. */
      const kept = () => inside().evaluate(async () => {
        const rows = [];
        for (const { name } of await indexedDB.databases()) {
          const db = await new Promise((resolve) => { const open = indexedDB.open(name); open.onsuccess = () => resolve(open.result); });
          for (const store of db.objectStoreNames) rows.push(...await new Promise((resolve) => { const all = db.transaction(store).objectStore(store).getAll(); all.onsuccess = () => resolve(all.result); }));
          db.close();
        }
        return JSON.stringify([{ ...localStorage }, { ...sessionStorage }, rows]);
      });
      const shot = async (label) => { if (process.env.SHOTS) { await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/website-sign-in-${label}-${width}.png` }); } };
      await page.waitForFunction(() => window.WebAgentWidget);
      await page.locator('.wa-launcher-main').waitFor();
      await body({ ...given, at, frame, inside, count, launch, said, kept, shot });
    });
  } finally {
    site?.closeAllConnections();
    if (site) await new Promise((resolve) => site.close(resolve));
  }
}

for (const width of [360, 1280]) {
  test(`${width}px: comes in on opening the chat, leaves nothing behind, and signs out`, async () => {
    await onWebsite({ width }, async ({ page, at, frame, count, launch, said, kept, shot, calls }) => {
      await page.waitForTimeout(400);
      assert.equal(count('/identify') + count('/guest') + (at.asked || 0), 0, 'looking at the page asks nothing and makes no account');
      await launch();
      await said('ann').waitFor();
      assert.equal(count('/identify'), 1);
      const { body } = calls.find((call) => call.path.endsWith('/identify'));
      assert.deepEqual([body.pass, body.origin, 'guest_token' in body], ['pass-of-ann', new URL(at.url).origin, false]);
      await frame.locator('.composer-input').fill('Half a secret question');
      await shot('in');
      const text = await kept();
      for (const mark of ['pass-of-', 'token-ann', 'Half a secret', SAID.ann]) assert.equal(text.includes(mark), false, `${mark} is kept: ${text}`);
      // The next page of the website knows them without the chat being opened.
      await page.reload();
      await said('ann').waitFor({ state: 'attached' });
      await launch();
      await page.evaluate(() => WebAgentWidget.signOut());
      await said('ann').waitFor({ state: 'detached' });
      await page.waitForFunction(() => document.querySelector('[data-webagent-widget]'));
      await frame.locator('.composer-input').waitFor();
      assert.equal(count('/sign-out'), 1);
      assert.doesNotMatch(await kept(), /ann|order of/);
      assert.equal(await frame.locator('.composer-input').inputValue(), '');
      // The page does not bring them back by itself; the chat is a visitor's now.
      assert.equal(count('/identify'), 2);
      await frame.locator('.composer-input').fill('Hello');
      await frame.locator('.composer-btn-send').click();
      await said('guest').waitFor();
      await shot('out');
    });
  });
}

test('somebody else signs in on the same computer: nothing of the one before is seen', async () => {
  await onWebsite({ width: 360 }, async ({ page, at, launch, said, kept }) => {
    await launch();
    await said('ann').waitFor();
    at.who = 'bob';
    await page.evaluate(() => WebAgentWidget.identify(chatPass).catch((error) => error.message));
    await said('bob').waitFor();
    assert.equal(await said('ann').count(), 0);
    assert.doesNotMatch(await kept(), /ann|order of Ann/);
    // The website's own sign-out without a word to the chat: found out on its next page.
    at.who = null;
    await page.reload();
    await page.waitForTimeout(800);
    await launch();
    assert.equal(await said('bob').count(), 0);
    assert.doesNotMatch(await kept(), /bob/);
  });
});

test('somebody else signs in there and is not let in: the chat of the one before is not seen', async () => {
  for (const width of [360, 1280]) {
    await onWebsite({ width }, async ({ page, press, at, frame, count, launch, said, kept, shot }) => {
      await launch();
      await said('ann').waitFor();
      const identify = () => page.evaluate(() => WebAgentWidget.identify(chatPass).then((done) => done, (error) => error.message));
      await page.evaluate(() => { window.cleared = 0; WebAgentWidget.on('attention-clear', () => { window.cleared++; }); });
      // No pass comes: hidden, and it stays so.
      Object.assign(at, { who: 'bob', broken: true });
      assert.match(String(await identify()), /could not be confirmed/);
      assert.equal(await said('ann').isVisible(), false);
      assert.equal(await frame.locator('.composer-input').isVisible(), false);
      await frame.getByText('Your sign-in on this website could not be confirmed here.').waitFor();
      assert.ok(await page.evaluate(() => window.cleared) > 0, 'the bubble beside the button about her chat goes too');
      await shot('unsure');
      await press(frame.getByRole('button', { name: 'Close' }));
      await page.locator('iframe').waitFor({ state: 'hidden' });
      await press(page.locator('.wa-launcher-main'));
      assert.equal(await said('ann').isVisible(), false, 'opening it again shows nothing either');
      // Ann herself after all: her chat is back as it was.
      Object.assign(at, { who: 'ann', broken: false });
      assert.deepEqual(await identify(), { signed_in: true });
      assert.equal(await said('ann').isVisible(), true);
      assert.equal(await frame.getByText('could not be confirmed').count(), 0);
      // Bob's pass is refused: her chat ends.
      Object.assign(at, { who: 'bob', refuse: 403 });
      assert.notDeepEqual(await identify(), { signed_in: true });
      await said('ann').waitFor({ state: 'detached' });
      await frame.locator('.composer-input').waitFor();
      assert.equal(count('/sign-out'), 1);
      assert.doesNotMatch(await kept(), /ann|order of/);
    });
  }
});

test('signing out in one tab ends the chat in the other', async () => {
  await onWebsite({ width: 1280 }, async ({ page, at, launch, said, kept }) => {
    await launch();
    await said('ann').waitFor();
    const other = await page.context().newPage();
    await other.goto(at.url);
    await other.frameLocator('iframe').getByText(SAID.ann).waitFor({ state: 'attached' });
    at.who = null;
    await other.evaluate(() => WebAgentWidget.signOut());
    await said('ann').waitFor({ state: 'detached' });
    await page.waitForTimeout(500);
    assert.doesNotMatch(await kept(), /ann|order of/);
    await other.close();
  });
});

test('a guest who signs in on the website goes on as that person', async () => {
  await onWebsite({ width: 1280, state: { who: null } }, async ({ page, at, frame, launch, said, kept, calls }) => {
    await launch();
    await frame.locator('.composer-input').fill('Hello');
    await frame.locator('.composer-btn-send').click();
    await said('guest').waitFor();
    assert.match(await kept(), /kept-guest/);
    at.who = 'ann';
    await page.evaluate(() => WebAgentWidget.identify(chatPass).catch(() => {}));
    await said('ann').waitFor();
    assert.equal(calls.find((call) => call.path.endsWith('/identify')).body.guest_token, 'kept-guest');
    assert.doesNotMatch(await kept(), /kept-guest/);
  });
});

test('a sign-in whose credential ends at once leaves a chat that can sign in again', async () => {
  await onWebsite({ width: 1280, state: { who: null } }, async ({ page, at, frame, launch, said }) => {
    await launch();
    await frame.locator('.composer-input').fill('Hello');
    await frame.locator('.composer-btn-send').click();
    await said('guest').waitFor();
    await frame.locator('.composer-input').fill('Where is it?');
    // The guest goes on as a person with the same ID, so their chat is open when the sign-in asks for its things.
    Object.assign(at, { who: 'guest', ended: true });
    const answer = page.evaluate(() => Promise.race([WebAgentWidget.identify(chatPass).then(() => 'in', () => 'failed'), new Promise((done) => setTimeout(done, 4000, 'stuck'))]));
    assert.notEqual(await answer, 'stuck');
    at.ended = false;
    // What was typed meanwhile is still there and goes out.
    await frame.locator('.composer-btn-send').click();
    for (let tries = 0; !at.sent?.some(([, text]) => text === 'Where is it?') && tries < 50; tries += 1) await page.waitForTimeout(100);
    assert.deepEqual(at.sent.at(-1), ['guest', 'Where is it?']);
  });
});

test('a pass that does not come or is refused makes no guest of a known person', async () => {
  await onWebsite({ width: 360 }, async ({ page, at, frame, count, launch, said }) => {
    await launch();
    await said('ann').waitFor();
    for (const change of [{ broken: true }, { broken: false, refuse: 403 }]) {
      Object.assign(at, change);
      await page.reload();
      await launch();
      await frame.locator('.composer-input').fill('Is anybody there?');
      await frame.locator('.composer-btn-send').click();
      await frame.getByText('Your sign-in on this website could not be confirmed here.').waitFor();
      assert.equal(count('/guest'), 0);
      assert.equal(await frame.locator('.composer-input').inputValue(), 'Is anybody there?');
    }
    // Once it works again the same message goes out as theirs.
    at.refuse = 0;
    await frame.locator('.composer-btn-send').click();
    await said('ann').waitFor();
    assert.deepEqual(at.sent, [['ann', 'Is anybody there?']]);
  });
});

test('a new pass is asked for when the access has ended, and the chat stays as it is', async () => {
  await onWebsite({ width: 1280, state: { seconds: 2 } }, async ({ page, at, frame, count, launch, said }) => {
    await launch();
    await said('ann').waitFor();
    await frame.locator('.composer-input').fill('Still typing');
    at.seconds = 3600;
    await page.waitForTimeout(2300);
    await frame.locator('.composer-btn-send').click();
    await page.waitForFunction(() => true);
    for (let tries = 0; !at.sent && tries < 40; tries += 1) await page.waitForTimeout(100);
    assert.deepEqual(at.sent, [['ann', 'Still typing']]);
    assert.equal(count('/identify'), 2);
    assert.equal(count('/guest'), 0);
  });
});

test('/login says where to sign in, and a page that is not the website gets nothing done', async () => {
  await onWebsite({ width: 360, state: { who: null, tag: '', descriptor: { visitors: false } } }, async ({ page, inside, frame, count, launch }) => {
    await launch();
    for (const words of ['/login', 'Hello']) {
      await frame.locator('.composer-input').fill(words);
      await frame.locator('.composer-btn-send').click();
      await frame.getByText('Sign in on this website to use your account here.').waitFor();
    }
    assert.equal(await frame.locator('[data-sign-in-card]').count(), 0);
    // A message from any other window than the website's page, or without the channel, is not listened to.
    await inside().evaluate(() => postMessage({ namespace: 'webagent.widget', version: 1, type: 'identify', id: 'x', channel: 'guess' }, '*'));
    await page.evaluate(() => document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('iframe').contentWindow.postMessage({ namespace: 'webagent.widget', version: 1, type: 'sign-out', id: 'x', channel: 'guess' }, '*'));
    await page.waitForTimeout(300);
    assert.equal(count('/identify') + count('/sign-out') + count('/guest'), 0);
  });
});
