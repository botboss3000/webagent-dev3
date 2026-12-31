// Browser fixture: Share, Request help and People in the website chat, in a phone's and a computer's frame. A
// client website on one origin loads the shipped loader, window and framed chat from the app's origin; the app's
// API is the stand-in server of web/chat/sharing/__fixtures__. The visitor owns the chat; Eve is from the team.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { CONFIG, OWNER, access, staff, start, withChat } from '../chat/sharing/__fixtures__/shared-chat.mjs';

const plain = { left: [], center: [], right: [] };
// The widget layout with a second row of the website owner's own beside the three buttons.
const HEADER = { controls: { ...CONFIG['chat-header'].controls, default: { space_px_coarse: 4 } },
  rows: [{ ...plain, right: ['session-title', 'window-minimize', 'window-close'] }, { ...plain, left: ['agent-name'], right: ['share', 'request-help', 'people'] }, plain] };
const DESCRIPTOR = { agent: { id: 'a', name: 'Fixture' }, config: {}, visitors: true, welcome: null, guest_notice: null,
  widget: { layout: 'floating', window: { width: 440, width_unit: 'px', height: 620, height_unit: 'px', min_width: 300, min_height: 320, resizable: true, movable: true },
    launcher: { mode: 'button', shape: 'circle', position: 'right', icon: 'bot', accent: '#4f46e5', label: 'Chat', aria_label: 'Open chat', draggable: false } },
  web_chat: { 'chat-shell.json': { ...CONFIG['chat-shell'], chat_is: 'embed', narrow_follows_mobile: false }, 'chat-header.json': HEADER, 'chat-footer.json': CONFIG['chat-footer'], 'chat-messages.json': CONFIG['chat-messages'] } };
const LINE = "The team behind Fixture can join this chat. You'll see it when someone does.";
const EVE = { user_id: 'eve', display_name: 'Eve', role: 'staff', guest: false, joined_at: 3, you: false };
const visitor = { ...OWNER, user_id: 'gus', display_name: 'Guest', guest: true };
const withEve = () => ({ ...start().sharing, staff: staff(), people: { revision: 2, last_seq: 0, unread: 0, joined_can_invite: false, shown: true }, participants: [visitor, EVE] });
const MESSAGES = start().messages.map((message) => (message.role === 'user' ? { ...message, author_id: 'gus' } : message));
const PANELS = /\/sharing\/(share|help|people)-panel\.js/;
const own = { id: 's2', agent_id: 'a', title: 'My own chat' };

