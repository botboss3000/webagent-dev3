// Browser fixture: the Request help panel and the cards above the composer in a real chat mount, on a
// 390 px phone and a computer: asking, cancelling and closing in a reviewable, a private and a
// closed chat, what each refusal says, the agent's own suggestion, and the first-time card for staff.
import test from 'node:test';
import assert from 'node:assert/strict';
import { OWNER, access, overflows, staff, start, withChat } from './__fixtures__/shared-chat.mjs';

const EVE = { user_id: 'eve', display_name: 'Eve', role: 'staff', guest: false, joined_at: 3, you: false };
const sharing = (over = {}) => ({ ...start().sharing, staff: staff(), ...over });
const TEAM = "The team behind Fixture can join this chat at any time. You'll see it when someone does.";
const sent = (calls, method) => calls.filter((call) => call.method === method && call.path.includes('/help'));

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  const chat = (state, run) => withChat({ phone, width: 390, state }, run);
  const head = (page) => page.locator('[data-chat-control="request-help"]');
  const panelOf = (page) => page.getByRole('dialog', { name: 'Request help' });

  test(`${name}: the owner asks, somebody joins, and the request is closed`, async () => {
    await chat({ sharing: sharing() }, async ({ page, server, calls, fail, notify, shot, press }) => {
      const row = await Promise.all(['share', 'request-help'].map((id) => page.locator(`[data-chat-control="${id}"]`).boundingBox()));
      assert.equal(row[0].y + row[0].height / 2, row[1].y + row[1].height / 2);
      await press(head(page));
      const panel = panelOf(page);
      await panel.getByText('Ask a person from the team behind Fixture to join this chat. They can read all of it and write here.').waitFor();
      await panel.getByText(TEAM).waitFor();
      await shot('help-ask');

      // Every refusal in its own words; nothing else changes.
      const ask = panel.getByRole('button', { name: 'Request help' });
      for (const [status, code, text] of [[409, 'no_staff', 'Nobody from the team can be reached right now.'], [429, 'too_many_help_requests', "You've asked many times today. Try again tomorrow."],
        [429, undefined, "You're asking too fast. Wait a moment."], [409, 'help_off', 'This request changed. Here is how it stands now.'], [502, undefined, "That didn't work. Try again."]]) {
        fail['POST /sessions/s1/help'] = [status, { error: 'Refused', code }];
        await press(ask);
        await panel.getByRole('alert').getByText(text).waitFor();
      }
      await shot('help-error');
      assert.deepEqual(await overflows(page, '.chat-people-panel'), []);
      await press(ask);
      await panel.getByText(/^Help asked .+\. The team was alerted\. You'll see it here when someone joins\.$/).waitFor();
      assert.equal(await panel.getByRole('alert').count(), 0, 'the refusal is gone');
      assert.equal(await head(page).getAttribute('aria-label'), 'Help asked');
      const asks = sent(calls, 'POST').map((call) => call.body);
      assert.ok(asks.every((body) => Object.keys(body).join() === 'client_request_id'), 'a reviewable chat needs no yes');
      assert.equal(asks.at(-1).client_request_id, asks.at(-2).client_request_id, 'the same press tried again is the same request');
      await shot('help-pending');

      // The request ended elsewhere: the page says so and shows how it stands.
      server.sharing.help = { ...server.sharing.help, id: 'h2' };
      await press(panel.getByRole('button', { name: 'Cancel request' }));
      await panel.getByText('This request changed. Here is how it stands now.').waitFor();
      await press(panel.getByRole('button', { name: 'Cancel request' }));
      await ask.waitFor();
      await press(ask);
      await panel.getByRole('button', { name: 'Cancel request' }).waitFor();

      // Staff join: the stream says so without waiting for the timer.
      server.sharing.help = { ...server.sharing.help, status: 'taken', taken_at: 1766746000, taken_by: { user_id: 'eve', display_name: 'Eve <b>x</b>' } };
      notify();
      await panel.getByText(/^Eve <b>x<\/b> from the team joined .+\.$/).waitFor();
      assert.equal(await panel.locator('b').count(), 0, 'a name is never markup');
      assert.equal(await head(page).getAttribute('aria-label'), 'Staff joined');
      await shot('help-taken');
      await press(panel.getByRole('button', { name: 'Close request' }));
      await ask.waitFor();
      assert.deepEqual(sent(calls, 'DELETE').at(-1).body, { request_id: 'h1' });
    });
  });

  test(`${name}: a private or closed chat says what asking opens`, async () => {
    const participants = [{ ...OWNER, you: false }, { user_id: 'bo', display_name: 'Bo', role: 'joined', guest: true, joined_at: 2, you: true }];
    await chat({ sharing: sharing({ staff: staff({ private: true }) }) }, async ({ page, server, calls, notify, press, shot }) => {
      const show = async (over) => { Object.assign(server.sharing, over); await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh()); };
      await press(head(page));
      const panel = panelOf(page);
      await panel.getByText('This chat is private. If you ask for help, the team behind Fixture can open this one chat and read all of it. It becomes private again when the request is closed.').waitFor();
      await panel.getByText("The team can't open this chat unless you ask for help.").waitFor();
      await shot('help-private');
      await press(panel.getByRole('button', { name: 'Open this chat and request help' }));
      await panel.getByText(/^Help asked/).waitFor();
      assert.equal(sent(calls, 'POST').at(-1).body.open, true);
      server.sharing.help = { ...server.sharing.help, status: 'taken', taken_at: 1766746000, taken_by: null };
      notify();
      await panel.getByText(/^Someone from the team joined/).waitFor();
      await panel.getByText('This chat becomes private again when you close the request.').waitFor();

      await show({ help: { id: 'h1', status: 'expired' } });
      await panel.getByText('Nobody joined within 7 days. You can ask again.').waitFor();
      await panel.getByText(/^This chat is private\./).waitFor();
      await shot('help-expired');
      await show({ help: { status: 'none' }, staff: staff({ closed: true }) });
      await panel.getByText('You removed the team from this chat. If you ask for help, they can join and read all of it again.').waitFor();
      await shot('help-closed');
      await press(panel.getByRole('button', { name: 'Let them in and request help' }));
      await panel.getByText(/^Help asked/).waitFor();
      assert.equal(sent(calls, 'POST').at(-1).body.open, true);

      // Somebody who joined cannot let the team in.
      await show({ help: { status: 'none' }, participants, access: access({ can_control: false, can_invite: false }), staff: staff({ private: true, may_open: false, can_close: false }) });
      await panel.getByText('Only Ann can let the team into this chat.').waitFor();
      assert.equal(await panel.locator('.chat-people-body button:visible').count(), 0);
      await shot('help-not-allowed');
      // Nothing left to ask: the button goes, and the panel with it.
      await show({ staff: staff({ can_ask: false }) });
      await panel.waitFor({ state: 'detached' });
      assert.equal(await head(page).isVisible(), false);
    });
  });

  test(`${name}: the agent suggests a person, and the owner answers`, async () => {
    const help = { id: 'h7', status: 'asking', requested_at: 1766745000, reason: 'Refund over <img src=x onerror=alert(1)> 500' };
    await chat({ sharing: sharing({ staff: staff({ private: true }), help }) }, async ({ page, server, calls, fail, press, shot }) => {
      const card = page.getByRole('group', { name: 'Ask a person for help' });
      await card.getByText('Fixture suggests asking a person for help. This opens the chat to the team behind Fixture until the request is closed.').waitFor();
      await card.getByText('Reason: Refund over <img src=x onerror=alert(1)> 500').waitFor();
      assert.equal(await page.locator('.staff-card img').count(), 0, 'the reason is text');
      assert.deepEqual(await overflows(page, '.staff-card'), []);
      const [above, field] = await Promise.all([card.boundingBox(), page.locator('.composer-input').boundingBox()]);
      assert.ok(above.y + above.height <= field.y, 'above the composer');
      await shot('help-suggested');
      fail['POST /sessions/s1/help/answer'] = [409, { error: 'Refused', code: 'no_staff' }];
      await press(card.getByRole('button', { name: 'Ask for help' }));
      await card.getByText('Nobody from the team can be reached right now.').waitFor();
      await press(card.getByRole('button', { name: 'Ask for help' }));
      await card.waitFor({ state: 'detached' });
      assert.deepEqual(sent(calls, 'POST').at(-1).body, { request_id: 'h7', allow: true });
      assert.equal(await head(page).getAttribute('aria-label'), 'Help asked');

      server.sharing.help = { ...help, id: 'h8', reason: undefined };
      await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh());
      await card.waitFor();
      assert.equal(await card.getByText('Reason').count(), 0);
      // The panel answers the same suggestion.
      await press(head(page));
      await press(panelOf(page).getByRole('button', { name: 'Open this chat and request help' }));
      await panelOf(page).getByText(/^Help asked/).waitFor();
      assert.deepEqual(sent(calls, 'POST').at(-1), { method: 'POST', path: '/sessions/s1/help/answer', query: '', body: { request_id: 'h8', allow: true } });
      await press(panelOf(page).getByRole('button', { name: 'Close' }));
      await panelOf(page).waitFor({ state: 'detached' });

      server.sharing.help = { ...help, id: 'h9' };
      await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh());
      await press(card.getByRole('button', { name: 'Not now' }));
      await card.waitFor({ state: 'detached' });
      assert.deepEqual(sent(calls, 'POST').at(-1).body, { request_id: 'h9', allow: false });
    });
  });

  test(`${name}: staff read once what being here means`, async () => {
    const participants = [{ ...OWNER, you: false }, { ...EVE, you: true }];
    const state = { user: 'eve', sharing: sharing({ participants, people: { ...start().sharing.people, shown: true }, access: access({ can_control: false, can_invite: false }), staff: staff({ can_ask: false }), help: { id: 'h1', status: 'taken', taken_at: 1766746000, taken_by: { user_id: 'eve', display_name: 'Eve' } } }) };
    await chat(state, async ({ page, calls, press, shot }) => {
      const card = page.getByRole('group', { name: 'You are staff in this chat' });
      await card.getByText("You're in Ann's chat as staff. They see everything you write and everything the agent answers you. Ann approves actions the agent takes for you.").waitFor();
      await shot('staff-note');
      await press(card.getByRole('button', { name: 'Got it' }));
      await card.waitFor({ state: 'detached' });
      await page.evaluate(async () => { const host = document.querySelector('#chat-panel'); await host.attachChat(null); await host.attachChat({ id: 's1', agent_id: 'a' }); });
      await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople?.data);
      assert.equal(await card.count(), 0, 'only the first time');
      // Staff write ordinary messages, which the agent answers.
      await page.locator('.composer-input').fill('Hello, I can help');
      await press(page.locator('.composer-btn-send'));
      await page.waitForFunction(() => document.querySelector('.composer-input').value === '');
      assert.equal(calls.filter((call) => call.method === 'POST' && call.path === '/sessions/s1/messages').at(-1).body.text, 'Hello, I can help');
    });
  });
}
