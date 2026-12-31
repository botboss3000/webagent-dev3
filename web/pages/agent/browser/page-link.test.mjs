// The links that open an agent's Browser page (page-link.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { chatOf, readLink, setChat, takeWanted, want } from './page-link.js';

const HERE = 'https://app.example';

const PAGE = HERE + '/app?tab=agents&agent=one&agentView=browser';

test('a link of the server is read', () => {
  // The same kind of link as in `a_result_links_to_its_tab_in_the_app` (crates/modules/browser/src/page.rs).
  const url = 'https://shop.example/a?b=1&c=%20d#e';
  const page = '&page=' + encodeURIComponent(url);
  assert.deepEqual(readLink(`${PAGE}&pageChat=c&pageTab=3${page}`, HERE), { agentId: 'one', url, chat: 'c', tab: 3 });
  assert.deepEqual(readLink(PAGE + page, HERE), { agentId: 'one', url, chat: '', tab: 0 });
  assert.deepEqual(readLink(PAGE, HERE), { agentId: 'one', url: '', chat: '', tab: 0 });
});

test('only links of this app count, and only web addresses are opened', () => {
  for (const url of ['javascript:alert(1)', 'file:///etc/passwd', 'about:blank']) assert.equal(readLink(`${PAGE}&page=${encodeURIComponent(url)}`, HERE).url, '', url);
  for (const href of [PAGE.replace('app.example', 'other.example'), HERE + '/app?tab=agents&agent=one&agentView=abilities', HERE + '/app?tab=agents&agentView=browser', HERE + '/x?tab=agents&agent=one&agentView=browser', 'http://[']) {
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
