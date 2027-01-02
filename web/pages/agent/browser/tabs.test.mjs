// The tabs of the Browser page (tabs.js): links, making room, and what is kept.
import test from 'node:test';
import assert from 'node:assert/strict';
import { CLOSED, createClosed, handDown, inUse, lastUsed, linked, toClose, toKeep, toSleep, visiting } from './tabs.js';

const made = (id, chat, url, more = {}) => ({ id, chat, mine: false, used: id, seen: [url], kept: null, loaded: url, navigating: 0, tab: { url: () => url, title: () => 'T' + id, isDisposed: () => false }, ...more });

test('when the tab of the newest run closes, the chat’s next tab stands for that run', () => {
  const tabs = [made(1, 'c', 'https://a.example/', { run: { id: 'r1', at: 1 } }), made(2, 'c', 'https://b.example/', { run: { id: 'r2', at: 2 } }), made(3, 'd', 'https://c.example/')];
  handDown(tabs, tabs[1]);
  assert.equal(tabs[0].run.id, 'r2');
  handDown(tabs, tabs[2]);
  assert.equal(toKeep(tabs, tabs[0])[0].run.id, 'r2', 'and it is kept');
  assert.equal(tabs[2].run, undefined);
});

test('a link shows its own tab, also after the tab went on, and never a stranger with the same number', () => {
  const tabs = [made(1, '', 'https://a.example/'), made(2, 'c', 'https://a.example/next', { seen: ['https://a.example/'] }), made(3, 'd', 'https://b.example/')];
  assert.equal(linked(tabs, { url: 'https://a.example/', chat: 'c', tab: 2 }).id, 2);
  assert.equal(linked(tabs, { url: 'https://a.example/', chat: 'x', tab: 2 }).id, 1, 'by its address');
  assert.equal(linked(tabs, { url: 'https://c.example/', chat: 'c', tab: 2 }), undefined, 'a number from another device');
  assert.equal(linked(tabs, { url: 'https://b.example/' }).id, 3);
});

test('the agent’s longest unused tab makes room, never one the person needs', () => {
  const tabs = [made(1, ''), made(2, 'c', '', { mine: true }), made(3, 'c'), made(4, 'd', '', { navigating: 1 }), made(5, 'd'), made(6, 'd', '', { used: 0 }), made(7, 'c')];
  const none = () => false;
  assert.equal(toClose(tabs, tabs[0], none).id, 6);
  assert.equal(toClose(tabs, tabs[5], none).id, 3, 'not the one that shows');
  assert.equal(toClose(tabs, tabs[5], (entry) => entry.id === 3).id, 5, 'not one with a question open');
  assert.equal(toClose(tabs.slice(0, 2), tabs[0], none), undefined);
  assert.equal(lastUsed(tabs, 'c').id, 7);
  assert.equal(lastUsed(tabs, 'x'), undefined);
});

test('a tab of the run at work never closes to make room; one of an earlier run may', () => {
  const tabs = [made(1, 'c', '', { run: { id: 'now', at: 1 } }), made(2, 'c', '', { run: { id: 'before', at: 1 } }), made(3, 'd', '', { run: { id: 'other', at: 1 } }), made(4, 'e')];
  const runs = new Map([['c', 'now'], ['d', 'other']]);
  const used = (live) => (entry) => inUse(entry, runs, (chat) => live.includes(chat));
  assert.equal(toClose(tabs, null, used(['c', 'd'])).id, 2, 'not the one unused for longest');
  assert.equal(toClose([tabs[0], tabs[2]], null, used(['c', 'd'])), undefined, 'rather none');
  assert.equal(toClose(tabs, null, used([])).id, 1, 'its run is over');
  const d = runs.get('d');
  for (const unknown of [undefined, '']) {
    runs.set('d', unknown);
    assert.equal(inUse({ chat: 'd', run: { id: 'R1' } }, runs, () => true), true, 'the run at work is not known');
  }
  runs.set('d', d);
  assert.equal(inUse({ chat: 'd', run: { id: '' } }, runs, () => true), true, 'the run that opened the tab was not known');
  assert.equal(inUse({ chat: 'd', run: { id: 'older' } }, runs, () => true), false);
  const lately = (minutes, knows) => inUse({ chat: 'f', run: { id: 'R', at: Date.now() - minutes * 60_000 } }, runs, () => false, () => knows);
  assert.deepEqual([lately(5, false), lately(5, true), lately(40, false)], [true, false, false], 'a chat the page heard nothing about');
});

