import test from 'node:test';
import assert from 'node:assert/strict';
import { createChatClient } from './client.js';

// The connection indicator and activity announcements look for these; nothing is drawn here.
globalThis.document ??= { getElementById: () => null, dispatchEvent() {} };

/** A client whose session read answers `answer` (default: `history_revision` 3 up to message seq 7). */
function harness(answer = { session: { history_revision: 3 }, messages: [{ id: 'm1', seq: 7 }], last_seq: 7, runs: [] }) {
  const calls = [];
  const request = async (path) => {
    calls.push(path);
    if (path.endsWith('/visit') || path.endsWith('/administrator/notices')) return {};
    return answer;
  };
  const source = { addEventListener() {}, close() {} };
  const client = createChatClient({ request, note() {}, createStream: () => source, EventSourceClass: class {}, cacheUser: () => '' });
  return { client, calls };
}

test('the run-progress poll reads only what changed since the open transcript', async () => {
  const { client, calls } = harness();
  try {
    await client.open('s1', () => {}, () => true);
    calls.length = 0;
    await client.poll('s1');
    assert.deepEqual(calls, ['/sessions/s1?since=7&history_revision=3']);
  } finally { client.disconnect(); }
});

test('an empty chat, or one whose answer carries no cursor, polls the full snapshot', async () => {
  for (const answer of [
    { session: { history_revision: 0 }, messages: [], last_seq: 0, runs: [] },
    { session: {}, messages: [], runs: [] },
    { session: { history_revision: null }, messages: [], last_seq: null, runs: [] },
  ]) {
    const { client, calls } = harness(answer);
    try {
      await client.open('s1', () => {}, () => true);
      calls.length = 0;
      await client.poll('s1');
      assert.deepEqual(calls, ['/sessions/s1'], JSON.stringify(answer));
    } finally { client.disconnect(); }
  }
});

test('a poll for another session, or after the chat closed, reads the full snapshot', async () => {
  const { client, calls } = harness();
  try {
    await client.open('s1', () => {}, () => true);
    calls.length = 0;
    await client.poll('s2');
    client.disconnect();
    await client.poll('s1');
    assert.deepEqual(calls, ['/sessions/s2', '/sessions/s1']);
  } finally { client.disconnect(); }
});