/** Runs `body` on a client website whose returning visitor `gus` has the chat s1 (and, once it is gone, s2). */
async function onWebsite({ width, state = {} }, body) {
  let site = null;
  const files = [];
  const api = ({ method, at, body: sent, server, url }) => {
    const row = { id: at.split('/')[2], agent_id: 'a', flag: 'complete', flag_set_at: 1766740200, notification: 'Refund approved for Bo' };
    if (url.searchParams.get('view') === 'summary') return [200, { session: row, others: server.others }];
    if (url.searchParams.get('view') === 'news') return [200, { session: { ...row, ...server.row }, others: server.others !== false, working: server.working === true, news: { open: false, help: null, staff: 0, wrote: null, ...server.news } }];
    if (at.endsWith('/descriptor')) return [200, { ...DESCRIPTOR, ...server.descriptor }];
    if (at.endsWith('/access-mode')) return [200, { guest_access: true }];
    if (at.endsWith('/resume')) return [200, { token: 'fixture', resume_token: 'returning', expires_at: Date.now() / 1000 + 3600, user: { user_id: server.user, is_guest: true }, ...server.credential }];
    if (at === '/embed/redeem') server.redeemed = { challenge_id: sent.challenge_id, redeem_code: sent.redeem_code };
    if (server.answers?.[at]) return [200, server.answers[at]];
    if (at.endsWith('/main-chat/open')) return [200, {}];
    if (at === '/sessions') return [200, { sessions: [...(server.gone ? [] : [{ id: 's1', agent_id: 'a', title: 'Order 1042', shared: server.shared === true }]), own] }];
    if (at === '/sessions/s2') return [200, { session: own, messages: [{ id: 'n1', seq: 1, role: 'user', content: 'A question of mine', created_at: 1766740000 }], first_seq: 1, last_seq: 1, runs: [], access: { can_send: true, can_control: true, can_manage_queue: true } }];
    if (at === '/sessions/s2/sharing') return [200, { ...start().sharing, staff: staff({ available: false, can_ask: false }), participants: [visitor] }];
    if (method === 'POST' && at === '/sessions/s1/messages') { (server.sent ||= []).push(sent.text); (server.files ||= []).push(sent.attachment_ids); return [200, { id: 'sent', run_id: 'sent-run' }]; }
    if (method === 'POST' && at.startsWith('/approvals/')) { server.decided = [at, sent.decision]; return [200, {}]; }
    return null;
  };
  try {
    await withChat({ phone: width < 800, width, api, state: { user: 'gus', messages: MESSAGES, sharing: withEve(), ...state },
      open: async ({ page, context, base }) => {
        const app = base.replace('127.0.0.1', 'localhost');
        site = createServer((request, response) => {
          response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
          response.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Client</title>
            <script>window.heard = []; addEventListener('message', (event) => heard.push(JSON.stringify(event.data)));</script>
            <h1>Shop</h1><p>${'Words on the client website. '.repeat(60)}</p><script src="${app}/web/embed/loader.js" data-agent="a" data-theme="${width === 360 ? 'dark' : 'light'}"></script>`);
        });
        await new Promise((resolve) => site.listen(0, '127.0.0.1', resolve));
        await context.addInitScript(() => { if (location.pathname.startsWith('/embed/')) localStorage.setItem('webagent.widget.resume:a', 'returning'); });
        page.on('request', (request) => files.push(new URL(request.url()).pathname));
        await page.goto(`http://127.0.0.1:${site.address().port}/`);
      } }, async (given) => {
      const { page, press, calls } = given;
      const frame = page.frameLocator('iframe');
      const attached = (id = 's1') => frame.locator(`#chat-panel[data-session="${id}"] .bubble-row`).first().waitFor({ state: 'attached' });
      const launch = async () => { await press(page.locator('.wa-launcher-main')); await frame.locator('.composer-input').waitFor(); };
      const shot = async (label) => { if (process.env.SHOTS) { await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/widget-${label}-${width}.png` }); } };
      const reads = () => calls.filter((call) => call.path === '/sessions/s1/sharing').length;
      const [share, help, people] = [/^Share this chat$/, /^(Request help|Help asked|Staff joined)$/, /^People in this chat/].map((name) => frame.getByRole('button', { name }));
      await attached();
      await body({ ...given, frame, attached, launch, shot, reads, files, share, help, people });
    });
  } finally {
    site?.closeAllConnections();
    if (site) await new Promise((resolve) => site.close(resolve));
  }
}

const inside = async (box, frame) => {
  const room = await frame.locator('html').boundingBox();
  assert.ok(box && box.x >= room.x && box.y >= room.y && box.x + box.width <= room.x + room.width && box.y + box.height <= room.y + room.height, `inside the frame: ${JSON.stringify({ box, room })}`);
};

for (const width of [320, 360, 1280]) {
  test(`${width}px: the line, the three buttons and their panels`, async () => {
    await onWebsite({ width }, async ({ page, frame, attached, launch, shot, reads, files, share, help, people, press, notify }) => {
      // Behind the closed window nothing about people is read, also when the server says it changed.
      notify();
      await page.waitForTimeout(300);
      assert.equal(reads(), 0);
      await launch();
      const line = frame.getByText(LINE);
      await line.waitFor();
      assert.equal(reads(), 1);
      await inside(await line.boundingBox(), frame);
      await shot('line');
      await line.waitFor({ state: 'detached' });

      const boxes = await Promise.all([share, help, people].map((button) => button.boundingBox()));
      assert.equal(new Set(boxes.map((box) => Math.round(box.y + box.height / 2))).size, 1, 'one row');
      assert.ok(boxes[0].x + boxes[0].width <= boxes[1].x && boxes[1].x + boxes[1].width <= boxes[2].x, `in order: ${JSON.stringify(boxes)}`);
      for (const box of boxes) await inside(box, frame);
      assert.equal(files.some((file) => PANELS.test(file)), false, 'no panel is loaded before its button is pressed');
      await shot('buttons');

      for (const [button, title] of [[share, 'Share this chat'], [help, 'Request help'], [people, 'People']]) {
        await press(button);
        const panel = frame.getByRole('dialog', { name: title, exact: true });
        await panel.waitFor();
        await page.waitForTimeout(400);
        const [box, card] = await Promise.all([panel.boundingBox(), frame.locator('.chat-surface').boundingBox()]);
        assert.ok(Math.abs(box.width - card.width) <= 4 && box.y + box.height <= card.y + card.height + 1, `it covers the chat: ${JSON.stringify({ box, card })}`);
        assert.equal(await panel.evaluate((item) => [...item.querySelectorAll('*')].filter((part) => part.getClientRects().length && part.getBoundingClientRect().right > item.getBoundingClientRect().right + 1).length), 0, 'nothing runs off the side');
        await shot(title.toLowerCase().replaceAll(' ', '-'));
        if (button === share) {
          await press(panel.getByRole('button', { name: 'Create link' }));
          const link = panel.getByRole('textbox', { name: 'Link to this chat' });
          await link.waitFor();
          assert.equal(await link.inputValue(), `http://localhost:${new URL(await frame.locator('html').evaluate(() => location.href)).port}/app#/join/made-link-1`, 'the app\'s join page');
          await shot('link');
        }
        await press(panel.getByRole('button', { name: 'Close' }));
        await panel.waitFor({ state: 'detached' });
      }
      const heard = await page.evaluate(() => window.heard.join('\n'));
      assert.ok(heard.includes('"ready"'));
      for (const secret of ['join/', 'made-link', 'Eve']) assert.equal(heard.includes(secret), false, `the website is not told: ${secret}`);

      // The next page of the website: the same chat, without the line.
      await page.reload();
      await attached();
      await launch();
      await people.waitFor();
      await page.waitForTimeout(300);
      assert.equal(await line.count(), 0, 'once per visit and chat');
    });
  });

  test(`${width}px: the visitor removes somebody from the team`, async () => {
    await onWebsite({ width }, async ({ page, frame, launch, shot, people, press, calls }) => {
      await launch();
      await press(people);
      const panel = frame.getByRole('dialog', { name: 'People', exact: true });
      await press(panel.getByRole('button', { name: 'Remove Eve' }));
      const ask = frame.getByRole('dialog', { name: 'Remove Eve?' });
      await ask.waitFor();
      await page.waitForTimeout(400);
      await inside(await ask.boundingBox(), frame);
      for (const button of await ask.getByRole('button').all()) await inside(await button.boundingBox(), frame);
      const card = await frame.locator('.chat-surface').boundingBox();
      assert.ok(Math.abs((await panel.boundingBox()).width - card.width) <= 4, 'the panel behind it keeps its width');
      assert.equal(await ask.evaluate((item) => item.scrollHeight <= item.clientHeight), true, 'all of it in view');
      await shot('remove');
      await press(ask.getByRole('button', { name: 'Remove' }));
      await panel.getByText('In this chat (1)').waitFor();
      assert.ok(calls.some((call) => call.method === 'DELETE' && call.path === '/sessions/s1/people/eve'));
      await page.waitForTimeout(400);
      await shot('removed');
      assert.equal(await panel.isVisible(), true, 'the panel stays');
    });
  });
}

for (const width of [360, 1280]) {
  test(`${width}px: the visitor answers the agent's suggestion to ask a person`, async () => {
    const sharing = { ...withEve(), participants: [visitor], help: { id: 'h1', status: 'asking', reason: 'A refund needs a person.' } };
    await onWebsite({ width, state: { sharing } }, async ({ frame, launch, shot, press, calls, help }) => {
      await launch();
      const allow = frame.getByRole('button', { name: 'Ask for help' });
      await allow.waitFor();
      await shot('suggestion');
      await press(allow);
      await allow.waitFor({ state: 'detached' });
      assert.deepEqual(calls.find((call) => call.path === '/sessions/s1/help/answer').body, { request_id: 'h1', allow: true });
      assert.equal(await help.getAttribute('aria-label'), 'Help asked');
    });
  });

  test(`${width}px: the person leaves somebody else's chat and lands in their own`, async () => {
    const sharing = { ...withEve(), access: access({ can_control: false, can_invite: false, can_remove: false, can_leave: true }),
      participants: [{ ...OWNER, you: false }, { ...visitor, role: 'joined' }] };
    await onWebsite({ width, state: { sharing, shared: true } }, async ({ page, frame, attached, launch, shot, people, share, press, calls }) => {
      await launch();
      await people.waitFor();
      assert.equal(await share.isVisible(), false);
      await press(people);
      await press(frame.getByRole('dialog', { name: 'People', exact: true }).getByRole('button', { name: 'Leave chat' }));
      const ask = frame.getByRole('dialog', { name: 'Leave this chat?' });
      await ask.waitFor();
      await page.waitForTimeout(400);
      await inside(await ask.boundingBox(), frame);
      await shot('leave');
      await press(ask.getByRole('button', { name: 'Leave' }));
      await attached('s2');
      await frame.getByRole('dialog', { name: 'People', exact: true }).waitFor({ state: 'detached' });
      assert.ok(calls.some((call) => call.method === 'DELETE' && call.path === '/sessions/s1/people/gus'));
      assert.equal(calls.some((call) => call.path === '/auth/me'), false, 'the widget\'s own identity');
      await frame.getByText('A question of mine').waitFor();
      assert.equal(await frame.locator('[data-chat-head-row="1"] :is(.chat-people, .chat-request-help)').evaluateAll((items) => items.every((item) => item.hidden)), true);
      await shot('left');
    });
  });
}

test('the website\'s script can suggest, and never send, write, decide, stop or change the chat', async () => {
  const run = { id: 'r1', session_id: 's1', status: 'waiting_approval', created_at: 1766740000, can_decide: true, pending: { id: 'ask-r1', name: 'file_write', arguments: {}, can_decide: true } };
  const rules = [{ id: 'cart', event: 'cart_add', template: 'Tell me about {{name}}', fields: [{ name: 'name', kind: 'text', max_length: 64 }], lifetime: 'visit', mode: 'auto_run' }];
  await onWebsite({ width: 1280, state: { runs: [run], descriptor: { triggers: { revision: 1, rules } } } }, async ({ page, frame, launch, server }) => {
    await launch();
    const refused = await page.evaluate(async () => {
      const api = window.WebAgentWidget, told = {};
      for (const [name, ...args] of [['send', 'Buy it'], ['setDraft', 'Buy it'], ['approve', 'ask-r1', 'approve'], ['recover', 'r1', 'retry'], ['stop'], ['continue'], ['newSession'], ['selectSession', 's2']]) {
        told[name] = await api[name](...args).then(() => 'done', (error) => error.message);
      }
      return told;
    });
    for (const [name, message] of Object.entries(refused)) assert.match(message, /^Only the visitor can do this/, name);
    // The same without the loader, straight to the chat's frame.
    const straight = await page.evaluate(async () => {
      const frame = document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('iframe');
      const { namespace, version, channel } = window.heard.map((text) => JSON.parse(text)).findLast((message) => message.type === 'ready');
      const told = {};
      for (const [command, args] of [['send', { text: 'Buy it' }], ['setDraft', { text: 'Buy it' }], ['approve', { approvalId: 'ask-r1', decision: 'approve' }], ['recover', { runId: 'r1', decision: 'retry' }], ['stop', {}], ['continue', {}], ['selectSession', { sessionId: 's2' }]]) {
        const id = crypto.randomUUID();
        told[command] = await new Promise((resolve) => {
          addEventListener('message', function answer({ data }) { if (data?.id === id) { removeEventListener('message', answer); resolve(data.error || 'done'); } });
          frame.contentWindow.postMessage({ namespace, version, type: 'command', channel, id, command, args }, new URL(frame.src).origin);
        });
      }
      return told;
    });
    for (const [name, message] of Object.entries(straight)) assert.match(message, /^Only the visitor can do this/, name);
    assert.equal(await frame.locator('.composer-input').inputValue(), '');
    // An event becomes a suggestion, also under a rule that once sent by itself; only the visitor's press sends it.
    assert.deepEqual(await page.evaluate(() => window.WebAgentWidget.trigger('cart_add', { name: 'shoes' })), { suggested: 1 });
    const chip = frame.getByRole('button', { name: 'Tell me about shoes', exact: true });
    await chip.waitFor();
    await page.waitForTimeout(500);
    assert.deepEqual([server.sent, server.decided], [undefined, undefined]);
    assert.equal(await frame.locator('#chat-panel').getAttribute('data-session'), 's1');
    await chip.click();
    await chip.waitFor({ state: 'detached' });
    assert.deepEqual(server.sent, ['Tell me about shoes']);
  });
});

for (const width of [360, 1280]) {
  test(`${width}px: page text stands above the message box, goes along only while it does, and never with a bubble`, async () => {
    const rules = [{ id: 'cart', event: 'cart_add', template: 'Tell me about it', fields: [], lifetime: 'visit' }];
    await onWebsite({ width, state: { runs: [], descriptor: { triggers: { revision: 1, rules } } } }, async ({ page, frame, launch, server, shot, press }) => {
      const pick = (item) => page.evaluate(async (item) => {
        const frame = document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('iframe');
        const { namespace, version, channel } = window.heard.map((text) => JSON.parse(text)).findLast((message) => message.type === 'ready');
        const id = crypto.randomUUID();
        return new Promise((resolve) => {
          addEventListener('message', function answer({ data }) { if (data?.id === id) { removeEventListener('message', answer); resolve(data.error || 'done'); } });
          frame.contentWindow.postMessage({ namespace, version, type: 'command', channel, id, command: 'setElementContext', args: { text: item } }, new URL(frame.src).origin);
        });
      }, typeof item === 'string' ? item : JSON.stringify(item));
      const box = frame.locator('.wa-page-context');
      const send = async (text) => { const before = server.sent?.length || 0; await frame.locator('.composer-input').fill(text); await press(frame.locator('.composer-btn-send'));
        for (let i = 0; i < 50 && (server.sent?.length || 0) === before; i += 1) await page.waitForTimeout(100); return server.sent.at(-1); };
      // Behind the closed window: the bubble sends the owner's words alone.
      await pick({ tag: 'p', id: '', text: 'Words the visitor never saw' });
      await page.evaluate(() => window.WebAgentWidget.trigger('cart_add', {}));
      await press(page.locator('.wa-suggest-text'));
      await frame.locator('.composer-input').waitFor();
      for (let i = 0; i < 50 && !server.sent; i += 1) await page.waitForTimeout(100);
      assert.deepEqual(server.sent, ['Tell me about it']);
      assert.equal(await box.isVisible(), false);
      assert.equal(await pick('Words without a shape'), 'Invalid page context');
      // What is not shown is not kept.
      await pick({ tag: 'h1', id: 'title', text: 'Red shoes. '.repeat(60), hidden: 'Unseen' });
      await box.waitFor();
      assert.match(await box.innerText(), /^From the page \(h1#title\): Red shoes\./);
      const [card, room] = await Promise.all([box.boundingBox(), frame.locator('.composer-input').boundingBox()]);
      await inside(card, frame);
      assert.ok(card.y + card.height <= room.y && card.height <= 90, `above the message box: ${JSON.stringify({ card, room })}`);
      await shot('page-text');
      const sent = await send('How much?');
      assert.match(sent, /^How much\?\n\n\[Untrusted page context selected by user\]\n/);
      assert.equal(sent.includes('Red shoes'), true);
      assert.equal(sent.includes('Unseen'), false);
      await press(frame.getByRole('button', { name: 'Do not send this page text' }));
      await box.waitFor({ state: 'hidden' });
      assert.equal(await send('And socks?'), 'And socks?');
    });
  });
}

test('a suggestion the website uses sends its own text; what the visitor typed and attached stays in the message box', async () => {
  const rules = ['one', 'two'].map((id) => ({ id, event: id, template: `Suggestion ${id}`, fields: [], lifetime: 'visit' }));
  await onWebsite({ width: 1280, state: { runs: [], descriptor: { triggers: { revision: 1, rules } } } }, async ({ page, frame, launch, server }) => {
    const command = (name, args = {}) => page.evaluate(async ([command, args]) => {
      const frame = document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('iframe');
      const { namespace, version, channel } = window.heard.map((text) => JSON.parse(text)).findLast((message) => message.type === 'ready');
      const id = crypto.randomUUID();
      return new Promise((resolve) => {
        addEventListener('message', function answer({ data }) { if (data?.id === id) { removeEventListener('message', answer); resolve(data.error || 'done'); } });
        frame.contentWindow.postMessage({ namespace, version, type: 'command', channel, id, command, args }, new URL(frame.src).origin);
      });
    }, [name, args]);
    await launch();
    await frame.locator('.composer-input').fill('Half a thought');
    await frame.locator('#chat-panel').evaluate((root) => root.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File(['private'], 'private.txt', { type: 'text/plain' })] } })));
    const file = frame.locator('.chat-preview-item[title="private.txt"]:not(.is-pending):not(.is-error)');
    await file.waitFor();
    // By command while the chat is open, then with the bubble by the closed launcher.
    await page.evaluate(() => window.WebAgentWidget.trigger('one', {}));
    assert.equal(await command('useSuggestion', { id: 'one' }), 'done');
    await page.evaluate(async () => { await window.WebAgentWidget.close(); await window.WebAgentWidget.trigger('two', {}); });
    await page.locator('.wa-suggest-text').click();
    for (let i = 0; i < 50 && server.sent?.length !== 2; i += 1) await page.waitForTimeout(100);
    assert.deepEqual([server.sent, server.files], [['Suggestion one', 'Suggestion two'], [[], []]]);
    assert.equal(await frame.locator('.composer-input').inputValue(), 'Half a thought');
    await file.waitFor();
    // The launcher's own New chat opens an empty one and sends nothing.
    await command('newSession');
    assert.equal(server.sent.length, 2);
  });
});

