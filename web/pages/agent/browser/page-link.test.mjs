// The links that open an agent's Browser page (page-link.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { linkTo, readLink, takeWanted, want } from './page-link.js';

const HERE = 'https://app.example';

test('a link is read back as it was made', () => {
  const url = 'https://shop.example/a?b=1&c=%20d#e';
  assert.deepEqual(readLink(linkTo('one', url, HERE), HERE), { agentId: 'one', url });
  assert.deepEqual(readLink(linkTo('one', '', HERE), HERE), { agentId: 'one', url: '' });
});

test('only links of this app count, and only web addresses are opened', () => {
  for (const url of ['javascript:alert(1)', 'file:///etc/passwd', 'about:blank']) {
    assert.equal(linkTo('one', url, HERE).includes('page='), false, url);
    assert.equal(readLink(`${HERE}/app?tab=agents&agent=one&agentView=browser&page=${encodeURIComponent(url)}`, HERE).url, '', url);
  }
  for (const href of [linkTo('one', '', 'https://other.example'), HERE + '/app?tab=agents&agent=one&agentView=abilities', HERE + '/app?tab=agents&agentView=browser', HERE + '/x?tab=agents&agent=one&agentView=browser', 'http://[']) {
    assert.equal(readLink(href, HERE), null, href);
  }
});

test('what a link asks for is taken once, and only by its own agent', () => {
  want({ agentId: 'one', url: 'https://a.example/' });
  assert.equal(takeWanted('one'), 'https://a.example/');
  assert.equal(takeWanted('one'), '');
  want({ agentId: 'one', url: 'https://a.example/' });
  assert.equal(takeWanted('two'), '');
  assert.equal(takeWanted('one'), '');
});
