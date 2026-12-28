// The page where a person allows an outside agent (web/connect/), against a stub of the server:
// signing in on the page, finding an agent by name, a visitor, allowed, refused, an administrator's confirmation, and names that try to be markup.

import test from 'node:test';
import {brand} from '../shared-assets/brand/brand.js';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml' };
const QUERY = '?client_id=x&state=a%20b';
const SHOWN = {
  state: 'ready', request: 'sealed', way: 'mcp_agent', deny_url: '/back?error=access_denied',
  client: { name: 'Claude', host: 'claude.ai', return_host: 'claude.ai', loopback: false, checked: true },
  agent: { name: 'Helper', short_name: 'helper', description: 'Plans the week', avatar_color: '#0F766E', avatar_image: '' },
  account: { username: 'person' }, level: 'Member', common: false, ways: ['mcp_agent'],
  administrator: false, guard_on: true, ends_at: 1800000000,
};
const VISITOR = {
  state: 'sign_in', visitor: true, request: 'sealed', way: 'mcp_agent', ways: ['mcp_agent'], deny_url: '/back?error=access_denied',
  client: SHOWN.client, agent: SHOWN.agent, guard_on: true, ends_at: 1800000000,
};

const PICTURE = 'data:image/svg+xml;base64,' + Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><path fill="#d97757" d="M0 0h1v1H0z"/></svg>').toString('base64');

/** The stub's present answers and what it was asked. */
let state;
function reset(change = {}) {
  state = { signedIn: true, shown: SHOWN, status: 200, needsProof: false, proven: false, calls: [], ...change };
}

async function serve(request, response) {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname === '/back') { response.writeHead(200, { 'content-type': 'text/html' }); return response.end('Back at the app'); }
  if (url.pathname.startsWith('/api/v3/')) {
    let text = '';
    for await (const chunk of request) text += chunk;
    const route = url.pathname.slice('/api/v3'.length);
    state.calls.push({ route, body: text ? JSON.parse(text) : null, csrf: request.headers['x-csrf-token'] });
    if (route === '/auth/me') return state.signedIn ? json(200, { csrf_token: 'csrf-1' }) : json(401, { error: 'Sign in required' });
    // The sign-in form asks whether this browser is a guest with chats; signed out, it is not.
    if (route === '/sessions') return json(401, { error: 'Sign in required' });
    if (route === '/auth/login') {
      if (state.calls.at(-1).body.password !== 'right') return json(401, { error: 'Sign in required' });
      Object.assign(state, { signedIn: true, shown: state.then });
      return json(200, { csrf_token: 'csrf-1', user: 'person' });
    }
    if (route === '/oauth/consent/preview') {
      const asked = state.calls.at(-1).body;
      const shown = state.answers ? state.answers(asked, state) : state.shown;
      return json(state.status, shown);
    }
    if (route === '/oauth/consent/icon') return json(200, { icon: state.icon ?? PICTURE });
    if (route === '/oauth/consent/agents') {
      const { search } = state.calls.at(-1).body;
      return json(200, { agents: state.agents.filter((one) => (search ? one.name.toLowerCase().includes(search.toLowerCase()) : one.yours)) });
    }
    if (route === '/oauth/consent/approve') {
      return state.needsProof && !state.proven ? json(403, { error: 'Confirm it is you first', reauth: true }) : json(200, { redirect: '/back?code=c1' });
    }
    if (route === '/oauth/consent/visitor') {
      await state.answer;
      return state.busy ? json(503, { error: 'This agent is busy, try later' }) : json(200, { redirect: '/back?code=v1' });
    }
    if (route === '/auth/second-factors') return json(200, { passkeys: 0, totp: true });
    if (route === '/auth/reauth') {
      state.proven = state.calls.at(-1).body.password === 'right';
      return state.proven ? json(200, { ok: true }) : json(403, { error: 'Wrong password or code' });
    }
    return json(404, { error: 'Not found' });
  }
  try {
    const rel = url.pathname === '/oauth/authorize' ? '/web/connect/connect.html' : url.pathname;
    const file = path.resolve(WEB, '..', '.' + rel);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(await readFile(file));
  } catch {
    response.writeHead(404);
    response.end('{}');
  }
}

