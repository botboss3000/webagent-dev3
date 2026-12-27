// node --test web/browser-extension/settle.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import {changeSummary, settleByChange, settleLoad} from './settle.js';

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

// settleLoad on a fake tab: `loadsAt` (ms) when it completes (never: Infinity), `text` and the time
// `stableAt` after which its shape stops changing.
function fakeLoad({loadsAt = Infinity, text = 0, stableAt = Infinity, doc = 1, ready = 'interactive'} = {}) {
  let t = 0;
  return {
    now: () => t, wait: ms => { t += ms; return Promise.resolve(); },
    page: {tab: 7,
      status: async () => (t >= loadsAt ? 'complete' : 'loading'),
      state: async () => ({ready: t >= loadsAt ? 'complete' : ready, doc, text, shape: t < stableAt ? 's' + t : 'done'})},
    elapsed: () => t,
  };
}

test('settleLoad: a page that loads returns true at once', async () => {
  const f = fakeLoad({loadsAt: 1000});
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), true);
  assert.ok(f.elapsed() <= 1250);
});

test('settleLoad: a never-ending page that shows stable text stops after 2 s quiet', async () => {
  const f = fakeLoad({text: 40, stableAt: 1000});
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), false);
  assert.ok(f.elapsed() >= 3000 && f.elapsed() <= 3500, String(f.elapsed()));
});

test('settleLoad: an empty changing page waits 15 s once, then 2 s for the same document', async () => {
  const waited = new Map();
  const first = fakeLoad({text: 0});
  assert.equal(await settleLoad(first.page, waited, undefined, first.now, first.wait), false);
  assert.ok(first.elapsed() >= 15000 && first.elapsed() < 15500);
  const again = fakeLoad({text: 0});
  assert.equal(await settleLoad(again.page, waited, undefined, again.now, again.wait), false);
  assert.ok(again.elapsed() >= 2000 && again.elapsed() < 2500, String(again.elapsed()));
  const other = fakeLoad({text: 0, doc: 2});
  assert.equal(await settleLoad(other.page, waited, undefined, other.now, other.wait), false);
  assert.ok(other.elapsed() >= 15000, 'a new document gets the full wait again');
});

// A tab that shows the page being left (doc 1, complete, its text unchanged) until `newAt`, then
// the new document (doc 2) that completes at `loadsAt`. `statusAt` the time the tab starts
// loading (Firefox can still say complete for a moment after navigate).
function fakeNavigate({newAt = 4000, loadsAt = 5000, statusAt = 0} = {}) {
  let t = 0;
  return {
    now: () => t, wait: ms => { t += ms; return Promise.resolve(); }, elapsed: () => t,
    page: {tab: 9,
      status: async () => (t < statusAt || t >= loadsAt ? 'complete' : 'loading'),
      state: async () => (t < newAt ? {ready: 'complete', doc: 1, text: 50, shape: 'old'}
        : {ready: t >= loadsAt ? 'complete' : 'interactive', doc: 2, text: 30, shape: 'new' + Math.min(t, newAt + 500)})},
  };
}

test('settleLoad: navigate waits past the old page until the new one has loaded', async () => {
  const f = fakeNavigate({newAt: 4000, loadsAt: 5000});
  assert.equal(await settleLoad(f.page, new Map(), 1, f.now, f.wait), true);
  assert.ok(f.elapsed() >= 5000, String(f.elapsed()));
});

test('settleLoad: Firefox still says complete right after navigate: the old page is not taken', async () => {
  const f = fakeNavigate({newAt: 1000, loadsAt: 3000, statusAt: 500});
  assert.equal(await settleLoad(f.page, new Map(), 1, f.now, f.wait), true);
  assert.ok(f.elapsed() >= 3000, String(f.elapsed()));
});

test('settleLoad: leaving a page that already had its full wait still waits for the new one', async () => {
  const waited = new Map([[9, 1]]);
  const f = fakeNavigate({newAt: 6000, loadsAt: 7000});
  assert.equal(await settleLoad(f.page, waited, 1, f.now, f.wait), true);
  assert.ok(f.elapsed() >= 7000, String(f.elapsed()));
});

