// Transcript zoom: the damped pinch and Ctrl+wheel maths and the mounted gesture handlers.
// Ported from the old chat-zoom test; the web module takes its clamp from the caller.
import test from 'node:test';
import assert from 'node:assert/strict';

// A just-enough element: the zoom chip is built and torn down, never laid out.
function element() {
  const node = {
    style: {}, dataset: {}, children: [], hidden: false,
    classList: { add() {}, remove() {} },
    setAttribute() {}, addEventListener() {}, remove() {},
    append(...kids) { node.children.push(...kids); },
  };
  return node;
}
globalThis.document = { documentElement: { style: { zoom: '' } }, createElement: element };
const { pinchZoom, wheelZoom, mountZoom } = await import('./zoom.js');
const clamp = (value) => Math.min(2.5, Math.max(0.7, value));

test('zoom levels are damped and clamped to 70%-250%', () => {
  assert.equal(clamp(0.1), 0.7);
  assert.equal(clamp(9), 2.5);
  assert.ok(Math.abs(pinchZoom(1, 2, clamp) - 1.12) < 1e-9, 'a 2x finger spread zooms about 1.12x');
  assert.ok(pinchZoom(1, 0.5, clamp) < 1);
  assert.equal(pinchZoom(2.5, 4, clamp), 2.5);
  assert.ok(wheelZoom(1, -100, 0, clamp) > 1 && wheelZoom(1, 100, 0, clamp) < 1);
  assert.equal(wheelZoom(1, -1, 1, clamp), wheelZoom(1, -16, 0, clamp), 'line deltas count as 16 px');
  assert.equal(wheelZoom(1, -1, 2, clamp), wheelZoom(1, -100, 0, clamp), 'page deltas count as 100 px');
  assert.equal(wheelZoom(2.5, -5000, 0, clamp), 2.5);
});

function target() {
  const handlers = {};
  return { handlers, addEventListener: (type, fn) => { handlers[type] = fn; }, getBoundingClientRect: () => ({ height: 40 }) };
}
function mount(config) {
  const store = new Map();
  globalThis.localStorage = { getItem: (key) => store.get(key) ?? null, setItem: (key, value) => store.set(key, value) };
  const props = new Map();
  const inner = { style: { setProperty: (name, value) => props.set(name, value), removeProperty: (name) => props.delete(name) } };
  const scroller = target();
  const root = { append() {} };
  const dispose = mountZoom({ root, scroller, inner, header: null, config });
  return { scroller, props, store, dispose };
}

test('Ctrl+wheel zooms the transcript rows and remembers the level', () => {
  const view = mount();
  let prevented = false;
  view.scroller.handlers.wheel({ ctrlKey: false, deltaY: -100, deltaMode: 0, preventDefault() { prevented = true; } });
  assert.equal(prevented, false, 'a plain wheel scrolls as usual');
  assert.equal(view.props.has('--v3-chat-zoom'), false);
  view.scroller.handlers.wheel({ ctrlKey: true, deltaY: -100, deltaMode: 0, preventDefault() { prevented = true; } });
  assert.equal(prevented, true);
  assert.ok(Number(view.props.get('--v3-chat-zoom')) > 1);
  assert.equal(view.store.get('chatZoomLevel'), view.props.get('--v3-chat-zoom'));
  view.dispose();
  assert.equal(view.props.has('--v3-chat-zoom'), false, 'unmounting restores 100%');
});

test('a two-finger pinch zooms and a one-finger touch does not', () => {
  const view = mount();
  const touch = (x1, x2) => ({ touches: [{ clientX: x1, clientY: 0 }, { clientX: x2, clientY: 0 }], cancelable: true, preventDefault() {} });
  view.scroller.handlers.touchstart({ touches: [{ clientX: 0, clientY: 0 }], cancelable: true, preventDefault() {} });
  view.scroller.handlers.touchmove({ touches: [{ clientX: 0, clientY: 0 }], cancelable: true, preventDefault() {} });
  assert.equal(view.props.has('--v3-chat-zoom'), false);
  view.scroller.handlers.touchstart(touch(0, 100));
  view.scroller.handlers.touchmove(touch(0, 200));
  assert.ok(Math.abs(Number(view.props.get('--v3-chat-zoom')) - 1.12) < 1e-9);
  view.scroller.handlers.touchend();
  view.scroller.handlers.touchmove(touch(0, 400));
  assert.ok(Math.abs(Number(view.props.get('--v3-chat-zoom')) - 1.12) < 1e-9, 'moves after the fingers lift are ignored');
});

test('a saved level is clamped to the configured range and disabled zoom mounts nothing', () => {
  globalThis.localStorage = { getItem: () => '9', setItem() {} };
  const props = new Map();
  const inner = { style: { setProperty: (name, value) => props.set(name, value), removeProperty: (name) => props.delete(name) } };
  mountZoom({ root: { append() {} }, scroller: target(), inner, header: null, config: { max: 1.5 } });
  assert.equal(props.get('--v3-chat-zoom'), '1.5');
  const off = target();
  mountZoom({ root: { append() {} }, scroller: off, inner, header: null, config: { enabled: false } });
  assert.deepEqual(Object.keys(off.handlers), []);
});
