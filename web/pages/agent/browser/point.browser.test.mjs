// Browser fixture: pointing at something on a website (point.js) with stand-ins for the browser and for the
// chat's message box: what is chosen, which chat it goes to, what goes along, how it ends, and the tag in the
// chat that shows the element again. SHOTS=<folder> keeps pictures.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/pages/agent/browser/browser.css"><link rel="stylesheet" href="/web/chat/messages/messages.css">
<style>html,body{margin:0;height:100%}</style><body><div class="agent-browser" style="position:relative;height:100%;display:flex;flex-direction:column">
<div class="agent-browser-bar"></div><div class="agent-browser-stage" style="position:relative;flex:1"><canvas></canvas></div><div class="agent-browser-foot"><p class="agent-browser-status" role="status"></p></div></div>
<script type="module">
import { createPoint } from '/web/pages/agent/browser/point.js';
import { setChat } from '/web/pages/agent/browser/page-link.js';
import { carried, pointedIn, pointedTag } from '/web/chat/core/pointed.js';
Object.assign(window, { setChat, carried, pointedIn, pointedTag, calls: [], wheels: [], mounted: [], gone: 0 });
const client = window.client = new EventTarget();
window.at = { button: { x: 40, y: 60, width: 120, height: 30 }, low: { x: 40, y: innerHeight - 150, width: 120, height: 30 } };
window.told = { url: 'https://site.example/', title: 'T', role: 'button', name: '<b>Add</b>', text: '', position: { x: 1, y: 2 }, tab: 2, ref: 7 };
window.tabChat = '';
client.call = async (name, args) => {
  calls.push([name, args]);
  const box = args?.y > innerHeight - 200 ? at.low : at.button;
  if (name === 'point') return { box, element: told };
  if (name === 'pick') { window.now = box; return { chat: tabChat, box, element: told }; }
  if (name === 'find') { window.now = args.name === 'gone' ? null : box; return window.now; }
  return name === 'picked' ? window.now : true;
};
client.input = (tag, value) => wheels.push([tag, value]);
const element = document.querySelector('.agent-browser');
window.point = createPoint({ agent: 'one', element, stage: element.querySelector('.agent-browser-stage'), client, say: (text) => { element.querySelector('.agent-browser-status').textContent = text; } });
element.querySelector('.agent-browser-bar').append(point.button);
window.state = (url, chat = '') => { tabChat = chat; client.dispatchEvent(new CustomEvent('state', { detail: { state: { url, tabs: [{ id: 1, chat, active: true }] } } })); };
document.addEventListener('agent-browser:point', ({ detail }) => { window.asked = detail; });
window.ready = true;
</script>`;
// The chat's message box, as far as point.js touches it.
const CHAT = `export async function mountChat(host, version, agent, transport, opening) {
  await window.slow;
  window.mounted.push({ version, agent, chat: opening?.id ?? null });
  host.innerHTML = '<div class="chat-surface" style="position:relative"><div id="chat-messages" class="chat-messages"></div><div id="composer" style="position:absolute;pointer-events:auto"><div class="composer-bar composer-surface" style="border:1px solid"><textarea class="composer-input"></textarea><button class="composer-btn-send">Send</button></div></div></div>';
  const messages = host.querySelector('#chat-messages');
  messages.showNotice = (text) => { messages.innerHTML = '<p class="chat-transcript-status"></p>'; messages.firstChild.textContent = text; };
  host.attachChat = async () => { host.querySelector('textarea').focus(); };
  if (opening && window.broken) messages.showNotice('This session could not open: down'); else if (opening) host.chatControl = {};
  host.disconnectChat = () => { window.gone += 1; };
  host.querySelector('button').onclick = () => { if (window.refuse) { messages.showNotice(window.refuse); return; } if (window.lost) { const field = host.querySelector('textarea'); localStorage.setItem(window.lost, field.value); field.value = ''; messages.innerHTML = '<p class="chat-transcript-status">This session could not open: offline</p>'; host.attachChat({ id: 'made' }).catch(() => {}); return; } window.sent = { text: host.querySelector('textarea').value, context: host.elementContext }; host.dispatchEvent(new CustomEvent('chat:sent', { detail: { sessionId: opening?.id ?? 'new' } })); };
}`;
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript' };
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  const send = (type, body, status = 200) => { res.writeHead(status, { 'content-type': type }); res.end(body); };
  if (pathname === '/') return send('text/html', PAGE);
  if (pathname === '/web/chat/chat.js') return send(types['.js'], CHAT);
  if (pathname === '/api/v3/sessions/lost') return send(types['.json'], '{"error":"gone"}', 404);
  if (pathname.startsWith('/api/v3/sessions/')) return send(types['.json'], JSON.stringify({ session: { title: 'Shoes' } }));
  try {
    const file = path.resolve(root, '.' + pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    return send(types[path.extname(file)] || 'application/octet-stream', await fs.readFile(file));
  } catch { return send('text/plain', 'missing', 404); }
});
await new Promise((done) => { server.listen(0, '127.0.0.1', done); });

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const phone of [false, true]) {
    const context = await browser.newContext(phone
      ? { viewport: { width: 360, height: 740 }, hasTouch: true, isMobile: true, colorScheme: 'light' }
      : { viewport: { width: 1280, height: 800 }, colorScheme: 'dark' });
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port);
    await page.waitForFunction(() => window.ready);
    const button = page.getByRole('button', { name: 'Point at something' });
    const box = page.locator('.agent-browser-comment.is-shown');
    const outline = page.locator('.agent-browser-outline');
    const stage = await page.locator('.agent-browser-stage').boundingBox();
    const press = (x, y) => (phone ? page.touchscreen.tap(stage.x + x, stage.y + y) : page.mouse.click(stage.x + x, stage.y + y));
    const calls = (name) => page.evaluate((which) => window.calls.filter(([one]) => one === which).length, name);
    const context_ = () => box.evaluate((host) => JSON.parse(host.elementContext));
    const shot = (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/point-${phone ? 'phone' : 'desktop'}-${name}.png` });

    assert.equal(await button.isDisabled(), true, 'nothing is open');
    await page.evaluate(() => window.state('https://site.example/'));

    // A person's own tab: the message starts a new chat, whose agent gets no number.
    await button.click();
    assert.equal(await button.getAttribute('aria-pressed'), 'true');
    if (!phone) {
      await page.mouse.move(stage.x + 60, stage.y + 70);
      await page.locator('.agent-browser-outline-name').filter({ hasText: 'Button: <b>Add</b>' }).waitFor();
      assert.equal(await calls('pick'), 0);
      await page.mouse.wheel(0, 90);
      await page.waitForFunction(() => window.wheels.some(([tag, value]) => tag === 'wheel' && value.deltaY === 90));
    }
    await page.waitForFunction(() => window.mounted.length === 1);
    await page.waitForTimeout(100);
    assert.equal(await page.evaluate(() => Boolean(document.activeElement.closest('.agent-browser-comment'))), false, 'the unseen box does not take the keyboard');
    await press(60, 70);
    await box.waitFor();
    await box.getByText('Starts a new chat').waitFor();
    assert.equal(await box.locator('b').count(), 0, 'a website’s text is only text');
    const told = await context_();
    assert.deepEqual([told.persons_tab, told.ref, told.name], [true, undefined, '<b>Add</b>']);
    const [marked, card] = [await outline.boundingBox(), await box.locator('#composer').boundingBox()];
    assert.ok(card.y >= marked.y + marked.height, 'the box covers nothing of the element');
    assert.ok(card.x >= 0 && card.x + card.width <= page.viewportSize().width, JSON.stringify(card));
    await shot('chosen');

    // Another element: the words stay. One low on the page is not covered.
    await box.locator('textarea').fill('Is this in stock?');
    await press(60, stage.height - 140);
    await page.waitForFunction(() => window.calls.filter(([name]) => name === 'pick').length === 2);
    await page.waitForTimeout(500);
    if (phone) assert.ok(await page.evaluate(() => window.wheels.some(([tag, value]) => tag === 'wheel' && value.deltaY > 0)), 'the website moves up');
    else assert.ok((await box.locator('#composer').boundingBox()).y + (await box.locator('#composer').boundingBox()).height <= (await outline.boundingBox()).y);
    assert.equal(await page.evaluate(() => window.mounted.length), 1);

    // The chat could not start: the reason shows, the words and Point stay.
    await page.evaluate(() => { window.refuse = 'Agent unavailable'; });
    await box.getByRole('button', { name: 'Send' }).click();
    await page.getByRole('status').filter({ hasText: 'Agent unavailable' }).waitFor();
    assert.deepEqual([await box.locator('textarea').inputValue(), await button.getAttribute('aria-pressed')], ['Is this in stock?', 'true']);
    await page.evaluate(() => { window.refuse = ''; });

    // The chat was made but does not open: the reason shows, and the words are back, also in the next box.
    await page.evaluate(() => { window.lost = 'v3.chat.draft.made'; });
    await box.getByRole('button', { name: 'Send' }).click();
    await page.getByRole('status').filter({ hasText: 'could not open: offline' }).waitFor();
    assert.equal(await box.locator('textarea').inputValue(), 'Is this in stock?');
    await page.evaluate(() => { window.lost = ''; });
    await press(60, 70);
    await page.waitForFunction(() => window.mounted.length === 2);
    await box.waitFor();
    assert.equal(await box.locator('textarea').inputValue(), 'Is this in stock?');

    // Sent: Point is off again and the box is gone.
    await box.getByRole('button', { name: 'Send' }).click();
    await page.getByRole('status').filter({ hasText: 'Sent.' }).waitFor();
    assert.equal((await page.evaluate(() => window.sent)).text, 'Is this in stock?');
    assert.deepEqual([await button.getAttribute('aria-pressed'), await page.locator('.agent-browser-comment, .agent-browser-pointing').count(), await outline.isVisible(), await page.evaluate(() => window.gone)], ['false', 0, false, 2]);
    assert.equal(await page.getByRole('button', { name: 'See the chat' }).isVisible(), true);
    // With the browser inside the chat it goes to, nothing leads there.
    await page.evaluate(() => { document.body.dataset.session = 'c1'; window.state('https://site.example/', 'c1'); });
    await button.click();
    await press(60, 70);
    await box.waitFor();
    // That chat hears nothing of what happens in the box: a file attached here is not attached there too.
    assert.deepEqual(await box.evaluate((host) => {
      const heard = { box: [], chat: [] };
      const names = ['chat:attach-files', 'chat:note', 'chat:new-session', 'chat:session-shelf', 'paste', 'dragover', 'dragleave', 'drop'];
      for (const name of names) { host.addEventListener(name, () => heard.box.push(name)); document.body.addEventListener(name, () => heard.chat.push(name)); }
      for (const name of names) host.querySelector('textarea').dispatchEvent(new CustomEvent(name, { bubbles: true }));
      return [heard.box.length, heard.chat];
    }), [8, []]);
    await box.getByRole('button', { name: 'Send' }).click();
    await page.getByRole('status').filter({ hasText: 'The answer comes in the chat.' }).waitFor();
    assert.equal(await page.getByRole('button', { name: 'See the chat' }).isVisible(), false);
    await page.evaluate(() => { delete document.body.dataset.session; });

    // The agent's tab: its own chat, with the number. The person's other open chat is not used.
    await page.evaluate(() => { window.setChat('one', 'c9'); window.state('https://site.example/', 'c1'); });
    await button.click();
    await press(60, 70);
    await box.getByText('To “Shoes”').waitFor();
    assert.deepEqual([(await context_()).ref, (await context_()).persons_tab], [7, undefined]);
    await page.keyboard.press('Escape');
    assert.equal(await box.count(), 0);
    // The chat does not open: the reason shows and no dead box stays; the next press tries again.
    await page.evaluate(() => { window.broken = true; });
    await button.click();
    await press(60, 70);
    await page.getByRole('status').filter({ hasText: 'could not open: down' }).waitFor();
    assert.equal(await page.locator('.agent-browser-comment').count(), 0);
    await page.evaluate(() => { window.broken = false; });
    await press(60, 70);
    await box.getByText('To “Shoes”').waitFor();
    // The browser starts again under the open box.
    await page.evaluate(() => { window.client.dispatchEvent(new Event('canvas')); document.querySelector('.agent-browser-stage').style.maxHeight = '90%'; });
    await page.waitForTimeout(100);
    await page.keyboard.press('Escape');
    // That chat was deleted: a new one, without the number.
    await page.evaluate(() => window.state('https://site.example/', 'lost'));
    await button.click();
    await press(60, 70);
    await box.getByText('Starts a new chat').waitFor();
    assert.equal((await context_()).ref, undefined);
    await box.getByRole('button', { name: 'Stop pointing' }).click();
    assert.equal(await box.count(), 0);
    // Switched off while the box is still being made: none stays behind.
    const gone = await page.evaluate(() => { window.slow = new Promise((done) => { window.go = done; }); return window.gone; });
    await button.click();
    await page.waitForFunction(() => document.querySelector('.agent-browser-comment'));
    await button.click();
    await page.evaluate(() => window.go());
    await page.waitForFunction((before) => window.gone === before + 1, gone);
    assert.equal(await page.locator('.agent-browser-comment').count(), 0);

    // The tag in the chat asks for the element, which is then outlined for a moment, or said to be gone.
    await page.evaluate(() => {
      const { element } = window.pointedIn('Hi\n\n[Untrusted page context selected by user]\n' + window.carried(window.told));
      document.querySelector('.agent-browser-bar').append(window.pointedTag(element, () => ({ dataset: { chatAgent: 'one', session: 'c1' } })));
    });
    assert.ok((await page.evaluate(() => window.pointedTag({ url: 'https://site.example/', role: 'link', name: 'n'.repeat(200) }).title)).includes('n'.repeat(200)), 'what the tag cuts is in its tooltip');
    await page.locator('.bubble-pointed').click();
    assert.deepEqual(await page.evaluate(() => [window.asked.agentId, window.asked.chat, window.asked.element.ref]), ['one', 'c1', 7]);
    await page.evaluate(() => window.point.again(window.asked.element));
    assert.equal(await outline.isVisible(), true);
    await page.evaluate(() => window.point.again({ ...window.asked.element, name: 'gone' }));
    await page.getByText('no longer on the page').waitFor();
    assert.equal(await outline.isVisible(), false);
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('Pointing: ok');
} finally {
  await browser?.close();
  server.close();
}
