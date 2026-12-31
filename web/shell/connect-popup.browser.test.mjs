// The website chat's Connect popup (/app?embed_auth=connect, web/shell/sign-in/sign-in.js) takes its
// challenge only from the same-origin window that opened it and hands the one-time redemption code
// only to that window (web/embed/auth-handoff.js). Opened any other way (a pasted link, an old link
// with an id, another site's page) it shows a hint and asks the server for nothing.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const HINT = 'Open Connect from the chat on the website.';
const NAMESPACE = 'webagent.widget.auth';
const apiCalls = [];
const authorized = [];

// The widget frame's half of the handshake: it answers the popup's 'ready' with its challenge, after
// another same-origin window (its own frame) has offered a different one first. ?delay= sets how long
// it takes to answer.
const OPENER = `<!doctype html><meta charset="utf-8"><title>Opener</title><iframe id="frame" src="/frame.html"></iframe><script>
window.got = [];
const delay = Number(new URLSearchParams(location.search).get('delay') || 300);
addEventListener('message', (event) => {
  if (!window.popup || event.source !== window.popup) return;
  got.push({ origin: event.origin, data: event.data });
  if (event.data?.type !== 'ready') return;
  document.getElementById('frame').contentWindow.postMessage('ch-frame', '*');
  setTimeout(() => window.popup.postMessage({ namespace: '${NAMESPACE}', type: 'challenge', challenge_id: 'ch-1' }, location.origin), delay);
});
</script>`;
const FRAME = `<!doctype html><script>
addEventListener('message', (event) => parent.popup.postMessage({ namespace: '${NAMESPACE}', type: 'challenge', challenge_id: event.data }, '*'));
</script>`;
// Another site's page: it opens Connect and keeps offering a challenge of its own.
const FOREIGN = `<!doctype html><meta charset="utf-8"><title>Foreign</title><script>
window.got = [];
addEventListener('message', (event) => got.push({ origin: event.origin, data: event.data }));
window.start = (url) => {
  window.popup = window.open(url, '_blank', 'popup');
  setInterval(() => window.popup.postMessage({ namespace: '${NAMESPACE}', type: 'challenge', challenge_id: 'ch-evil' }, '*'), 100);
};
</script>`;

async function serve(request, response) {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  const html = (body) => { response.writeHead(200, { 'content-type': 'text/html' }); response.end(body); };
  if (url.pathname === '/opener.html') return html(OPENER);
  if (url.pathname === '/frame.html') return html(FRAME);
  if (url.pathname === '/foreign.html') return html(FOREIGN);
  if (url.pathname.startsWith('/api/')) {
    apiCalls.push(`${request.method} ${url.pathname}`);
    if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
    if (url.pathname === '/api/v3/auth/me') return json(200, { user: 'member-1', user_id: 'm1', display_name: 'Member One', role: 'user', csrf_token: 'csrf-1' });
    if (url.pathname.startsWith('/api/v3/embed/challenges/')) {
      return json(200, { agent: { id: 'agent-1', name: 'Helper' }, origin: 'https://site.example', expires_at: Math.floor(Date.now() / 1000) + 300 });
    }
    if (url.pathname === '/api/v3/embed/authorize') {
      let body = '';
      for await (const chunk of request) body += chunk;
      authorized.push({ body: JSON.parse(body || '{}'), csrf: request.headers['x-csrf-token'] });
      return json(200, { authorized: true, redeem_code: 'code-1' });
    }
    return json(404, { error: 'Not found' });
  }
  try {
    const rel = url.pathname === '/' || url.pathname === '/app' ? '/web/index.html' : url.pathname;
    const file = path.resolve(WEB, '..', '.' + rel);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(await readFile(file));
  } catch {
    response.writeHead(404);
    response.end('{}');
  }
}
// Two ports are two origins: the app's, and another site's.
const app = createServer(serve);
const other = createServer(serve);
await Promise.all([app, other].map((server) => new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))));
const origin = `http://127.0.0.1:${app.address().port}`;
const otherOrigin = `http://127.0.0.1:${other.address().port}`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => {
  await browser.close();
  await Promise.all([app, other].map((server) => new Promise((resolve) => server.close(resolve))));
});
const embedCalls = () => apiCalls.filter((call) => call.includes('/embed/'));