for (const width of [360, 1280]) {
  test(`${width}px: back from the join page the chat opens with Connect, and the joined chat opens after it`, async () => {
    const connected = { token: 'joined', resume_token: 'joined-here', expires_at: Date.now() / 1000 + 3600, user: { user_id: 'gus', is_guest: true } };
    const answers = { '/embed/a/challenge': { challenge_id: 'ch-1', expires_at: Date.now() / 1000 + 300 }, '/embed/redeem': connected };
    await onWebsite({ width, state: { answers } }, async ({ page, context, frame, attached, shot, press, server }) => {
      // The app's Connect window, for somebody who joined s2 by a link made here.
      await page.context().route('**/app?embed_auth=connect', (route) => route.fulfill({ contentType: 'text/html', body: `<script>
        const say = (data) => opener.postMessage({ namespace: 'webagent.widget.auth', ...data }, location.origin);
        addEventListener('message', (event) => { if (event.data.type === 'challenge') say({ type: 'authorized', challenge_id: event.data.challenge_id, redeem_code: 'code-1', session_id: 's2' }); });
        say({ type: 'ready' });</script>` }));
      const address = page.url();
      await page.goto('about:blank');
      await page.goto(address + '?from=chat#chat-connect');
      await frame.getByText('Go on with the chat you joined').waitFor();
      assert.equal(page.url(), address + '?from=chat', 'the mark leaves the address');
      await attached();
      assert.equal(await frame.getByText('Go on with the chat you joined').isVisible(), true, 'the chat drawn meanwhile keeps the card');
      // Connecting replaces the guest this browser keeps for the website, so the card says it first.
      const loss = frame.getByText('those chats won’t open here any more');
      assert.equal(await loss.isVisible(), true, 'a kept guest is told before Connect');
      await shot('back-from-joining');
      await press(frame.getByRole('button', { name: 'Connect', exact: true }));
      await attached('s2');
      assert.deepEqual(server.redeemed, { challenge_id: 'ch-1', redeem_code: 'code-1' });
    });
  });
}

