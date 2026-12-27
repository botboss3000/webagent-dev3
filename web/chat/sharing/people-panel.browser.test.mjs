// Browser fixture: the People panel of a chat with others in it, on a phone and a computer: reading and writing between people, older pages, Remove, Leave chat, staff who
// leave or are removed, and somebody who lost their place.
import test from 'node:test';
import assert from 'node:assert/strict';
import { OWNER, access, overflows, staff, start, withChat } from './__fixtures__/shared-chat.mjs';

const TEAM = "The team behind Fixture can join this chat at any time. You'll see it when someone does.";
const BO = { user_id: 'bo', display_name: 'Bo <b>Berg</b>', role: 'joined', guest: true, joined_at: 2, you: false };
const EVE = { user_id: 'eve', display_name: 'Eve', role: 'staff', guest: false, joined_at: 3, you: false };
const said = (seq, over = {}) => ({ seq, id: 'p' + seq, author_id: 'bo', author_name: BO.display_name, guest: true, kind: 'message', text: 'Message ' + seq, created_at: 1766740000 + seq * 60, ...over });
const shared = (over = {}) => ({ ...start().sharing, people: { revision: 2, last_seq: 0, unread: 1, joined_can_invite: false, shown: true }, participants: [OWNER, BO, EVE], ...over });
const read = (calls) => calls.filter((call) => call.path.endsWith('/people-messages/read')).map((call) => call.body.seq);

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  test(`${name}: people read and write, and the owner removes somebody`, async () => {
    const people = [said(1, { kind: 'line', event: 'joined', text: undefined }), said(2, { text: 'Hi <img src=x onerror=alert(1)>\nSecond line' })];
    await withChat({ phone, state: { sharing: shared(), people } }, async ({ page, server, calls, fail, notify, shot, press }) => {
      const button = page.getByRole('button', { name: /^People/ });
      await press(button);
      const panel = page.getByRole('dialog', { name: 'People' });
      await panel.getByText('Only people see these messages. The agent never reads them.').waitFor();
      const messages = panel.locator('.people-message');
      await messages.first().waitFor();
      assert.equal(await panel.locator('.people-line').textContent(), 'Bo <b>Berg</b> joined');
      assert.equal(await messages.first().locator('.people-message-name').textContent(), 'Bo <b>Berg</b> (guest)');
      assert.equal(await messages.first().locator('.people-message-text').textContent(), 'Hi <img src=x onerror=alert(1)>\nSecond line');
      assert.equal(await panel.locator('img, b').count(), 0, 'what people write is never markup');
      assert.equal(await panel.getByText('You see messages from when you joined.').isVisible(), false);
      await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople.data.people.unread === 0);
      assert.deepEqual(read(calls), [2]);
      assert.equal(await panel.getByText('In this chat (3)').isVisible(), true);
      assert.deepEqual(await panel.locator('.people-person').evaluateAll((rows) => rows.map((row) => [...row.querySelectorAll('span')].map((item) => item.textContent).join('|'))),
        ['Ann|Owner|you', 'Bo <b>Berg</b>|Guest', 'Eve|Staff']);

      // Writing: a failed text stays with the reason, and the same text tried again has the same id.
      const field = panel.getByLabel('Write to the people here');
      const send = panel.getByRole('button', { name: 'Send' });
      assert.equal(await send.isDisabled(), true);
      await field.fill('See you at five');
      fail['POST /sessions/s1/people-messages'] = 429;
      await press(send);
      await panel.getByText('You\'re sending too fast. Wait a moment.').waitFor();
      assert.equal(await field.inputValue(), 'See you at five');
      await press(send);
      await panel.locator('.people-message.is-mine').getByText('See you at five').waitFor();
      assert.equal(await field.inputValue(), '');
      const posts = calls.filter((call) => call.method === 'POST' && call.path.endsWith('/people-messages')).map((call) => call.body);
      assert.equal(posts.length, 2);
      assert.equal(posts[0].client_message_id, posts[1].client_message_id);
      // Enter sends on a computer and makes a new line on a phone.
      await field.fill('Second');
      await field.press('Enter');
      if (phone) { assert.equal(await field.inputValue(), 'Second\n'); await press(send); }
      await panel.locator('.people-message.is-mine').getByText('Second').waitFor();
      // Somebody else writes: the stream says so, and the row arrives once.
      server.people.push(said(5, { text: 'On my way', author_id: 'eve', author_name: 'Eve', guest: false }));
      notify();
      await panel.getByText('On my way').waitFor();
      assert.equal(await panel.locator('[data-seq]').count(), 5);
      assert.deepEqual(await overflows(page, '.chat-people-panel'), []);
      await shot('people-panel');

      const removal = panel.getByRole('button', { name: 'Remove Bo <b>Berg</b>' });
      await removal.scrollIntoViewIfNeeded();
      await press(removal);
      const ask = page.getByRole('dialog', { name: 'Remove Bo <b>Berg</b>?' });
      await ask.getByText('They lose access to this chat and their unfinished requests stop. All open links are turned off, so Bo <b>Berg</b> needs a new one.').waitFor();
      await shot('people-remove');
      await press(ask.getByRole('button', { name: 'Remove' }));
      await panel.getByText('In this chat (2)').waitFor();
      assert.equal(await panel.getByRole('button', { name: /^Remove Ann/ }).count(), 0, 'the owner stays');
      assert.equal(await panel.getByRole('button', { name: 'Leave chat' }).isVisible(), false, 'the owner cannot leave');

      // A text not sent yet is there when the panel opens again.
      await field.fill('Half written');
      await press(panel.getByRole('button', { name: 'Close' }));
      await panel.waitFor({ state: 'detached' });
      await press(button);
      assert.equal(await panel.getByLabel('Write to the people here').inputValue(), 'Half written');
    });
  });

  test(`${name}: older messages come while scrolling up, and the place is kept`, async () => {
    const people = Array.from({ length: 120 }, (_, index) => said(index + 1));
    await withChat({ phone, state: { sharing: shared(), people } }, async ({ page, calls, press }) => {
      await press(page.getByRole('button', { name: /^People/ }));
      const list = page.locator('.people-messages');
      await list.getByText('Message 120', { exact: true }).waitFor();
      assert.equal(await list.locator('[data-seq]').count(), 50);
      assert.equal(await list.evaluate((box) => box.scrollHeight - box.scrollTop - box.clientHeight < 2), true, 'it opens at the newest');
      const top = await list.evaluate((box) => { box.scrollTop = 10; return box.querySelector('[data-seq="71"]').getBoundingClientRect().top; });
      await page.waitForFunction(() => document.querySelectorAll('.people-messages [data-seq]').length === 100);
      const now = await list.evaluate((box) => box.querySelector('[data-seq="71"]').getBoundingClientRect().top);
      assert.ok(Math.abs(now - top) < 3, `the row read stays in place (${top} to ${now})`);
      await list.evaluate((box) => { box.scrollTop = 0; });
      await page.waitForFunction(() => document.querySelectorAll('.people-messages [data-seq]').length === 120);
      await list.evaluate((box) => { box.scrollTop = 50; box.scrollTop = 0; });
      await page.waitForTimeout(150);
      assert.deepEqual(calls.filter((call) => call.method === 'GET' && call.path.endsWith('/people-messages')).map((call) => call.query), ['?limit=50', '?before=71&limit=50', '?before=21&limit=50']);
    });
  });

  test(`${name}: somebody who joined later leaves, and nothing of the chat stays`, async () => {
    const participants = [{ ...OWNER, you: false }, { ...BO, display_name: 'Bo', you: true }];
    await withChat({ phone, state: { user: 'bo', people: [said(3)], sharing: shared({ history_from: true, participants, access: access({ can_control: false, can_invite: false, can_remove: false, can_leave: true }) }) } }, async ({ page, calls, press, shot }) => {
      await press(page.getByRole('button', { name: /^People/ }));
      const panel = page.getByRole('dialog', { name: 'People' });
      await panel.getByText('You see messages from when you joined.').waitFor();
      assert.equal(await panel.getByRole('button', { name: /^Remove/ }).count(), 0);
      const leave = panel.getByRole('button', { name: 'Leave chat' });
      await leave.scrollIntoViewIfNeeded();
      await press(leave);
      const ask = page.getByRole('dialog', { name: 'Leave this chat?' });
      await ask.waitFor();
      await shot('people-leave');
      await press(ask.getByRole('button', { name: 'Leave' }));
      await panel.waitFor({ state: 'detached' });
      assert.equal(calls.filter((call) => call.method === 'DELETE').at(-1).path, '/sessions/s1/people/bo');
      await page.waitForFunction(() => location.hash === '#/sessions');
      await page.getByText('It ships on Monday.').waitFor({ state: 'detached' });
    });
  });

  test(`${name}: staff who joined leave, private or not, and somebody removed loses the chat`, async () => {
    const participants = [{ ...OWNER, you: false }, BO, { ...EVE, you: true }];
    const joined = { can_control: false, can_invite: false, can_remove: false, can_leave: true };
    await withChat({ phone, state: { user: 'eve', sharing: shared({ participants, access: access(joined), staff: staff({ can_ask: false }) }) } }, async ({ page, server, calls, press, shot }) => {
      await press(page.getByRole('button', { name: /^People/ }));
      const panel = page.getByRole('dialog', { name: 'People' });
      await panel.getByText('In this chat (3)').waitFor();
      assert.equal(await panel.getByText(TEAM).isVisible(), false, 'staff know who they are');
      const leave = panel.getByRole('button', { name: 'Leave chat' });
      const ask = page.getByRole('dialog', { name: 'Leave this chat?' });
      for (const [secret, text] of [[false, 'You can join again from the Members page.'], [true, 'If nobody else from the team is here, the help request closes and the chat becomes private again.']]) {
        server.sharing.staff = staff({ can_ask: false, private: secret });
        await leave.scrollIntoViewIfNeeded();
        await press(leave);
        await ask.getByText(text).waitFor();
        await shot(`staff-leave-${secret ? 'private' : 'reviewable'}`);
        await press(ask.getByRole('button', { name: 'Cancel' }));
        await ask.waitFor({ state: 'detached' });
      }
      assert.equal(calls.some((call) => call.method === 'DELETE'), false);
      server.gone = true;
      await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh().catch(() => {}));
      await page.getByText('You’re no longer in this chat.').waitFor();
      await panel.waitFor({ state: 'detached' });
      await page.getByText('It ships on Monday.').waitFor({ state: 'detached' });
      assert.equal(await page.locator('.staff-card').count(), 0);
    });
  });

  test(`${name}: the owner removes staff, and the whole team is out`, async () => {
    const people = [said(1, { kind: 'line', event: 'joined', text: 'Eve from the team joined.' })];
    await withChat({ phone, state: { people, sharing: shared({ staff: staff() }) } }, async ({ page, server, press, shot }) => {
      await press(page.getByRole('button', { name: /^People/ }));
      const panel = page.getByRole('dialog', { name: 'People' });
      await panel.locator('.people-line').getByText('Eve from the team joined.', { exact: true }).waitFor();
      await panel.getByText(TEAM).waitFor();
      const removal = panel.getByRole('button', { name: 'Remove Eve' });
      await removal.scrollIntoViewIfNeeded();
      await shot('people-staff');
      await press(removal);
      const ask = page.getByRole('dialog', { name: 'Remove Eve?' });
      await ask.getByText('The whole team loses access to this chat. They can\'t come back unless you ask for help again.').waitFor();
      await shot('people-remove-staff');
      server.sharing.staff = staff({ closed: true });
      await press(ask.getByRole('button', { name: 'Remove' }));
      await panel.getByText('In this chat (2)').waitFor();
      assert.equal(await panel.getByText(TEAM).isVisible(), false, 'no longer true');
    });
  });
}