test("settleLoad: the new page never shows: 'old', not the old page's contents", async () => {
  const f = fakeNavigate({newAt: Infinity, loadsAt: Infinity});
  assert.equal(await settleLoad(f.page, new Map(), 1, f.now, f.wait), 'old');
  assert.ok(f.elapsed() >= 15000);
});

test("settleLoad: without `from`, a pending navigation (Chrome) keeps the old page out: 'old'", async () => {
  const f = fakeNavigate({newAt: Infinity, loadsAt: Infinity});
  f.page.pending = async () => true;
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), 'old');
  const g = fakeNavigate({newAt: 4000, loadsAt: Infinity});
  g.page.pending = async () => g.elapsed() < 4000;
  assert.equal(await settleLoad(g.page, new Map(), undefined, g.now, g.wait), false, 'the new page stops early once it is stable');
  assert.ok(g.elapsed() >= 6500 && g.elapsed() < 8000, String(g.elapsed()));
});

test('settleLoad: without `from` and nothing pending, a finished page with a hanging frame is the page', async () => {
  const waited = new Map();
  const f = fakeNavigate({newAt: Infinity, loadsAt: Infinity});
  assert.equal(await settleLoad(f.page, waited, undefined, f.now, f.wait), false);
  assert.ok(f.elapsed() >= 15000 && f.elapsed() < 15500);
  const again = fakeNavigate({newAt: Infinity, loadsAt: Infinity});
  assert.equal(await settleLoad(again.page, waited, undefined, again.now, again.wait), false);
  assert.ok(again.elapsed() >= 2000 && again.elapsed() < 2500, 'the next read takes 2 s at most: ' + again.elapsed());
});

test('settleLoad: an address on the same page (no `from`) returns at once', async () => {
  let t = 0;
  const page = {tab: 3, status: async () => 'complete', state: async () => ({ready: 'complete', doc: 1, text: 5, shape: 'x'})};
  assert.equal(await settleLoad(page, new Map(), undefined, () => t, ms => { t += ms; return Promise.resolve(); }), true);
  assert.equal(t, 0);
});

test('settleLoad: a navigation called off (stayed on the page) returns the page after 1 s', async () => {
  const f = fakeNavigate({newAt: Infinity, loadsAt: 0});
  assert.equal(await settleLoad(f.page, new Map(), 1, f.now, f.wait), true);
  assert.ok(f.elapsed() >= 1000 && f.elapsed() < 1500, String(f.elapsed()));
});

test('settleLoad: a take-over during loading ends the wait at once', async () => {
  const f = fakeLoad({text: 0});
  f.page.stopped = async () => f.elapsed() >= 2500;
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), true);
  assert.ok(f.elapsed() >= 2500 && f.elapsed() <= 2750, String(f.elapsed()));
});

test('settleLoad: a complete tab showing the browser error page is not waited for', async () => {
  const f = fakeLoad({loadsAt: 500});
  f.page.state = async () => null;
  f.page.failed = async () => true;
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), true);
  assert.ok(f.elapsed() <= 750, String(f.elapsed()));
});

test('settleLoad: an unreadable page that has not failed is still waited for', async () => {
  const f = fakeLoad({loadsAt: 500});
  f.page.state = async () => null;
  f.page.failed = async () => false;
  assert.equal(await settleLoad(f.page, new Map(), undefined, f.now, f.wait), false);
  assert.ok(f.elapsed() >= 15000, String(f.elapsed()));
});

test('pageWords: only the page text and control names, never the extension words', async () => {
  const {pageWords} = await import('./settle.js');
  const words = pageWords(['[cover] Something is drawn over the page; close or answer it', '[page] The page behind it:',
    '[12] button "Send" value="draft" (focused)', '# Title', '(The rest of the page is hidden behind this dialog: it cannot be used)',
    '[frame] other.test', '[3] may be clickable "Schließen"', 'Plain text']);
  assert.equal(words, 'send draft title schließen plain text');
  for (const own of ['close', 'button', 'clickable', 'dialog', 'other.test', 'page']) assert.ok(!words.includes(own), own);
});
