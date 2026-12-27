// Browser fixture: the line that says staff can join, each time a chat is opened, on a phone and a
// computer: it shows for two seconds over the messages, moves nothing, takes no clicks, and is not
// shown to staff, in a private or closed chat, or when the same chat is only attached again.
import test from 'node:test';
import assert from 'node:assert/strict';
import { OWNER, access, overflows, staff, start, withChat } from './__fixtures__/shared-chat.mjs';

const TEXT = "The team behind Fixture can join this chat. You'll see it when someone does.";
const sharing = (over = {}) => ({ ...start().sharing, staff: staff(), ...over });
const reopen = (page) => page.evaluate(async () => {
  const host = document.querySelector('#chat-panel');
  await host.attachChat(null);
  await host.attachChat({ id: 's1', agent_id: 'a' });
});

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  test(`${name}: the line shows, fades after two seconds, and nothing moves`, async () => {
    await withChat({ phone, width: 390, state: { sharing: sharing() } }, async ({ page, shot }) => {
      const line = page.getByRole('status').getByText(TEXT);
      const places = () => page.evaluate(() => ['.bubble-row', '.chat-panel-head', '#composer', '.chat-messages-inner'].map((name) => JSON.stringify(document.querySelector(name).getBoundingClientRect())));
      await line.waitFor();
      const from = Date.now();
      const before = await places();
      const box = await line.boundingBox();
      const head = await page.locator('.chat-head-grid').boundingBox();
      assert.ok(box.y >= head.y + head.height, 'under the header\'s buttons');
      assert.equal(await line.evaluate((item) => { const at = item.getBoundingClientRect(); return item.contains(document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2)); }), false, 'a press goes through it');
      assert.deepEqual(await overflows(page, '.chat-staff-line'), []);
      await shot('disclosure');
      await line.waitFor({ state: 'detached' });
      const stayed = Date.now() - from;
      assert.ok(stayed > 1500 && stayed < 3500, `gone after two seconds (${stayed} ms)`);
      assert.deepEqual(await places(), before);

      // Read again by the timer or attached again: not an opening. Opened again: it is.
      await page.evaluate(async () => { const host = document.querySelector('#chat-panel'); await host.chatPeople.refresh(); await host.attachChat({ id: 's1', agent_id: 'a' }); });
      await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople?.data);
      await page.waitForTimeout(100);
      assert.equal(await line.count(), 0);
      await reopen(page);
      await line.waitFor();
    });
  });
}

test('no fade with reduced motion', async () => {
  await withChat({ phone: false, reducedMotion: 'reduce', state: { sharing: sharing() } }, async ({ page }) => {
    const line = page.locator('.chat-staff-line');
    await page.getByText(TEXT).waitFor();
    assert.equal(await line.evaluate((item) => getComputedStyle(item).transitionDuration), '0s');
    await line.waitFor({ state: 'detached' });
  });
});

test('not for staff, a private or closed chat, or an agent with nobody behind it', async () => {
  const me = (role) => [{ ...OWNER, you: false }, { user_id: 'bo', display_name: 'Bo', role, guest: false, joined_at: 2, you: true }];
  const joined = access({ can_control: false, can_invite: false });
  const user = 'bo';
  await withChat({ phone: false, state: { user, sharing: sharing({ participants: me('joined'), access: joined }) } }, async ({ page, server }) => {
    await page.getByText(TEXT).waitFor();
    for (const over of [{ participants: me('staff') }, { staff: staff({ private: true }) }, { staff: staff({ closed: true }) }, { staff: staff({ available: false }) }, { staff: undefined }]) {
      server.sharing = sharing({ participants: me('joined'), access: joined, ...over });
      await reopen(page);
      await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople?.data);
      await page.waitForTimeout(100);
      assert.equal(await page.getByText(TEXT).count(), 0, JSON.stringify(over));
    }
  });
});
