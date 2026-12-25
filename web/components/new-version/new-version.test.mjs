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

test('a page that updates itself shows the bar only when that fails', async () => {
  const asked = [];
  let answer = async () => false;
  let clock = 0;
  const notice = newVersionNotice({booted: 'aaa', every: 1000, now: () => clock,
    read: async () => "export const WEB_ASSET_VERSION = 'bbb';", update: tag => { asked.push(tag); return answer(); }});
  assert.equal(await notice.check(), false, 'not now: no bar');
  clock = 1500;
  answer = async () => true;
  assert.equal(await notice.check(), false, 'updated: no bar');
  clock = 3000;
  answer = async () => { throw Error('offline'); };
  assert.equal(await notice.check(), true, 'failed: the bar offers a reload');
  assert.deepEqual(asked, ['bbb', 'bbb', 'bbb']);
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