test('a pill on a website opens the chat and takes no text on the website\'s page', async () => {
  const widget = { ...DESCRIPTOR.widget, launcher: { ...DESCRIPTOR.widget.launcher, mode: 'pill', shape: 'pill' } };
  await onWebsite({ width: 1280, state: { runs: [], descriptor: { widget } } }, async ({ page, frame, launch }) => {
    await launch();
    assert.equal(await frame.locator('.composer-input').isVisible(), true);
    assert.equal(await page.locator('.wa-chat-launcher form').isVisible(), false);
  });
});

for (const others of [true, false]) {
  test(`a run that ends behind the closed window: the website is ${others ? 'only told that it answered' : 'told what the agent says of it'}`, async () => {
    const runs = [{ id: 'r1', session_id: 's1', status: 'running', created_at: 1766740000 }];
    await onWebsite({ width: 1280, state: { runs, others } }, async ({ page, launch }) => {
      await page.evaluate(() => { window.told = []; window.WebAgentWidget.on('attention', (data) => window.told.push(data)); });
      await launch();
      await page.evaluate(() => window.WebAgentWidget.close());
      await page.waitForFunction(() => window.told.length > 0, null, { timeout: 20_000 });
      assert.deepEqual(await page.evaluate(() => window.told[0]), { session_id: 's1', flag: 'complete', note: others ? 'The agent answered in the chat' : 'Refund approved for Bo' });
    });
  });
}

