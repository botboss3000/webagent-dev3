// Browser fixture: the Share panel in a real chat, on a phone and a computer. Links for one person
// and for a group, what they may see, how long they work, the list with Copy and Turn off, the
// switch for joined people, and somebody who joined later and can only share from then on.
import test from 'node:test';
import assert from 'node:assert/strict';
import { OWNER, access, overflows, start, withChat } from './__fixtures__/shared-chat.mjs';

const soon = Math.floor(Date.now() / 1000) + 5000;
const link = (over) => ({ id: 'x', mine: true, made_by_name: 'Ann', max_joins: 1, joins: 0, whole_history: true, created_at: 1, expires_at: soon, state: 'open', ...over });
const made = (calls) => calls.filter((call) => call.method === 'POST' && call.path.endsWith('/invitations')).map((call) => call.body);

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  test(`${name}: a link for one person, then for a group, is made, copied, listed and turned off`, async () => {
    await withChat({ phone, share: true }, async ({ page, server, calls, fail, shot, base, press }) => {
      const share = page.getByRole('button', { name: 'Share this chat' });
      await press(share);
      const panel = page.getByRole('dialog', { name: 'Share this chat' });
      await panel.waitFor();
      assert.equal(await share.getAttribute('aria-expanded'), 'true');
      const wide = await panel.evaluate(async (element) => { await Promise.all(element.getAnimations().map((item) => item.finished)); return element.getBoundingClientRect().width; });
      assert.equal(Math.round(wide), phone ? 360 : 400);
      for (const text of ['Who is the link for?', 'What can they see?', 'The link works for:', 'They can read everything written here so far, including files.',
        'While others are in this chat, the agent always asks you before it does something.']) assert.equal(await panel.getByText(text, { exact: true }).isVisible(), true, text);
      assert.equal(await panel.getByText('How many people can join:').isVisible(), false, 'only a group has a number');
      assert.equal(await panel.getByText('Links', { exact: true }).isVisible(), false, 'no list before there is a link');
      await shot('share-panel');

      // A failure keeps the choices and the button; the next try asks again with the same request.
      fail['/invitations'] = 502;
      const create = panel.getByRole('button', { name: 'Create link' });
      await press(create);
      await panel.getByText('The link couldn\'t be made. Try again.').waitFor();
      fail['/invitations'] = [409, { error: 'This chat already has 7 open links. Turn one off first.' }];
      await press(create);
      await panel.getByText('This chat already has 7 open links. Turn one off first.').waitFor();
      await press(create);
      const field = panel.getByLabel('Link to this chat');
      await field.waitFor();
      assert.equal(await field.inputValue(), `${base}/app#/join/made-link-1`);
      const bodies = made(calls);
      assert.equal(new Set(bodies.map((body) => body.client_request_id)).size, 1, 'one request, tried three times');
      assert.deepEqual({ ...bodies[2], client_request_id: '' }, { client_request_id: '', expires_in: 86400, max_joins: 1, whole_history: true });
      assert.equal(await panel.getByText('The first person who opens it can join.').isVisible(), true);
      await press(panel.locator('.share-result').getByRole('button', { name: 'Copy link' }));
      await panel.getByText('Link copied').waitFor();
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), `${base}/app#/join/made-link-1`);
      const send = panel.getByRole('button', { name: 'Send' });
      assert.equal(await send.count(), phone ? 1 : 0, 'Send is for a phone');
      if (phone) { await press(send); assert.deepEqual(await page.evaluate(() => window.sent), [`${base}/app#/join/made-link-1`]); }

      // A group, from joining, for a week.
      await press(panel.getByText('A group'));
      const limit = panel.getByLabel('How many people can join', { exact: true });
      assert.equal(await limit.inputValue(), '10');
      assert.equal(await panel.getByText('Up to 50.').isVisible(), true);
      await limit.fill('3');
      await limit.blur();
      await press(panel.getByText('Only from when they join'));
      await panel.getByText('Earlier messages and files stay hidden, and the agent doesn\'t use them for their requests. The agent still knows them when it answers you, so its answers can mention them.').waitFor();
      await press(panel.getByText('7 days'));
      await press(create);
      await panel.getByText('Anyone with this link can join until it is used up, expires or you turn it off.').waitFor();
      assert.deepEqual({ ...made(calls).at(-1), client_request_id: '' }, { client_request_id: '', expires_in: 604800, max_joins: 3, whole_history: false });
      assert.notEqual(made(calls).at(-1).client_request_id, bodies[0].client_request_id);

      // The list: open links only, the first row untouched when another changes.
      server.sharing.invitations = [...server.sharing.invitations, link({ id: 'bo', mine: false, made_by_name: '<b>Bo</b>', max_joins: 5, joins: 2 }), link({ id: 'dead', state: 'expired' }), link({ id: 'late', expires_at: 5 })];
      await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh());
      const rows = panel.locator('.share-link-row');
      await page.waitForFunction(() => document.querySelectorAll('.share-link-row').length === 3);
      const texts = await rows.locator('.share-link-text').allTextContents();
      assert.match(texts[0], /^Group, 0 of 3 joined · from joining · until \d+ \w+, \d\d:\d\d$/);
      assert.match(texts[1], /^One person · whole chat · until /);
      assert.match(texts[2], /^Group, 2 of 5 joined · whole chat · until .* · made by <b>Bo<\/b>$/);
      assert.equal(await rows.locator('b').count(), 0, 'a name is never markup');
      await rows.nth(0).evaluate((row) => { row.kept = true; });
      await rows.nth(0).scrollIntoViewIfNeeded();
      await shot('share-links');
      await press(rows.nth(2).getByRole('button', { name: 'Copy link' }));
      await rows.nth(2).getByRole('button', { name: 'Link copied' }).waitFor();
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), `${base}/app#/join/again-bo`);
      await press(rows.nth(1).getByRole('button', { name: 'Turn off' }));
      const ask = page.getByRole('dialog', { name: 'Turn off this link?' });
      await ask.getByText('People who already joined stay in the chat.').waitFor();
      await shot('share-turn-off');
      await press(ask.getByRole('button', { name: 'Cancel' }));
      assert.equal(await rows.count(), 3);
      await press(rows.nth(1).getByRole('button', { name: 'Turn off' }));
      await press(ask.getByRole('button', { name: 'Turn off' }));
      await page.waitForFunction(() => document.querySelectorAll('.share-link-row').length === 2);
      assert.equal(await rows.nth(0).evaluate((row) => row.kept), true, 'the other rows stay as they are');
      assert.deepEqual(await overflows(page, '.chat-people-panel'), []);
      assert.equal(calls.some((call) => /made-|again-/.test(call.path + call.query)), false, 'no address carries a token');

      // Escape closes it, and the button has the focus again.
      await page.keyboard.press('Escape');
      await panel.waitFor({ state: 'detached' });
      assert.equal(await share.evaluate((button) => document.activeElement === button && button.getAttribute('aria-expanded')), 'false');
      assert.equal(await page.evaluate(() => document.body.innerHTML.includes('made-link')), false, 'the link leaves the page with the panel');
    });
  });

  test(`${name}: the owner lets joined people invite, and is told what ends when it is turned off`, async () => {
    await withChat({ phone, light: true, state: { sharing: { ...start().sharing, invitations: [link({ id: 'bo', mine: false, made_by_name: 'Bo' })] } } }, async ({ page, server, calls, fail, press, shot }) => {
      await press(page.getByRole('button', { name: 'Share this chat' }));
      const row = page.locator('.share-switch');
      const box = row.getByLabel('Joined people can invite too');
      await row.getByText('They can make their own links. You can see and turn off every link.').waitFor();
      const flip = async () => { await row.locator('.conn-toggle-track').scrollIntoViewIfNeeded(); await press(row.locator('.conn-toggle-track')); };
      await flip();
      await page.waitForFunction(() => document.querySelector('.share-switch input:not(:disabled)')?.checked);
      assert.deepEqual(calls.filter((call) => call.path.endsWith('/people-invite')).at(-1).body, { allowed: true, expected_revision: 1 });
      await flip();
      const ask = page.getByRole('dialog', { name: 'Joined people can invite too' });
      await ask.getByText('Links made by others stop working.').waitFor();
      await shot('share-switch-off');
      await press(ask.getByRole('button', { name: 'Cancel' }));
      await page.waitForFunction(() => document.querySelector('.share-switch input:not(:disabled)')?.checked);
      fail['/people-invite'] = 409;
      await flip();
      await press(ask.getByRole('button', { name: 'Turn off' }));
      await row.getByText('Not saved. Try again.').waitFor();
      assert.equal(await box.isChecked(), true, 'a refused change shows what is so');
      // Sharing switched off for the agent: the panel closes.
      server.sharing.access = access({ can_invite: false });
      await page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh());
      await page.locator('.chat-people-panel').waitFor({ state: 'detached' });
    });
  });

  test(`${name}: somebody who joined later shares only from now on, and has no switch`, async () => {
    const participants = [{ ...OWNER, you: false }, { user_id: 'bo', display_name: 'Bo', role: 'joined', guest: false, joined_at: 2, you: true }];
    await withChat({ phone, state: { user: 'bo', sharing: { ...start().sharing, history_from: true, participants, access: access({ can_control: false, can_remove: false, can_leave: true, can_give_whole_history: false }) } } }, async ({ page, calls, press, shot }) => {
      await press(page.getByRole('button', { name: 'Share this chat' }));
      const panel = page.getByRole('dialog', { name: 'Share this chat' });
      await panel.getByText('You joined later, so your links show the chat from now on.').waitFor();
      assert.equal(await panel.getByText('The whole chat').count(), 0);
      assert.equal(await panel.locator('.share-switch').isVisible(), false);
      assert.equal(await panel.getByText(/always asks you/).isVisible(), false, 'the owner is the one asked');
      await shot('share-joined-later');
      await press(panel.getByRole('button', { name: 'Create link' }));
      await panel.getByLabel('Link to this chat').waitFor();
      assert.equal(made(calls)[0].whole_history, false);
    });
  });
}
