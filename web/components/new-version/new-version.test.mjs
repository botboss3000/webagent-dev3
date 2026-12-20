import assert from 'node:assert/strict';
import test from 'node:test';

// A minimal DOM for the notice element.
globalThis.document = {createElement: () => ({hidden: false, setAttribute() {}, append() {}, addEventListener() {}})};
const {newVersionNotice, releaseTag} = await import('./new-version.js');

test('the tag is read from version.js text', () => {
  assert.equal(releaseTag("export const WEB_ASSET_VERSION = '45a1219faa3e';"), '45a1219faa3e');
  assert.equal(releaseTag('nothing'), null);
});

test('a newer served tag shows the notice; the same tag does not', async () => {
  let clock = 0;
  const served = {tag: 'aaa'};
  const notice = newVersionNotice({booted: 'aaa', every: 1000, now: () => clock,
    read: async () => "export const WEB_ASSET_VERSION = '" + served.tag + "';"});
  assert.equal(await notice.check(), false);
  served.tag = 'bbb';
  assert.equal(await notice.check(), false, 'throttled: no second read inside the interval');
  clock = 1500;
  assert.equal(await notice.check(), true);
  assert.equal(notice.root.hidden, false);
});

test('an unstamped source tab never checks', async () => {
  let reads = 0;
  const notice = newVersionNotice({booted: 'dev', read: async () => { reads += 1; return ''; }});
  assert.equal(await notice.check(), false);
  assert.equal(reads, 0);
});

test('a failed read keeps the notice hidden', async () => {
  const notice = newVersionNotice({booted: 'aaa', read: async () => { throw Error('offline'); }});
  assert.equal(await notice.check(), false);
});