const server = createServer(serve);
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
test.after(async () => { await browser.close(); server.close(); });

const calls = (route) => state.calls.filter((one) => one.route === route);

for (const [name, viewport] of [['phone', { width: 360, height: 740 }], ['desktop', { width: 1280, height: 800 }]]) {
  const open = async (t, change) => {
    reset(change);
    const page = await browser.newPage({ viewport });
    t.after(() => page.close());
    await page.goto(`${origin}/oauth/authorize${QUERY}`);
    return page;
  };

  test(`${name}: Allow sends back what was shown and goes where the server says`, async (t) => {
    const page = await open(t);
    await page.getByRole('heading').waitFor();
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/allow-${name}.png`, fullPage: true });
    assert.equal(await page.getByRole('heading').innerText(), 'Connect claude.ai to Helper');
    const text = await page.locator('main').innerText();
    for (const part of ['Signed in as person', 'as you (Member)', `by ${brand.name}`, 'Critical tools always ask you.', 'You will return to claude.ai.', 'It ends on', 'under Manage account, Connected agents.', 'Continue only if you just started this yourself.']) assert.ok(text.includes(part), part);
    assert.ok(!text.includes('administrator'));
    assert.equal(await page.getByRole('radio').count(), 0, 'one way is no question');
    await page.locator('.connect-icon img').first().waitFor();
    assert.deepEqual(calls('/oauth/consent/icon').map((one) => one.body), [{ query: QUERY }]);
    for (const button of await page.getByRole('button').all()) {
      const box = await button.boundingBox();
      assert.ok(box.height >= 44 && box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify(box));
    }
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    assert.equal(calls('/oauth/consent/preview')[0].body.query, QUERY);
    await page.getByRole('button', { name: 'Allow' }).click();
    await page.getByRole('heading', { name: 'You are connected as person' }).waitFor();
    assert.ok((await page.locator('main').innerText()).includes('Returning to claude.ai…'));
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/connected-${name}.png` });
    await page.waitForURL('**/back?code=c1');
    assert.deepEqual(calls('/oauth/consent/approve').map((one) => [one.body, one.csrf]), [[{ request: 'sealed' }, 'csrf-1']]);
  });

  test(`${name}: Cancel connects nothing`, async (t) => {
    const page = await open(t);
    await page.getByRole('button', { name: 'Cancel' }).click();
    await page.waitForURL('**/back?error=access_denied');
    assert.equal(calls('/oauth/consent/approve').length, 0);
  });

  test(`${name}: signing in stays on the page, and a fresh sign-in is not asked again`, async (t) => {
    const signedOut = { state: 'sign_in', way: 'mcp_agent', client: SHOWN.client, deny_url: SHOWN.deny_url };
    const page = await open(t, { signedIn: false, shown: signedOut, then: { ...SHOWN, administrator: true } });
    await page.getByLabel('Username').waitFor();
    assert.equal(await page.getByRole('heading', { level: 1 }).innerText(), `Connect claude.ai to ${brand.name}`);
    assert.equal(await page.getByRole('button', { name: 'Continue as visitor' }).count(), 0);
    assert.ok(!(await page.locator('main').innerText()).includes('Helper'), 'the agent is not named to a stranger');
    assert.equal(await page.locator('#app-restricted-overlay').count(), 0);
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/sign-in-${name}.png`, fullPage: true });
    for (const button of await page.getByRole('button').all()) {
      const box = await button.boundingBox();
      assert.ok(box.height >= 44 && box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify(box));
    }
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await page.evaluate(() => { window.same = true; });
    await page.getByLabel('Username').fill('person');
    await page.getByLabel('Password', { exact: true }).fill('wrong');
    await page.getByLabel('Password', { exact: true }).press('Enter');
    await page.getByText('Incorrect username or password').waitFor();
    await page.getByLabel('Password', { exact: true }).fill('right');
    await page.getByRole('button', { name: 'Sign in', exact: true }).click();
    await page.getByText('Signed in as person').waitFor();
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/signed-in-${name}.png`, fullPage: true });
    assert.equal(await page.evaluate(() => window.same), true, 'the page did not reload');
    assert.equal(calls('/oauth/consent/approve').length, 0, 'signing in allows nothing');
    await page.getByRole('button', { name: 'Allow' }).click();
    await page.getByRole('heading', { name: 'You are connected as person' }).waitFor();
    await page.getByRole('button', { name: 'Return now' }).click();
    await page.waitForURL('**/back?code=c1');
    assert.equal(calls('/auth/reauth').length, 0);
    assert.equal(calls('/oauth/consent/approve')[0].csrf, 'csrf-1');
  });

  test(`${name}: an administrator confirms it is them`, async (t) => {
    const page = await open(t, { needsProof: true, shown: { ...SHOWN, administrator: true, guard_on: false } });
    await page.getByRole('button', { name: 'Allow' }).click();
    await page.getByLabel('Current password').fill('wrong');
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/confirm-${name}.png`, fullPage: true });
    const text = await page.locator('main').innerText();
    assert.ok(text.includes('it can make it use administrator tools') && text.includes('The Tool guard is off'));
    await page.getByRole('button', { name: 'Confirm and allow' }).click();
    await page.getByText('Wrong password or code').waitFor();
    await page.getByLabel('Current password').fill('right');
    await page.getByLabel(/authenticator/).fill('123 456');
    await page.getByRole('button', { name: 'Confirm and allow' }).click();
    await page.waitForURL('**/back?code=c1');
    assert.deepEqual(calls('/auth/reauth').map((one) => one.body), [{ password: 'wrong' }, { password: 'right', code: '123456' }]);
  });
}

for (const [name, viewport] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1280, height: 800 }]]) {
  for (const theme of ['dark', 'light']) {
    const open = async (t, change) => {
      reset({ signedIn: false, shown: VISITOR, ...change });
      const page = await browser.newPage({ viewport });
      t.after(() => page.close());
      await page.addInitScript((value) => localStorage.setItem('v3-theme', value), theme);
      await page.goto(`${origin}/oauth/authorize${QUERY}`);
      await page.getByRole('heading', { level: 1 }).waitFor();
      return page;
    };
    const fits = async (page) => {
      for (const button of await page.getByRole('button').all()) {
        const box = await button.boundingBox();
        assert.ok(box.height >= 44 && box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify(box));
        assert.ok(await button.evaluate((one) => one.scrollWidth <= one.clientWidth && one.scrollHeight <= one.clientHeight), 'a label is cut');
      }
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    };

    test(`${name}, ${theme}: a visitor continues once, however often it is pressed`, async (t) => {
      let answer;
      const page = await open(t, { answer: new Promise((resolve) => { answer = resolve; }) });
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/visitor-${name}-${theme}.png`, fullPage: true });
      assert.equal(await page.getByRole('heading', { level: 1 }).innerText(), 'Connect claude.ai to Helper');
      const text = await page.locator('main').innerText();
      for (const part of ['within the limits for visitors', 'No account needed.', 'it can open the approval links', 'You will return to claude.ai.', 'Continue only if you just started this yourself.']) assert.ok(text.includes(part), part);
      assert.ok(!text.includes('Manage account'), 'a visitor has no account page');
      assert.deepEqual(await page.getByRole('button').allInnerTexts(), ['Create account', 'Sign in', 'Forgot password?', 'Continue as visitor', 'Cancel']);
      await fits(page);
      await page.getByRole('button', { name: 'Continue as visitor' }).dblclick();
      assert.equal(await page.getByRole('button', { name: 'Cancel' }).isDisabled(), true);
      answer();
      await page.getByRole('heading', { name: 'You are connected as a visitor' }).waitFor();
      await page.waitForURL('**/back?code=v1');
      assert.deepEqual(calls('/oauth/consent/visitor').map((one) => one.body), [{ request: 'sealed', line: null }]);
    });

    test(`${name}, ${theme}: an earlier visitor comes first`, async (t) => {
      const page = await open(t, { shown: { ...VISITOR, guard_on: false, earlier_visitors: [{ line: 'line-1', last_used_at: 1799000000 }] } });
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/earlier-${name}-${theme}.png`, fullPage: true });
      const labels = await page.getByRole('button').allInnerTexts();
      assert.match(labels[3], /^Continue as the visitor you were \(last used .+\)$/);
      assert.deepEqual(labels.slice(4), ['Start as a new visitor', 'Cancel']);
      assert.ok((await page.locator('main').innerText()).includes('The Tool guard is off for visitors'));
      await fits(page);
      await page.getByRole('button', { name: /^Continue as the visitor/ }).click();
      await page.waitForURL('**/back?code=v1');
      assert.equal(calls('/oauth/consent/visitor')[0].body.line, 'line-1');
    });

    test(`${name}, ${theme}: a refused visitor can still sign in`, async (t) => {
      const page = await open(t, { busy: true, then: SHOWN });
      await page.getByRole('button', { name: 'Continue as visitor' }).click();
      await page.getByRole('alert').getByText('This agent is busy, try later').waitFor();
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/busy-${name}-${theme}.png`, fullPage: true });
      assert.ok(await page.getByRole('button', { name: 'Continue as visitor' }).isVisible());
      await page.getByLabel('Username').fill('person');
      await page.getByLabel('Password', { exact: true }).fill('right');
      await page.getByLabel('Password', { exact: true }).press('Enter');
      await page.getByText('Signed in as person').waitFor();
      assert.equal(page.url(), `${origin}/oauth/authorize${QUERY}`);
    });

    test(`${name}, ${theme}: on the common link the agent is found by name`, async (t) => {
      const agents = [{ ...SHOWN.agent, name: 'Basil & <b>Ember</b>', short_name: 'basil-ember' }, { ...SHOWN.agent, name: 'My notes', short_name: 'my-notes', yours: true }];
      const answers = ({ agent: short, way = 'mcp_agent' }, { signedIn }) => {
        const agent = agents.find((one) => one.short_name === short);
        const base = { ...SHOWN, common: true, agent, way, request: `sealed-${short}-${way}` };
        if (!signedIn) return { ...base, account: undefined, state: agent ? 'sign_in' : 'choose', visitor: Boolean(agent) };
        return agent ? { ...base, ways: ['mcp_agent', 'mcp_tools'] } : { ...base, state: 'choose' };
      };
      const page = await open(t, { agents, answers });
      assert.equal(await page.getByRole('heading', { level: 1 }).innerText(), `Connect claude.ai to ${brand.name}`);
      assert.equal(await page.getByRole('button', { name: 'Continue as visitor' }).isDisabled(), true);
      const search = page.getByLabel('Agent', { exact: true });
      await search.fill('b');
      await page.waitForTimeout(400);
      assert.equal(calls('/oauth/consent/agents').length, 0, 'one letter asks nothing');
      await search.fill('zz');
      await page.getByText('No agent with that name is open to visitors.').waitFor();
      await search.fill('basil');
      await page.getByRole('button', { name: /Basil/ }).waitFor();
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/search-${name}-${theme}.png`, fullPage: true });
      await fits(page);
      await page.getByLabel('Username').fill('person');
      await page.getByRole('button', { name: /Basil & <b>Ember<\/b>.*basil-ember/ }).click();
      await page.getByRole('heading', { name: 'Connect claude.ai to Basil & <b>Ember</b>' }).waitFor();
      assert.equal(await page.getByLabel('Username').inputValue(), 'person', 'what was typed stays');
      assert.equal(await page.getByRole('button', { name: 'Continue as visitor' }).isEnabled(), true);
      await fits(page);
      // Signed in, the same agent is still chosen; Change shows the person's own.
      await page.getByLabel('Password', { exact: true }).fill('right');
      await page.getByRole('button', { name: 'Sign in', exact: true }).click();
      await page.getByText('Signed in as person').waitFor();
      await page.getByRole('button', { name: 'Change' }).click();
      await page.getByRole('heading', { name: 'Your agents' }).waitFor();
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/own-${name}-${theme}.png`, fullPage: true });
      await page.getByRole('button', { name: /My notes/ }).click();
      await page.getByRole('radio', { name: /Use its tools directly/ }).check();
      await page.getByText('It can use all the tools your level (Member) has').waitFor();
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/ways-${name}-${theme}.png`, fullPage: true });
      await fits(page);
      await page.getByRole('button', { name: 'Allow' }).click();
      await page.waitForURL('**/back?code=c1');
      assert.equal(calls('/oauth/consent/approve')[0].body.request, 'sealed-my-notes-mcp_tools');
      assert.equal(calls('/oauth/consent/icon').length, 1, 'the icon is asked once');
    });
  }
}

test('on the common link an agent out of reach leads back to the search with the reason', async (t) => {
  reset({ agents: [{ ...SHOWN.agent, yours: true }], answers: () => ({ ...SHOWN, common: true, state: 'choose', agent: undefined }) });
  const page = await browser.newPage();
  t.after(() => page.close());
  await page.goto(`${origin}/oauth/authorize${QUERY}`);
  await page.getByRole('button', { name: /Helper/ }).waitFor();
  const { answers } = state;
  state.answers = ({ agent }) => { state.status = agent ? 403 : 200; return agent ? { error: 'Not open to you.' } : answers(); };
  await page.getByRole('button', { name: /Helper/ }).click();
  await page.getByRole('alert').getByText('Not open to you.').waitFor();
  assert.ok(await page.getByLabel('Agent', { exact: true }).isVisible());
});

test('an app without an icon shows the first letter of its address in the same place', async (t) => {
  reset({ icon: 'https://client.example/x.png' });
  const page = await browser.newPage();
  t.after(() => page.close());
  await page.goto(`${origin}/oauth/authorize${QUERY}`);
  await page.locator('.connect-icon', { hasText: 'C' }).waitFor();
  assert.equal(await page.locator('.connect-icon img').count(), 0);
});

test('an app that registered itself is not presented as checked, and its name is only text', async (t) => {
  const name = '<img src=x onerror=window.hit=1>';
  reset({ shown: { ...SHOWN, client: { name, host: '127.0.0.1', return_host: '127.0.0.1', loopback: true, checked: false } } });
  const page = await browser.newPage();
  t.after(() => page.close());
  await page.goto(`${origin}/oauth/authorize${QUERY}`);
  await page.getByRole('heading').waitFor();
  assert.equal(await page.getByRole('heading').innerText(), 'Connect an app to Helper');
  const text = await page.locator('main').innerText();
  assert.ok(text.includes(`We could not verify this app. It says its name is “${name}”.`) && text.includes('a program on this computer'));
  assert.equal(calls('/oauth/consent/icon').length, 0, 'an unverified app gets no icon');
  assert.equal(await page.evaluate(() => window.hit), undefined);
});

test('a refused request is explained, with a way back only when the server gives one', async (t) => {
  const page = await browser.newPage();
  t.after(() => page.close());
  reset({ status: 400, shown: { error: 'This address does not belong to an agent here.' } });
  await page.goto(`${origin}/oauth/authorize${QUERY}`);
  await page.getByText('This address does not belong').waitFor();
  assert.equal(await page.getByRole('button').count(), 0);
  reset({ status: 400, shown: { error: 'Unusable request.', deny_url: '/back?error=invalid_request' } });
  await page.reload();
  await page.getByRole('button', { name: 'Go back to the app' }).click();
  await page.waitForURL('**/back?error=invalid_request');
});