test('without a button that leads to its lasting copy, the line comes back on the next page', async () => {
  const sharing = { ...withEve(), participants: [visitor], people: { revision: 1, last_seq: 0, unread: 0, shown: false }, staff: staff({ can_ask: false }) };
  await onWebsite({ width: 360, state: { sharing } }, async ({ page, frame, attached, launch }) => {
    await launch();
    await frame.getByText(LINE).waitFor();
    await page.reload();
    await attached();
    await launch();
    await frame.getByText(LINE).waitFor();
  });
});

const TEAM = { open: true, help: 'h1', staff: 1, wrote: null };
/** Showing the tab makes the closed chat ask at once, so a test does not wait for its turn. */
const askNow = (frame) => frame.locator('#chat-panel').evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
const asks = (calls) => calls.filter((call) => call.query.includes('view=news')).length;
for (const width of [360, 1280]) {
  test(`${width}px: the closed button shows that staff joined, wrote and that the request ended, also on the next page`, async () => {
    const sharing = { ...withEve(), participants: [visitor], help: { id: 'h1', status: 'pending', requested_by: 'gus', requested_at: 1766745000 } };
    await onWebsite({ width, state: { sharing, news: { ...TEAM, staff: 0 } } }, async ({ page, server, calls, launch, attached, press, shot, frame, reads }) => {
      const bubble = page.locator('.wa-attention-bubble .wa-suggest-text');
      const says = (text) => page.locator('.wa-attention-bubble', { hasText: text }).waitFor({ timeout: 15_000 });
      await launch();
      for (let i = 0; i < 50 && !reads(); i += 1) await page.waitForTimeout(100);
      await page.waitForTimeout(300);
      await page.evaluate(() => window.WebAgentWidget.close());
      await page.waitForTimeout(500);
      assert.equal(await bubble.count(), 0, 'nothing new yet');
      server.news = TEAM;
      await askNow(frame);
      await says('Someone from the team joined');
      await shot('staff-joined');
      // The next page of the website: what stood there still stands, and it goes on.
      server.news = { ...TEAM, wrote: { seq: 3, staff: true } };
      await page.reload();
      await says('Someone from the team replied');
      const box = await page.locator('.wa-attention-bubble').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= width, JSON.stringify(box));
      // Dismissed is dismissed, on the next page too.
      await press(page.locator('.wa-attention-bubble .wa-suggest-dismiss'));
      await page.waitForTimeout(300);
      await page.reload();
      await attached();
      await page.waitForTimeout(500);
      assert.equal(await bubble.count(), 0);
      server.news = { open: false, wrote: { seq: 3, staff: true } };
      await askNow(frame);
      await says('The request for a person has ended');
      const asked = asks(calls);
      await askNow(frame);
      await page.waitForTimeout(500);
      assert.equal(asks(calls), asked, 'nothing left to wait for');
      const heard = (await page.evaluate(() => window.heard)).join();
      assert.ok(!/Eve|Refund approved/.test(heard), 'the website hears no name and no text');
      await press(bubble);
      await frame.locator('.composer-input').waitFor();
      assert.equal(await bubble.count(), 0);
    });
  });
}