test('the agent hears once which of its tabs closed and why, and no address of the person’s', () => {
  const closed = createClosed();
  closed.note(made(4, 'c', 'https://a.example/secret?x=1', { driver: 'agent' }), CLOSED.room(20));
  closed.note(made(5, 'c', 'https://private.example/', { driver: 'person' }), CLOSED.person());
  closed.note(made(6, '', 'https://mine.example/'), CLOSED.person());
  assert.match(closed.why('c', 4), /make room/);
  assert.equal(closed.why('c', 6), '');
  assert.equal(closed.why('d', 4), '', 'another chat’s');
  const told = closed.tell('c');
  assert.deepEqual(told, ['Tab 4 (a.example) is gone: it was closed to make room, because at most 20 tabs can be open and it was unused for longest.', 'Tab 5 is gone: the person closed it.']);
  assert.deepEqual(closed.tell('c'), []);
  assert.match(closed.why('c', 4), /make room/, 'a later call for it still says why');
});

test('the longest unused page goes to sleep, the person’s last', () => {
  const tabs = [made(1, '', '', { mine: true }), made(2, 'c', '', { asleep: true }), made(3, 'c'), made(4, 'd'), made(5, 'd', '', { navigating: 1 })];
  const none = () => false;
  assert.equal(toSleep(tabs, tabs[3], none).id, 3);
  assert.equal(toSleep(tabs, tabs[2], (entry) => entry.id === 4).id, 1);
  assert.equal(toSleep(tabs, tabs[0], (entry) => entry.id > 2), undefined);
});

test('open tabs are kept, and only one that has loaded opens by itself later', () => {
  const tabs = [made(1, '', 'about:blank'), made(2, 'c', 'https://a.example/'), made(3, 'c', 'about:blank', { opening: 'https://slow.example/' }),
    made(4, '', 'https://b.example/', { loaded: 'https://a.example/' }), made(5, 'd', 'about:blank', { kept: { url: 'https://k.example/', title: 'K', ok: true } })];
  const kept = toKeep(tabs, tabs[1], 'now');
  assert.equal(kept[0].inChat, 'now', 'the chat the person is in, not the tab’s');
  assert.deepEqual(kept.map(({ id, url, title, ok, active }) => [id, url, title, ok, active === true]), [
    [2, 'https://a.example/', 'T2', true, true], [3, 'https://slow.example/', 'T3', false, false],
    [4, 'https://b.example/', 'T4', false, false], [5, 'https://k.example/', 'K', true, false]]);
});

test('a tab that was not open yet keeps its address when its page fails or is stopped', async () => {
  const kept = { url: 'https://k.example/', title: 'K', ok: true };
  const tab = (url = 'about:blank') => made(1, 'c', url, { kept: { ...kept } });
  const failed = tab();
  assert.deepEqual(await visiting(failed, async () => { assert.equal(failed.kept, null); return { ok: false }; }), { ok: false });
  assert.deepEqual(failed.kept, { ...kept, ok: false });
  const opened = tab('https://k.example/');
  await visiting(opened, async () => ({ ok: true }));
  assert.equal(opened.kept, null);
  // A second visit stops the first: only the last one decides.
  const twice = tab();
  let end;
  twice.navigating = 1;
  const first = visiting(twice, () => new Promise((done) => { end = done; }));
  const second = visiting(twice, async () => { end(); await first; assert.equal(twice.kept, null); twice.navigating = 0; });
  await second;
  assert.deepEqual(twice.kept, { ...kept, ok: false });
  const fresh = made(2, '', 'about:blank');
  await visiting(fresh, async () => ({ ok: false }));
  assert.equal(fresh.kept, null, 'a new tab has no address to go back to');
});

test('an empty tab that slept is empty again, not waiting to be opened', async () => {
  const entry = made(1, '', 'about:blank', { kept: { url: 'about:blank', title: '', ok: true } });
  await visiting(entry, async () => ({ ok: true }));
  assert.equal(entry.kept, null);
});

test('who has control survives a reload, scrolling does not', () => {
  const tab = (control) => ({ id: 1, tab: { url: () => 'https://a.example/', title: () => '', isDisposed: () => false }, chat: 's', used: 1, seen: [], look: { name: 'Ada' }, control });
  const kept = (control) => toKeep([tab(control)], null)[0];
  assert.deepEqual(kept({ kind: 'person', since: 5, said: 0, line: '' }).look, { name: 'Ada' });
  assert.equal('control' in kept({ kind: 'scroll', until: 9 }), false);
  assert.equal('control' in kept(null), false);
});
