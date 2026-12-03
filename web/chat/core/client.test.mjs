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

/** A client whose session reads answer from `answers` in turn (the last one repeats). */
function scripted(answers) {
  const calls = [];
  let source = null;
  const request = async (path) => {
    if (path.endsWith('/visit') || path.endsWith('/administrator/notices')) return {};
    calls.push(path);
    return answers[Math.min(calls.length - 1, answers.length - 1)];
  };
  const createStream = () => (source = { addEventListener() {}, close() {} });
  const client = createChatClient({ request, note() {}, createStream, EventSourceClass: class {}, cacheUser: () => '' });
  return { client, calls, source: () => source };
}
const opened = { session: { history_revision: 3 }, messages: [{ id: 'm1', seq: 7 }], last_seq: 7,
  runs: [{ id: 'b', status: 'completed' }, { id: 'a', status: 'completed' }], runs_delta: false, run_cursor: 'i.5.p' };
const ids = (data) => data.runs.map((run) => run.id + ':' + run.status);

test('a poll sends the run cursor and rebuilds the whole run list from the changed runs', async () => {
  const { client, calls } = scripted([opened, { ...opened, runs: [{ id: 'a', status: 'running' }],
    runs_delta: true, run_window: ['a', 'b'], run_cursor: 'i.6.p' }, { ...opened, runs: [], runs_delta: true, run_window: ['a', 'b'], run_cursor: 'i.6.p' }]);
  try {
    await client.open('s1', () => {}, () => true);
    const first = await client.poll('s1');
    assert.equal(calls[1], '/sessions/s1?since=7&history_revision=3&runs_after=i.5.p');
    assert.deepEqual(ids(first), ['a:running', 'b:completed']);
    // An idle answer keeps every run, in window order.
    const second = await client.poll('s1');
    assert.equal(calls[2], '/sessions/s1?since=7&history_revision=3&runs_after=i.6.p');
    assert.deepEqual(ids(second), ['a:running', 'b:completed']);
  } finally { client.disconnect(); }
});

test('a window naming a run this tab never got reads every run once more', async () => {
  const full = { ...opened, runs: [{ id: 'c', status: 'queued' }, { id: 'b', status: 'completed' }], run_cursor: 'i.9.p' };
  const { client, calls } = scripted([opened, { ...opened, runs: [], runs_delta: true, run_window: ['c', 'b'], run_cursor: 'i.8.p' }, full]);
  try {
    await client.open('s1', () => {}, () => true);
    const data = await client.poll('s1');
    assert.deepEqual(calls.slice(1), ['/sessions/s1?since=7&history_revision=3&runs_after=i.5.p', '/sessions/s1?since=7&history_revision=3']);
    assert.deepEqual(ids(data), ['c:queued', 'b:completed']);
  } finally { client.disconnect(); }
});

test('an answer without a cursor, or a stream reconnect, starts the runs over', async () => {
  const { client, calls, source } = scripted([opened, { ...opened, runs_delta: undefined, run_cursor: undefined }, opened]);
  try {
    await client.open('s1', () => {}, () => true);
    await client.poll('s1');
    await client.poll('s1');
    assert.equal(calls[2], '/sessions/s1?since=7&history_revision=3');
    await client.poll('s1');
    assert.equal(calls[3], '/sessions/s1?since=7&history_revision=3&runs_after=i.5.p');
    // A reconnect (the second open of the stream) drops the cursor before its recovery read.
    source().onopen();
    source().onopen();
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(calls[4], '/sessions/s1?since=7&history_revision=3');
  } finally { client.disconnect(); }
});

test('opening another session never sends the previous session cursor', async () => {
  const { client, calls } = scripted([opened]);
  try {
    await client.open('s1', () => {}, () => true);
    await client.open('s2', () => {}, () => true);
    await client.poll('s2');
    // Its open reads every run; only the poll after it carries s2's own cursor.
    assert.deepEqual(calls.slice(1), ['/sessions/s2', '/sessions/s2?since=7&history_revision=3&runs_after=i.5.p']);
    // The stop path's full read hands on the whole list too.
    assert.deepEqual(ids(await client.snapshot('s2')), ['b:completed', 'a:completed']);
  } finally { client.disconnect(); }
});