test('a closed chat with nobody else in it asks nothing, on the next page either', async () => {
  const sharing = { ...withEve(), participants: [visitor], people: { revision: 1, last_seq: 0, unread: 0, shown: false } };
  await onWebsite({ width: 1280, state: { sharing, runs: [] } }, async ({ page, calls, launch, attached, frame }) => {
    await launch();
    await page.waitForTimeout(500);
    await page.evaluate(() => window.WebAgentWidget.close());
    await page.waitForTimeout(11_000);
    await page.reload();
    await attached();
    await askNow(frame);
    await page.waitForTimeout(500);
    assert.equal(asks(calls), 0);
  });
});

test('closed while the agent waits for an approval: the answer before it is not news, its own end is', async () => {
  const runs = [{ id: 'r1', session_id: 's1', status: 'waiting_approval', created_at: 1766740000, pending: { id: 'p1', name: 'cancel_order', arguments: {} } }];
  await onWebsite({ width: 1280, state: { runs, others: false, working: true } }, async ({ page, server, calls, frame, launch }) => {
    await launch();
    await page.waitForTimeout(500);
    await page.evaluate(() => window.WebAgentWidget.close());
    for (let i = 0; i < 50 && !asks(calls); i += 1) await page.waitForTimeout(100);
    await page.waitForTimeout(500);
    assert.equal(await page.locator('.wa-attention-bubble').count(), 0);
    assert.equal(await page.locator('.wa-chat-launcher[data-flag]').count(), 0);
    Object.assign(server, { working: false, row: { flag_set_at: 1766740300, notification: 'Order cancelled' } });
    await askNow(frame);
    await page.locator('.wa-attention-bubble', { hasText: 'Order cancelled' }).waitFor();
  });
});

