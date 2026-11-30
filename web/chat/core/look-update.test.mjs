import assert from 'node:assert/strict';
import {lookAction} from './look-update.js';

const at = (over = {}) => lookAction({version: 'bbb', painted: 'aaa', liveUpdate: {enabled: true, jitter_ms: 5000}, ...over});

// The version already painted (including a duplicate frame) does nothing.
assert.equal(at({version: 'aaa'}).action, 'ignore');
assert.equal(at({version: ''}).action, 'ignore');
// Pushes off, even with a newer version.
assert.equal(at({liveUpdate: {enabled: false, jitter_ms: 5000}}).action, 'ignore');
// One repaint at a time.
assert.equal(at({waiting: true}).action, 'busy');
// Hidden tab and a typed draft wait for the focus check instead.
assert.equal(at({hidden: true}).action, 'defer');
assert.equal(at({draft: true}).action, 'defer');
// A newer version repaints after a bounded jitter.
assert.deepEqual(at({}), {action: 'wait', jitter_ms: 5000});
assert.deepEqual(at({liveUpdate: {enabled: true, jitter_ms: 0}}), {action: 'wait', jitter_ms: 0});
assert.deepEqual(at({liveUpdate: {enabled: true, jitter_ms: 90000}}), {action: 'wait', jitter_ms: 30000});
// An absent setting falls back to five seconds, not to an immediate storm.
assert.deepEqual(at({liveUpdate: null}), {action: 'wait', jitter_ms: 5000});
console.log('look-update: ok');