for (const view of [{ name: 'phone, light', viewport: { width: 390, height: 844 }, colorScheme: 'light' }, { name: 'desktop, dark', viewport: { width: 1280, height: 720 }, colorScheme: 'dark' }]) {
  test(`${view.name}: Connect takes its challenge from its opener only and hands the code back to it`, async () => {
    apiCalls.length = 0;
    authorized.length = 0;
    const context = await browser.newContext({ viewport: view.viewport, colorScheme: view.colorScheme });
    const opener = await context.newPage();
    opener.setDefaultTimeout(8000);
    await opener.goto(`${origin}/opener.html`);
    // On the phone the person comes from the join page; on the desktop the kept chat is another website's.
    const website = view.viewport.width < 800 ? 'https://site.example' : 'https://other.example';
    await opener.evaluate(async (site) => (await import('/web/shell/website-return.js')).keepReturn({ user: 'm1', agent: 'agent-1', origin: site, session: 's9' }), website);
    const [popup] = await Promise.all([
      opener.waitForEvent('popup'),
      opener.evaluate(() => { window.popup = window.open('/app?embed_auth=connect', '_blank', 'popup'); }),
    ]);
    popup.setDefaultTimeout(8000);
    const errors = [];
    popup.on('pageerror', (error) => errors.push(error.message));
    await popup.getByText('https://site.example wants to use Helper as Member One.').waitFor();
    await popup.locator('#boot-curtain').waitFor({ state: 'detached' });
    assert.deepEqual(embedCalls(), ['GET /api/v3/embed/challenges/ch-1'], 'the other window\'s challenge is ignored');
    const connect = popup.getByRole('button', { name: 'Connect', exact: true });
    const point = await connect.evaluate((button) => {
      button.scrollIntoView({ block: 'center' });
      const box = button.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    });
    assert.equal(await popup.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.textContent, point), 'Connect');
    await popup.mouse.click(point.x, point.y);
    await popup.getByText('Finishing the connection in the website’s chat…').waitFor();
    assert.deepEqual(authorized, [{ body: { challenge_id: 'ch-1' }, csrf: 'csrf-1' }]);
    const got = await opener.evaluate(() => window.got);
    assert.deepEqual(got, [
      { origin, data: { namespace: NAMESPACE, type: 'ready' } },
      { origin, data: { namespace: NAMESPACE, type: 'authorized', challenge_id: 'ch-1', redeem_code: 'code-1', ...(view.viewport.width < 800 && { session_id: 's9' }) } },
    ]);
    assert.equal(await popup.getByText(HINT).count(), 0);
    assert.deepEqual(errors, []);
    await context.close();
  });
}

test('a widget that answers after the hint shows: the hint goes and Connect appears', async () => {
  apiCalls.length = 0;
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const opener = await context.newPage();
  opener.setDefaultTimeout(12000);
  await opener.goto(`${origin}/opener.html?delay=6000`);
  const [popup] = await Promise.all([
    opener.waitForEvent('popup'),
    opener.evaluate(() => { window.popup = window.open('/app?embed_auth=connect', '_blank', 'popup'); }),
  ]);
  popup.setDefaultTimeout(12000);
  const connect = popup.getByRole('button', { name: 'Connect', exact: true });
  // The hint shows with Connect hidden: both read together in the page, before the answer comes.
  await popup.waitForFunction((hint) => {
    const status = document.querySelector('.wa-embed-connect [role="status"]');
    const button = [...document.querySelectorAll('.wa-embed-connect button')].find((b) => b.textContent === 'Connect');
    return status?.textContent === hint && button?.hidden === true;
  }, HINT);
  await popup.getByText('https://site.example wants to use Helper as Member One.').waitFor();
  assert.equal(await popup.getByText(HINT).count(), 0);
  assert.equal(await connect.isVisible(), true);
  assert.deepEqual(embedCalls(), ['GET /api/v3/embed/challenges/ch-1']);
  await context.close();
});

test('opened without its widget (a pasted link, an old link with an id): a hint and no request', async () => {
  apiCalls.length = 0;
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  for (const route of ['/app?embed_auth=connect', '/app?embed_auth=ch-old']) {
    await page.goto(origin + route);
    await page.getByText(HINT).waitFor();
    assert.equal(await page.getByRole('button', { name: 'Connect', exact: true }).count(), 0, `${route}: no Connect button`);
    assert.equal(await page.getByRole('button', { name: 'Cancel', exact: true }).isVisible(), true, route);
  }
  assert.deepEqual(embedCalls(), []);
  await context.close();
});

test('another site that opens Connect gets nothing from it and cannot hand it a challenge', async () => {
  apiCalls.length = 0;
  const context = await browser.newContext({ viewport: { width: 1280, height: 720 } });
  const foreign = await context.newPage();
  foreign.setDefaultTimeout(8000);
  await foreign.goto(`${otherOrigin}/foreign.html`);
  const [popup] = await Promise.all([
    foreign.waitForEvent('popup'),
    foreign.evaluate((url) => window.start(url), `${origin}/app?embed_auth=connect`),
  ]);
  await popup.getByText(HINT).waitFor({ timeout: 8000 });
  assert.equal(await popup.getByRole('button', { name: 'Connect', exact: true }).count(), 0, 'no Connect button');
  assert.deepEqual(embedCalls(), []);
  assert.deepEqual(await foreign.evaluate(() => window.got), [], 'the popup posts nothing to another origin');
  await context.close();
});
