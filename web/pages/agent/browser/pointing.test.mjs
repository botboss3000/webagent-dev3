// The worker's half of pointing (pointing.js) with a stand-in for the engine: a page is a small tree of elements.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createPointing } from './pointing.js';

/** items: { role, name, tag, box, up, field, frame, ignored }, by number; `up` is the parent's number. */
function made(items, { url = 'https://shop.example/' } = {}) {
  const handles = Object.fromEntries(Object.entries(items).map(([id, item]) => [id, { frame: BigInt(item.frame ?? 1), documentGeneration: 1n, node: BigInt(id) }]));
  const of = (handle) => items[handle.node];
  const under = (id, top) => { for (let at = items[id].up; at; at = items[at].up) if (String(at) === String(top)) return true; return false; };
  const ax = (id) => ({ handle: handles[id], role: items[id].role, name: items[id].name ?? '', ignored: Boolean(items[id].ignored), parent: handles[items[id].up],
    children: Object.keys(items).filter((child) => String(items[child].up) === id).map((child) => handles[child]) });
  const scrolledTo = [];
  const tab = {
    url: () => url, isDisposed: () => false,
    hitTest: (x, y) => handles[Object.keys(items).filter((id) => { const { box } = items[id]; return box && x >= box.x && y >= box.y && x < box.x + box.width && y < box.y + box.height; }).at(-1)],
    getPartialAXTree: (handle) => ax(String(handle.node)),
    getFullAXTree: ({ root }) => ({ root: root ?? handles[1], nodes: Object.keys(items).filter((id) => !root || id === String(root.node) || under(id, root.node)).map(ax) }),
    nodeBox: (handle) => of(handle).box, nodeState: (handle) => ({ tagName: of(handle).tag ?? 'DIV', editable: Boolean(of(handle).editable) }),
    querySelectorAll: (_, root) => Object.keys(items).filter((id) => items[id].field && under(id, root.node)).map((id) => handles[id]),
    evaluate: () => '[0,100]', scrollIntoView: (handle) => scrolledTo.push(Number(handle.node)),
  };
  const entry = { tab, main: 1n, chat: 'c', refs: new Map() };
  const state = { active: entry };
  const agent = {
    isControl: (role) => ['button', 'link', 'textbox'].includes(role), isEditor: (role) => role === 'textbox',
    numberOf: (_, handle) => (of(handle).role === 'button' ? 4 : undefined), about: () => ({ tab: 2, url, title: 'Shop' }),
  };
  return { pointing: createPointing({ agent, active: () => state.active, touched: () => {} }), items, entry, state, handles, scrolledTo };
}
const box = (x, y, width = 100, height = 20) => ({ x, y, width, height });
const PAGE = () => ({
  1: { role: 'RootWebArea', box: box(0, 0, 500, 500) },
  2: { role: 'button', name: 'Add to  cart', tag: 'BUTTON', box: box(10, 10), up: 1 },
  3: { role: 'generic', tag: 'SPAN', box: box(12, 12, 20, 10), up: 2 },
  4: { role: 'StaticText', name: 'Add to cart', up: 3 },
  5: { role: 'paragraph', name: 'Card 4111', tag: 'P', box: box(10, 100, 300, 40), up: 1 },
  6: { role: 'StaticText', name: 'Card number', up: 5 },
  7: { role: 'textbox', name: 'Card', tag: 'INPUT', field: true, box: box(150, 100), up: 5 },
  8: { role: 'StaticText', name: '4111', up: 7 },
});

test('the control around the point is meant, with its place on the page and its number', () => {
  const { pointing } = made(PAGE());
  assert.deepEqual(pointing.pick({ x: 15, y: 15 }), {
    chat: 'c', box: box(10, 10),
    element: { url: 'https://shop.example/', title: 'Shop', role: 'button', name: 'Add to cart', text: '', position: { x: 10, y: 110 }, tab: 2, ref: 4 },
  });
  assert.deepEqual(pointing.picked(), box(10, 10));
});

test('what stands in a field is never told, nor a name that may repeat it', () => {
  const { pointing } = made(PAGE());
  const line = pointing.pick({ x: 20, y: 120 }).element;
  assert.deepEqual([line.role, line.name, line.text], ['paragraph', '', 'Card number']);
  const field = pointing.pick({ x: 160, y: 105 }).element;
  assert.deepEqual([field.role, field.name, field.text], ['textbox', 'Card', '']);
  const items = PAGE();
  items[5].editable = true;
  assert.equal(made(items).pointing.pick({ x: 20, y: 120 }).element.text, '', 'the text of an editor');
  // A link written in an editor is named by its own words; the editor by its label.
  const editor = made({ 1: { role: 'RootWebArea', box: box(0, 0, 500, 500) }, 2: { role: 'textbox', name: 'Message', editable: true, box: box(0, 0, 200, 200), up: 1 },
    3: { role: 'link', name: 'my secret', tag: 'A', editable: true, box: box(10, 10), up: 2 }, 4: { role: 'StaticText', name: 'my secret', up: 3 } }).pointing;
  const told = [[15, 15], [150, 150]].map(([x, y]) => editor.pick({ x, y }).element).map(({ role, name, text }) => [role, name, text]);
  assert.deepEqual(told, [['link', '', ''], ['textbox', 'Message', '']]);
});

test('in a frame the place counts from the whole page', () => {
  const { pointing } = made({ 1: { role: 'RootWebArea', box: box(0, 0, 500, 500) }, 2: { role: 'Iframe', box: box(50, 60, 300, 300), up: 1 },
    3: { role: 'RootWebArea', box: box(0, 0, 300, 300), up: 2, frame: 2 }, 4: { role: 'button', name: 'Go', tag: 'BUTTON', box: box(5, 5), up: 3, frame: 2 } });
  assert.deepEqual(pointing.pick({ x: 6, y: 6 }).box, box(55, 65));
});

test('nothing is pointed at without a website, and nothing stays chosen on another tab', () => {
  assert.equal(made(PAGE(), { url: 'about:blank' }).pointing.pick({ x: 15, y: 15 }), null);
  const { pointing, state } = made(PAGE());
  pointing.pick({ x: 15, y: 15 });
  state.active = null;
  assert.equal(pointing.picked(), null);
});

test('an element is found again: by its number while it is the same, else the nearest of that name', () => {
  const items = PAGE();
  items[9] = { role: 'button', name: 'Add to cart', tag: 'BUTTON', box: box(10, 300), up: 1 };
  const { pointing, entry, handles, scrolledTo } = made(items);
  const told = { role: 'button', name: 'Add to cart', text: '', position: { x: 10, y: 380 } };
  assert.deepEqual(pointing.find(told), box(10, 300));
  entry.refs.set(4, handles[2]);
  assert.deepEqual(pointing.find({ ...told, ref: 4 }), box(10, 10));
  entry.refs.set(4, handles[5]);
  assert.deepEqual(pointing.find({ ...told, ref: 4 }), box(10, 300), 'the number is another element now');
  assert.deepEqual(scrolledTo, [9, 2, 9]);
  assert.equal(pointing.find({ ...told, name: 'Buy' }), null);
});
