// Browser fixture: the messages of a chat with others in it, on a phone and a computer: one's own on
// the right, everybody else's on the left with their name, the mark on a taken-back message, whether it
// came with the messages or over the stream, and the composer's hint. A chat of one stays as it was.
import test from 'node:test';
import assert from 'node:assert/strict';
import { OWNER, start, withChat } from '../sharing/__fixtures__/shared-chat.mjs';

const BO = { user_id: 'bo', display_name: 'Bo <b>Berg</b>', role: 'joined', guest: true, joined_at: 2, you: false };
const EVE = { user_id: 'eve', display_name: 'Eve', role: 'staff', guest: false, joined_at: 3, you: false };
const shared = () => ({ ...start().sharing, people: { revision: 2, last_seq: 0, unread: 1, joined_can_invite: false, shown: true }, participants: [OWNER, BO, EVE] });

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  test(`${name}: messages name who wrote them, and a taken-back one says so`, async () => {
    const row = (seq, over) => ({ id: 'm' + seq, seq, role: 'user', author_id: 'bo', author_name: 'Bo <b>Berg</b>', content: 'Text ' + seq, created_at: 1766740000 + seq, ...over });
    const messages = [row(1, { author_id: 'ann', author_name: 'Ann', content: 'Can you check the order?' }), row(2, { author_guest: true, content: 'And can it come to my office instead of the shop?' }),
      { id: 'm3', seq: 3, role: 'assistant', content: 'It ships on Monday.', created_at: 1766740003 }, row(4, { author_id: 'eve', author_name: 'Eve', content: 'I will ask the warehouse.' }),
      row(5, { author_guest: true, withdrawn: true, content: 'Never mind the office.' }), row(6, { author_id: 'ann', author_name: 'Ann', run_id: 'r6', content: 'Send it to the shop.' }),
      // Staff who left are in no list of people any more, and a visitor's guest account is called Guest.
      row(7, { author_id: 'cy', author_name: 'Cy', author_staff: true, content: 'Done.' }), row(8, { author_id: 'gus', author_name: 'Guest', author_guest: true, content: 'Thanks.' })];
    await withChat({ phone, state: { messages, sharing: shared() } }, async ({ page, notify, shot }) => {
      const at = (id) => page.locator(`[data-public-id="${id}"]`);
      await page.waitForFunction(() => document.querySelector('.bubble-row-other'));
      const sides = await page.evaluate(() => Object.fromEntries([...document.querySelectorAll('.bubble-row')].map((item) => { const box = item.querySelector('.bubble').getBoundingClientRect(); return [item.dataset.publicId, { left: box.left, right: innerWidth - box.right }]; })));
      assert.ok(sides.m1.right < sides.m1.left, 'the reader\'s own on the right');
      // A long one may fill the row, so it is judged by its start: at the left edge, as the reader's own end at the right.
      assert.ok(sides.m2.left <= sides.m1.right && sides.m2.left < sides.m1.left, 'somebody else\'s on the left');
      assert.equal(await at('m1').locator('.bubble-writer').count(), 0);
      assert.equal(await at('m2').locator('.bubble-writer').textContent(), 'Bo <b>Berg</b> (guest)');
      // Undo is for one's own message.
      assert.equal(await at('m1').locator('.turn-gutter [aria-label*="ndo"]').count(), 1);
      assert.equal(await at('m2').locator('.turn-gutter [aria-label*="ndo"]').count(), 0);
      assert.equal(await at('m4').locator('.bubble-writer').textContent(), 'Eve (staff)');
      assert.equal(await at('m7').locator('.bubble-writer').textContent(), 'Cy (staff)');
      assert.equal(await at('m8').locator('.bubble-writer').textContent(), 'Guest');
      assert.equal(await page.locator('#chat-messages b').count(), 0);
      const mark = 'Taken back - the agent didn\'t read it';
      assert.equal(await at('m5').getByText(mark).isVisible(), true);
      assert.equal(await at('m6').getByText(mark).count(), 0);
      assert.equal(await page.locator('.composer-input').getAttribute('placeholder'), 'Message the agent');
      await shot('bubbles');
      // Taken back while the chat is open: the stream names the run.
      notify(['r6']);
      await at('m6').getByText(mark).waitFor();
      assert.equal(await at('m1').getByText(mark).count(), 0);
    });
  });
}

test('a chat nobody joined shows no name, no People button and its own hint', async () => {
  await withChat({ phone: false }, async ({ page }) => {
    assert.equal(await page.locator('.bubble-writer, .bubble-row-other').count(), 0);
    assert.equal(await page.getByRole('button', { name: /^People/ }).count(), 0);
    assert.equal(await page.locator('.composer-input').getAttribute('placeholder'), 'Send a message');
  });
});
