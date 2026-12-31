// The links that open an agent's Browser page (page-link.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { chatOf, linkTo, readLink, setChat, takeWanted, want } from './page-link.js';

const HERE = 'https://app.example';

test('a link is read back as it was made', () => {
  const url = 'https://shop.example/a?b=1&c=%20d#e';
  assert.deepEqual(readLink(linkTo('one', url, { chat: 'c', tab: 3 }, HERE), HERE), { agentId: 'one', url, chat: 'c', tab: 3 });
  assert.deepEqual(readLink(linkTo('one', url, {}, HERE), HERE), { agentId: 'one', url, chat: '', tab: 0 });
  assert.deepEqual(readLink(linkTo('one', '', { chat: 'c', tab: 3 }, HERE), HERE), { agentId: 'one', url: '', chat: '', tab: 0 });
});

test('only links of this app count, and only web addresses are opened', () => {
  for (const url of ['javascript:alert(1)', 'file:///etc/passwd', 'about:blank']) {
    assert.equal(linkTo('one', url, {}, HERE).includes('page='), false, url);
    assert.equal(readLink(`${HERE}/app?tab=agents&agent=one&agentView=browser&page=${encodeURIComponent(url)}`, HERE).url, '', url);
  }
  for (const href of [linkTo('one', '', {}, 'https://other.example'), HERE + '/app?tab=agents&agent=one&agentView=abilities', HERE + '/app?tab=agents&agentView=browser', HERE + '/x?tab=agents&agent=one&agentView=browser', 'http://[']) {
    assert.equal(readLink(href, HERE), null, href);
  }
});

test('what a link asks for is taken once, and only by its own agent', () => {
  const link = { url: 'https://a.example/', chat: 'c', tab: 2 };
  want({ agentId: 'one', ...link });
  assert.deepEqual(takeWanted('one'), link);
  assert.equal(takeWanted('one'), null);
  want({ agentId: 'one', ...link });
  assert.equal(takeWanted('two'), null);
  assert.equal(takeWanted('one'), null);
  setChat('one', 'c');
  assert.deepEqual([chatOf('one'), chatOf('two')], ['c', '']);
});
