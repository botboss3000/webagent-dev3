// The back-press component: one claimed press runs its handler once, an unclaimed press
// falls through to the shell, and a surface that closes itself drops its own entry
// without the shell mistaking that pop for a new press.
import assert from 'node:assert/strict';

const stack = [{ webagentBack: false }];
let index = 0;
globalThis.history = {
  get state() {
    return stack[index];
  },
  pushState(state) {
    index += 1;
    stack.length = index + 1;
    stack[index] = state;
  },
  back() {
    index -= 1;
  },
};
globalThis.location = { href: 'https://example.test/web/index.html' };

const { pushBackHandler, consumeBack, installEscapeClose, backSettled } = await import('./history-back.js');

assert.equal(consumeBack(), false, 'an unclaimed press falls through to the shell');

let closed = 0;
const release = pushBackHandler(() => {
  closed += 1;
  return true;
});
assert.equal(history.state.webagentBack, true, 'the claim pushes its own history entry');
assert.equal(consumeBack(), true, 'the claimed press is consumed');
assert.equal(closed, 1, 'the handler ran once');

// The press already consumed the entry, so the surface closing itself must not pop again.
const afterPress = index;
release();
assert.equal(index, afterPress, 'releasing a consumed claim leaves history alone');

// A surface that closes itself removes its entry, and the shell swallows its own pop.
const releaseOwn = pushBackHandler(() => false);
const claimed = index;
releaseOwn();
assert.equal(index, claimed - 1, 'closing the surface pops its own entry');
assert.equal(consumeBack(), true, 'the shell swallows the pop it caused itself');

// Esc: the capture listener runs first, then any surface's own handler, then the bubble listener.
const listeners = [];
installEscapeClose({ addEventListener: (type, fn, capture) => listeners.push({ type, fn, capture: Boolean(capture) }) });
const press = (init = {}, own = null) => {
  const event = { key: 'Escape', defaultPrevented: false, isComposing: false, repeat: false,
    altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...init,
    preventDefault() { this.defaultPrevented = true; } };
  for (const l of listeners) if (l.capture) l.fn(event);
  own?.(event);
  for (const l of listeners) if (!l.capture) l.fn(event);
  return event;
};

const idle = index;
assert.equal(press().defaultPrevented, false, 'Esc with nothing open is left alone');
assert.equal(index, idle, 'Esc with nothing open never goes back a page');

const shut = [];
pushBackHandler(() => { shut.push('lower'); return true; });
pushBackHandler(() => { shut.push('upper'); return true; });
const open = index;
assert.equal(press().defaultPrevented, true, 'Esc with a surface open is handled');
assert.equal(index, open - 1, 'Esc presses back once');
assert.equal(consumeBack(), true, 'the shell hands that back press to the surface');
assert.deepEqual(shut, ['upper'], 'one Esc closes only the newest surface');

for (const init of [{ shiftKey: true }, { ctrlKey: true }, { isComposing: true }, { repeat: true }, { key: 'Enter' }]) {
  const before = index;
  press(init);
  assert.equal(index, before, `ignored: ${JSON.stringify(init)}`);
}

// A surface that answers Esc itself drops its own layer; the shared Esc must not close another.
const releaseSelf = pushBackHandler(() => { shut.push('self'); return true; });
const withSelf = index;
press({}, () => releaseSelf());
assert.equal(index, withSelf - 1, 'only the surface\'s own pop happened');
assert.equal(consumeBack(), true, 'the shell swallows that self pop');
assert.deepEqual(shut, ['upper'], 'the lower surface stays open');

press();
assert.equal(consumeBack(), true, 'the next Esc reaches the lower surface');
assert.deepEqual(shut, ['upper', 'lower'], 'the next Esc closes the lower surface');

console.log('history-back: claimed, unclaimed, self-pop and Esc cases passed');

// A page change waits for the step back of a surface that closed itself, or that step would undo it.
await backSettled();
pushBackHandler(() => true)();
let settled = false;
const waited = backSettled().then(() => { settled = true; });
await Promise.resolve();
assert.equal(settled, false, 'the step back has not landed yet');
assert.equal(consumeBack(), true, 'the step back lands');
await waited;
assert.equal(settled, true, 'the page change may go on');
