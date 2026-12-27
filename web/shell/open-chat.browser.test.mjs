// Browser fixture: opening a chat this reader is not in, from a push or the All sessions page and
// from a link, on a phone and a computer: staff are asked before they join, a no changes nothing,
// and everybody else reads that the chat is not available.
import test from 'node:test';
import assert from 'node:assert/strict';
import { withChat } from '../chat/sharing/__fixtures__/shared-chat.mjs';

const offer = (over = {}) => ({ agent: { id: 'a', name: 'Fixture <b>x</b>' }, person: 'Bo', request: { id: 'h1', status: 'pending', requested_at: 1 }, in_chat: false, private: false, ...over });
const posts = (calls) => calls.filter((call) => call.method === 'POST' && call.path === '/sessions/s2/join');
const address = (page) => page.evaluate(() => new URL(location.href).searchParams.get('session_id'));
const shown = (page) => page.evaluate(() => document.querySelector('#chat-panel').dataset.session || '');

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  const chat = (state, run) => withChat({ phone, width: 390, state }, run);
  // On a phone the chat is the chat page.
  const open = (page) => page.evaluate(async (small) => {
    if (small) { document.querySelector('#chat-panel').classList.add('chat-page'); location.hash = '#/chat'; await new Promise((resolve) => setTimeout(resolve, 50)); }
    const { openInChat } = await import('/web/shell/open-chat.js');
    void openInChat('s2');
  }, phone);
  const question = (page) => page.getByRole('dialog', { name: 'Join Bo\'s chat with Fixture <b>x</b>?' });

  test(`${name}: staff are asked, and only a yes joins`, async () => {
    await chat({ other: { id: 's2', offer: offer() } }, async ({ page, calls, press, shot }) => {
      await open(page);
      const ask = question(page);
      await ask.getByText('Everyone in the chat will see that you joined.', { exact: true }).waitFor();
      assert.equal(await ask.locator('b').count(), 0);
      await shot('join-question');
      await press(ask.getByRole('button', { name: 'Not now' }));
      await ask.waitFor({ state: 'detached' });
      await page.waitForTimeout(100);
      assert.deepEqual([posts(calls).length, await shown(page), await address(page)], [0, 's1', 's1']);
      assert.equal(await page.getByText('It ships on Monday.').isVisible(), true, 'the chat that was open stays');
      await open(page);
      await press(ask.getByRole('button', { name: 'Join chat' }));
      await page.getByText('Where is my refund?').waitFor();
      assert.deepEqual([posts(calls).length, await shown(page), await address(page)], [1, 's2', 's2']);
    });
  });

  test(`${name}: a link asks the same when the page loads`, async () => {
    await chat({ other: { id: 's2', offer: offer({ request: { id: 'h1', status: 'taken', requested_at: 1 } }) } }, async ({ page, calls, press, shot }) => {
      const load = () => page.evaluate(async (profile) => {
        const host = document.querySelector('#chat-panel');
        await host.attachChat(null);
        const url = new URL(location.href);
        url.searchParams.set('session_id', 's2');
        history.replaceState(null, '', url);
        window.__webagentOpenSession = 's2';
        host.dataset.chatMount = '';
        await window.mountChat(host, profile, 'a');
      }, phone ? 'mobile' : 'desktop');
      await load();
      const ask = question(page);
      await ask.getByText('Bo\'s request was already taken. You can still join.').waitFor();
      await shot('join-taken');
      await press(ask.getByRole('button', { name: 'Not now' }));
      await page.waitForFunction(() => !new URL(location.href).searchParams.has('session_id'));
      assert.deepEqual([posts(calls).length, await shown(page)], [0, '']);
      await load();
      await press(ask.getByRole('button', { name: 'Join chat' }));
      await page.getByText('Where is my refund?').waitFor();
      assert.equal(await address(page), 's2');
    });
  });

  test(`${name}: nobody else is asked, and a refused join says why`, async () => {
    await chat({ other: { id: 's2' } }, async ({ page, server, calls, press }) => {
      await open(page);
      await page.getByText('This chat isn’t available. It was deleted or belongs to another account.').waitFor();
      assert.equal(await page.getByRole('dialog').count(), 0);
      server.other = { id: 's2', offer: offer(), refuse: [409, { error: 'Too many people are in this chat.' }] };
      await open(page);
      await press(question(page).getByRole('button', { name: 'Join chat' }));
      await page.getByText('You could not join this chat. Too many people are in this chat.').waitFor();
      server.other.refuse = [404, { error: 'Session not found' }];
      await open(page);
      await press(question(page).getByRole('button', { name: 'Join chat' }));
      await page.getByText('This chat isn’t available. It was deleted or belongs to another account.').waitFor();
      assert.equal(calls.filter((call) => call.path === '/sessions/s2').every((call) => call.method === 'GET'), true);
    });
  });
}