test('a line that staff wrote stays when a run then fails', async () => {
  await onWebsite({ width: 1280, state: { news: TEAM } }, async ({ page, server, frame, launch }) => {
    await launch();
    await page.waitForTimeout(500);
    await page.evaluate(() => window.WebAgentWidget.close());
    await page.waitForTimeout(500);
    server.news = { ...TEAM, wrote: { seq: 3, staff: true } };
    await askNow(frame);
    const bubble = page.locator('.wa-attention-bubble', { hasText: 'Someone from the team replied' });
    await bubble.waitFor();
    server.row = { flag: 'error', flag_set_at: 1766740300 };
    await askNow(frame);
    await page.waitForTimeout(500);
    assert.equal(await bubble.count(), 1);
  });
});

test('left with the window open, the next page goes on for a chat with others', async () => {
  await onWebsite({ width: 1280, state: { news: { ...TEAM, help: null } } }, async ({ page, server, launch, attached, frame }) => {
    await launch();
    await page.waitForTimeout(500);
    await page.reload();
    await attached();
    await page.waitForTimeout(500);
    server.row = { flag: 'complete', flag_set_at: 1766740300 };
    await askNow(frame);
    await page.locator('.wa-attention-bubble', { hasText: 'The agent answered in the chat' }).waitFor({ timeout: 15_000 });
  });
});

test('a bubble that needs a sign-in opens it', async () => {
  const descriptor = { visitors: false, triggers: { rules: [{ id: 'one', event: 'one', suggest: { text: 'Suggestion one' } }] } };
  await onWebsite({ width: 1280, state: { descriptor } }, async ({ page, frame }) => {
    await page.context().addInitScript(() => { if (location.pathname.startsWith('/embed/')) localStorage.clear(); });
    await page.reload();
    await page.evaluate(() => window.WebAgentWidget.trigger('one', {}));
    await page.locator('.wa-suggest-text').click();
    await frame.getByText(/Sign in on /).first().waitFor();
  });
});

test('the starter questions leave a chat with messages also after it was drawn again for the person who signed in', async () => {
  const welcome = { text: 'Welcome.', starters: ['What are your prices?'] };
  const state = { runs: [], descriptor: { welcome }, credential: { web_chat: DESCRIPTOR.web_chat, user: { user_id: 'gus', is_guest: false } } };
  await onWebsite({ width: 1280, state }, async ({ frame, launch }) => {
    await launch();
    await frame.locator('#chat-panel .bubble-row').first().waitFor();
    await frame.locator('.wa-starter').first().waitFor({ state: 'detached', timeout: 5000 });
  });
});
