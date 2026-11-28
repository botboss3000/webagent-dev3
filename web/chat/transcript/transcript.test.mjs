import test from 'node:test';
import assert from 'node:assert/strict';
import { nearDuplicate } from './live-slot.js';
import { answeredRuns, createAnswerFilter } from './answers.js';
import { createHistorySync } from './history-sync.js';

test('near duplicates need the configured share of distinct words, and 0 turns the check off', () => {
  assert.equal(nearDuplicate('the build passed today', 'The build passed today!', 0.9), true);
  assert.equal(nearDuplicate('the build passed today', 'something else entirely', 0.9), false);
  assert.equal(nearDuplicate('same words', 'same words', 0), false);
});

test('answered panels name the runs whose user message is left out', () => {
  const runs = answeredRuns([{ component: { lifecycle: { message_run_id: 'run-1' } } }, { component: {} }, null]);
  assert.deepEqual([...runs], ['run-1']);
  const filter = createAnswerFilter();
  assert.equal(filter.set(runs), true);
  assert.equal(filter.set(new Set(runs)), false);
  assert.equal(filter.hides({ role: 'user', run_id: 'run-1' }), true);
  assert.equal(filter.hides({ role: 'assistant', run_id: 'run-1' }), false);
  assert.equal(filter.hides({ role: 'user', run_id: 'run-2' }), false);
});

test('a higher history revision reopens the session once, and a snapshot of another history does not match', async () => {
  let reopened = 0;
  let release;
  const sync = createHistorySync({ reopen: () => { reopened++; return new Promise((resolve) => { release = resolve; }); } });
  sync.adopt({ session: { history_revision: 2 } });
  assert.equal(sync.matches({ session: { history_revision: 2 } }), true);
  assert.equal(sync.matches({ session: { history_revision: 3 } }), false);
  sync.changed({ history_revision: 2 });
  assert.equal(reopened, 0);
  sync.changed({ history_revision: 3 });
  sync.changed({ history_revision: 4 });
  assert.equal(reopened, 1);
  release();
  await new Promise((resolve) => setImmediate(resolve));
  sync.destroy();
  sync.changed({ history_revision: 9 });
  assert.equal(reopened, 1);
});
