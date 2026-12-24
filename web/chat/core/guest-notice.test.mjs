import test from 'node:test';
import assert from 'node:assert/strict';
import { guestNoticeText, widgetShowsGuestNotice } from './guest-notice.js';

test('the guest notice names the days kept, the owner and the archive length', () => {
  assert.equal(guestNoticeText({ keep_days: 30, archive_days: 365 }, 'Sam'),
    'Guest chats are kept for 30 days after their last use. After that, the owner of Sam keeps a copy for 1 year and can read it.');
  assert.equal(guestNoticeText({ keep_days: 365, archive_days: 730 }, 'Sam').endsWith('keeps a copy for 2 years and can read it.'), true);
  assert.equal(guestNoticeText({ keep_days: 7, archive_days: 90 }, 'Sam').endsWith('keeps a copy for 90 days and can read it.'), true);
  assert.equal(guestNoticeText({ keep_days: 30, archive_days: 0 }, 'Sam'),
    'Guest chats are kept for 30 days after their last use. Then they are deleted.');
  assert.equal(guestNoticeText(null, 'Sam'), '');
});

test('the widget shows the notice to signed-out and guest visitors, never to a signed-in member', () => {
  const now = 1000;
  assert.equal(widgetShowsGuestNotice({ credential: null, expires: 0, identity: {}, now }), true);
  assert.equal(widgetShowsGuestNotice({ credential: 'c', expires: 900, identity: { is_guest: false }, now }), true);
  assert.equal(widgetShowsGuestNotice({ credential: 'c', expires: 2000, identity: { is_guest: true }, now }), true);
  assert.equal(widgetShowsGuestNotice({ credential: 'c', expires: 2000, identity: { is_guest: false }, now }), false);
  assert.equal(widgetShowsGuestNotice({ credential: 'c', expires: 2000, identity: {}, now }), false);
});
