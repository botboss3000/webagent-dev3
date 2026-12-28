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
    if (url.searchParams.get('view') === 'summary') return [200, { session: { id: 's1', agent_id: 'a', flag: 'complete', flag_set_at: Date.now() / 1000 + 60, notification: 'Refund approved for Bo' }, others: server.others }];
    if (at.endsWith('/descriptor')) return [200, DESCRIPTOR];
    if (at.endsWith('/access-mode')) return [200, { guest_access: true }];
    if (at.endsWith('/resume')) return [200, { token: 'fixture', resume_token: 'returning', expires_at: Date.now() / 1000 + 3600, user: { user_id: server.user, is_guest: true } }];
    if (at.endsWith('/main-chat/open')) return [200, {}];
    if (at === '/sessions') return [200, { sessions: [...(server.gone ? [] : [{ id: 's1', agent_id: 'a', title: 'Order 1042', shared: server.shared === true }]), own] }];
    if (at === '/sessions/s2') return [200, { session: own, messages: [{ id: 'n1', seq: 1, role: 'user', content: 'A question of mine', created_at: 1766740000 }], first_seq: 1, last_seq: 1, runs: [], access: { can_send: true, can_control: true, can_manage_queue: true } }];
    if (at === '/sessions/s2/sharing') return [200, { ...start().sharing, staff: staff({ available: false, can_ask: false }), participants: [visitor] }];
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

test('the website\'s script cannot decide what somebody else in the chat asked for', async () => {
  const run = (id, more) => ({ id, session_id: 's1', status: 'waiting_approval', created_at: 1766740000, can_decide: true, pending: { id: `ask-${id}`, name: 'file_write', arguments: {}, can_decide: true, ...more } });
  const state = { runs: [run('r1', { by_other: true }), run('r2')] };
  await onWebsite({ width: 1280, state }, async ({ page, launch, server }) => {
    await launch();
    const approve = (id) => page.evaluate((id) => window.WebAgentWidget.approve(id, 'approve').then(() => '', (error) => error.message), id);
    assert.equal(await approve('ask-r1'), 'Only the visitor can decide this in the chat');
    assert.equal(server.decided, undefined);
    assert.equal(await approve('ask-r2'), '');
    assert.deepEqual(server.decided, ['/approvals/ask-r2/decision', 'approve']);
  });
});

for (const others of [true, false]) {
  test(`a run that ends behind the closed window: the website is ${others ? 'not ' : ''}told what the agent says of it`, async () => {
    const runs = [{ id: 'r1', session_id: 's1', status: 'running', created_at: 1766740000 }];
    await onWebsite({ width: 1280, state: { runs, others } }, async ({ page, launch }) => {
      await page.evaluate(() => { window.told = []; window.WebAgentWidget.on('attention', (data) => window.told.push(data)); });
      await launch();
      await page.evaluate(() => window.WebAgentWidget.close());
      await page.waitForFunction(() => window.told.length > 0, null, { timeout: 20_000 });
      assert.deepEqual(await page.evaluate(() => window.told[0]), { session_id: 's1', flag: 'complete', note: others ? '' : 'Refund approved for Bo' });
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
