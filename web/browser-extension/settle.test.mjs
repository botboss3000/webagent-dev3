// node --test web/browser-extension/settle.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import {changeSummary, settleByChange} from './settle.js';

// A page whose DOM changes at the given times (ms after the action); `navigateAt` replaces the
// document then (changes() answers null until the new page is watched).
function fakePage({changesAt = [], navigateAt = null, loadMs = 200, firstLoadMs = 0, allowed = true} = {}) {
  let t = 0, watchedAt = 0, doc = 0;
  const watches = [];
  const clock = () => t;
  const wait = ms => { t += ms; return Promise.resolve(); };
  const probe = {
    changes: async () => {
      if (navigateAt != null && t >= navigateAt && doc === 0) return null;
      const seen = changesAt.filter(at => at <= t && at >= watchedAt);
      const last = seen.length ? Math.max(...seen) : watchedAt;
      return {count: seen.length, quiet: t - last, ready: t >= firstLoadMs ? 'complete' : 'loading'};
    },
    watch: async () => { doc = 1; watchedAt = t; watches.push(t); },
    loaded: async () => (navigateAt == null || t < navigateAt || t >= navigateAt + loadMs) && t >= firstLoadMs,
    allowed: async () => allowed,
  };
  return {probe, clock, wait, now: () => t, watches};
}

test('a change that comes 800 ms after the action is waited for', async () => {
  const page = fakePage({changesAt: [800]});
  const result = await settleByChange(page.probe, page.clock, page.wait);
  assert.deepEqual(result, {changed: true});
  assert.ok(page.now() >= 1200 && page.now() < 1500, `settled at ${page.now()}`);
});

test('no change at all ends after the first-change wait, without claiming failure', async () => {
  const page = fakePage();
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: false});
  assert.ok(page.now() >= 1500 && page.now() < 1700);
});

test('a page that never stops changing ends at the cap and says so', async () => {
  const page = fakePage({changesAt: Array.from({length: 40}, (_, i) => i * 100)});
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: true, still_changing: true});
  assert.ok(page.now() >= 3000 && page.now() < 3200);
});

test('a navigation is waited through and the new page is watched', async () => {
  const page = fakePage({navigateAt: 300, loadMs: 500});
  const result = await settleByChange(page.probe, page.clock, page.wait);
  assert.deepEqual(result, {changed: true});
  assert.ok(page.now() >= 1200, `settled at ${page.now()}, before the new page was quiet`);
});

test('a page that takes 5 s to load is waited for, and the cap counts from the load', async () => {
  const page = fakePage({firstLoadMs: 5000, changesAt: [5100]});
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: true});
  assert.ok(page.now() >= 5500 && page.now() < 6000, `settled at ${page.now()}`);
});

test('a page still loading after 15 s says so', async () => {
  const page = fakePage({firstLoadMs: 60000});
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: true, still_loading: true});
  assert.ok(page.now() >= 15000 && page.now() < 15200);
});

test('a tab loading its next page behind a complete old document is waited for', async () => {
  const page = fakePage({navigateAt: 0, loadMs: 5000});
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: true});
  assert.ok(page.now() >= 5000, `settled at ${page.now()}`);
});

test('a new page the script may not run on is not watched', async () => {
  const page = fakePage({navigateAt: 300, loadMs: 200, allowed: false});
  assert.deepEqual(await settleByChange(page.probe, page.clock, page.wait), {changed: true});
  assert.deepEqual(page.watches, []);
});

const before = {url: 'https://a.test/', title: 'A', controls: [[1, 'button "Save"'], [2, 'textbox "Password"']]};

test('the summary names new and gone controls, with refs only for new ones', () => {
  const after = {url: 'https://a.test/', title: 'A', controls: [[2, 'textbox "Password"'], [9, 'button "Undo"']]};
  assert.deepEqual(changeSummary(before, after, {changed: true}),
    {added: ['[9] button "Undo"'], removed: ['button "Save"']});
});

test('address and title changes are reported', () => {
  const after = {url: 'https://a.test/done', title: 'Done', controls: before.controls};
  assert.deepEqual(changeSummary(before, after, {changed: true}), {url: 'https://a.test/done', title: 'Done'});
});

test('no change says so without calling it a failure', () => {
  const out = changeSummary(before, before, {changed: false});
  assert.match(out.no_visible_change, /does not mean the action failed/);
  assert.equal(Object.keys(out).length, 1);
});

test('a DOM change with the same controls is not called no change', () => {
  assert.deepEqual(changeSummary(before, before, {changed: true}), {});
});

test('long lists are capped and the rest counted', () => {
  const many = Array.from({length: 14}, (_, i) => [100 + i, `link "Item ${i}"`]);
  const out = changeSummary(before, {...before, controls: [...before.controls, ...many]}, {changed: true});
  assert.equal(out.added.length, 10);
  assert.equal(out.more, 4);
});

test('with no earlier read, controls are not called added', () => {
  const out = changeSummary({...before, controls: null}, {...before, controls: [[9, 'button "Undo"']]}, {changed: true});
  assert.equal(out.added, undefined);
});

test('a tab that left the list shows only its host', () => {
  assert.deepEqual(changeSummary(before, {host: 'other.test', controls: null}, {changed: true}), {host: 'other.test'});
});

test('a page still loading is reported', () => {
  assert.match(changeSummary(before, before, {changed: true, still_loading: true}).still_loading, /still loading/);
});

test('a page still changing at the cap is reported', () => {
  assert.match(changeSummary(before, before, {changed: true, still_changing: true}).still_changing, /kept changing/);
});

test('the summary never carries a field value', () => {
  // Labels come from read names (`role "name"`), which hold no values; a value-bearing line stays out.
  const after = {...before, controls: [...before.controls, [5, 'textbox "PIN"']]};
  assert.ok(!JSON.stringify(changeSummary(before, after, {changed: true})).includes('value='));
});
