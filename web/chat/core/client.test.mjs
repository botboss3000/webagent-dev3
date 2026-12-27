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
    assert.deepEqual(calls, ['/sessions/s1?since=7&history_revision=3&tail=1']);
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
      assert.deepEqual(calls, ['/sessions/s1?tail=1'], JSON.stringify(answer));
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
    assert.deepEqual(calls, ['/sessions/s2?tail=1', '/sessions/s1?tail=1']);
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
    assert.equal(calls[1], '/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.5.p');
    assert.deepEqual(ids(first), ['a:running', 'b:completed']);
    // An idle answer keeps every run, in window order.
    const second = await client.poll('s1');
    assert.equal(calls[2], '/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.6.p');
    assert.deepEqual(ids(second), ['a:running', 'b:completed']);
  } finally { client.disconnect(); }
});

test('a window naming a run this tab never got reads every run once more', async () => {
  const full = { ...opened, runs: [{ id: 'c', status: 'queued' }, { id: 'b', status: 'completed' }], run_cursor: 'i.9.p' };
  const { client, calls } = scripted([opened, { ...opened, runs: [], runs_delta: true, run_window: ['c', 'b'], run_cursor: 'i.8.p' }, full]);
  try {
    await client.open('s1', () => {}, () => true);
    const data = await client.poll('s1');
    assert.deepEqual(calls.slice(1), ['/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.5.p', '/sessions/s1?since=7&history_revision=3&tail=1']);
    assert.deepEqual(ids(data), ['c:queued', 'b:completed']);
  } finally { client.disconnect(); }
});

test('an answer without a cursor, or a stream reconnect, starts the runs over', async () => {
  const { client, calls, source } = scripted([opened, { ...opened, runs_delta: undefined, run_cursor: undefined }, opened]);
  try {
    await client.open('s1', () => {}, () => true);
    await client.poll('s1');
    await client.poll('s1');
    assert.equal(calls[2], '/sessions/s1?since=7&history_revision=3&tail=1');
    await client.poll('s1');
    assert.equal(calls[3], '/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.5.p');
    // A reconnect (the second open of the stream) drops the cursor before its recovery read.
    source().onopen();
    source().onopen();
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(calls[4], '/sessions/s1?since=7&history_revision=3&tail=1');
  } finally { client.disconnect(); }
});

test('opening another session never sends the previous session cursor', async () => {
  const { client, calls } = scripted([opened]);
  try {
    await client.open('s1', () => {}, () => true);
    await client.open('s2', () => {}, () => true);
    await client.poll('s2');
    // Its open reads every run; only the poll after it carries s2's own cursor.
    assert.deepEqual(calls.slice(1), ['/sessions/s2?tail=1', '/sessions/s2?since=7&history_revision=3&tail=1&runs_after=i.5.p']);
    // The stop path's full read hands on the whole list too.
    assert.deepEqual(ids(await client.snapshot('s2')), ['b:completed', 'a:completed']);
  } finally { client.disconnect(); }
});

/** A client over an in-memory chat of `count` messages, answering the server's tail, delta and older-page reads. */
function chatServer(count, revision = 3) {
  const chat = Array.from({ length: count }, (_, i) => ({ id: 'm' + (i + 1), seq: i + 1 }));
  const box = { revision };
  const calls = [];
  const request = async (path) => {
    if (path.endsWith('/visit') || path.endsWith('/administrator/notices')) return {};
    calls.push(path);
    const query = new URLSearchParams(path.split('?')[1] || '');
    const first = chat.length ? chat[0].seq : 0, last = chat.length ? chat.at(-1).seq : 0;
    if (query.has('before')) {
      if (Number(query.get('history_revision')) !== box.revision) throw Object.assign(new Error('History changed'), { status: 409 });
      const limit = Math.min(50, Math.max(1, Number(query.get('limit') || 50)));
      return { messages: chat.filter((m) => m.seq < Number(query.get('before'))).slice(-limit), first_seq: first, history_revision: box.revision };
    }
    const delta = query.has('since') && Number(query.get('history_revision')) === box.revision;
    const messages = delta ? chat.filter((m) => m.seq > Number(query.get('since')) || m.seq > last - 50) : query.get('tail') === '1' ? chat.slice(-50) : chat;
    return { session: { history_revision: box.revision }, messages, last_seq: last, runs: [], delta, ...(query.get('tail') === '1' ? { first_seq: first } : {}) };
  };
  const client = createChatClient({ request, note() {}, createStream: () => ({ addEventListener() {}, close() {} }), EventSourceClass: class {}, cacheUser: () => '' });
  return { client, calls, chat, box };
}

test('a cold open reads only the tail, and older pages walk down to the first message', async () => {
  const { client, calls } = chatServer(120);
  try {
    let drawn = null;
    await client.open('s1', (data) => { drawn = data; }, () => true);
    assert.equal(calls[0], '/sessions/s1?tail=1');
    assert.deepEqual([drawn.messages[0].seq, drawn.messages.length], [71, 50]);
    assert.equal(client.hasOlder('s1'), true);
    const pages = [];
    while (client.hasOlder('s1')) pages.push(await client.older('s1'));
    assert.deepEqual(calls.slice(1), ['/sessions/s1?before=71&history_revision=3', '/sessions/s1?before=21&history_revision=3']);
    // Together with the tail: every message once, in order.
    assert.deepEqual([...pages.reverse().flat(), ...drawn.messages].map((m) => m.seq), Array.from({ length: 120 }, (_, i) => i + 1));
    assert.deepEqual(await client.older('s1'), []);
    assert.equal(calls.length, 3, 'nothing older: no request');
  } finally { client.disconnect(); }
});

test('a chat shorter than the tail behaves as a whole chat', async () => {
  const { client, calls } = chatServer(12);
  try {
    await client.open('s1', () => {}, () => true);
    assert.equal(client.hasOlder('s1'), false);
    assert.deepEqual(await client.older('s1'), []);
    assert.deepEqual(calls, ['/sessions/s1?tail=1']);
  } finally { client.disconnect(); }
});

test('an older page of a rewritten history is refused and the chat recovers', async () => {
  const { client, calls, box } = chatServer(80);
  const changed = [];
  try {
    await client.open('s1', () => {}, () => true, (summary) => changed.push(summary));
    box.revision = 4;
    await assert.rejects(client.older('s1'), (error) => error.status === 409);
    await new Promise((resolve) => setTimeout(resolve, 0));
    // recover() read the chat again and reported the newer history; nothing was merged.
    assert.ok(calls.at(-1).startsWith('/sessions/s1?since=80&history_revision=3'), calls.at(-1));
    assert.equal(changed.at(-1)?.history_revision, 4);
    assert.equal(client.hasOlder('s1'), true, 'the loaded part is unchanged');
  } finally { client.disconnect(); }
});

test('Refresh message reads one message by seq, and undo uses the stream last seq', async () => {
  const { client, calls } = chatServer(90);
  try {
    await client.open('s1', () => {}, () => true);
    const one = await client.message('s1', 12);
    assert.deepEqual(one, { id: 'm12', seq: 12 });
    assert.equal(calls.at(-1), '/sessions/s1?before=13&history_revision=3&limit=1');
    assert.equal(client.lastSeq('s1'), 90);
    assert.equal(client.lastSeq('s2'), 0);
  } finally { client.disconnect(); }
});

test('resuming a paused chat catches up from its last message without redrawing or a visit', async () => {
  const calls = [], streams = [], rendered = [], published = [];
  const request = async (path) => {
    calls.push(path);
    if (path.endsWith('/visit') || path.endsWith('/administrator/notices')) return {};
    if (path.includes('since=7')) return { session: { history_revision: 3 }, messages: [{ id: 'm8', seq: 8 }], last_seq: 8, runs: [] };
    return { session: { history_revision: 3 }, messages: [{ id: 'm1', seq: 7 }], last_seq: 7, runs: [] };
  };
  const createStream = (url) => { streams.push(url); return { addEventListener() {}, close() {} }; };
  const client = createChatClient({ request, note() {}, createStream, EventSourceClass: class {}, cacheUser: () => '' });
  try {
    await client.open('s1', (data) => rendered.push(data), (item) => { published.push(item.id); return true; });
    assert.equal(client.resumeIdle(), false, 'nothing is paused yet');
    client.pauseIdle();
    assert.equal(client.lastSeq('s1'), 0, 'a paused chat holds no open connection');
    calls.length = 0;
    assert.equal(client.resumeIdle(), true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.deepEqual(calls.filter((path) => path.startsWith('/sessions/s1?')), ['/sessions/s1?since=7&history_revision=3&tail=1']);
    assert.equal(calls.some((path) => path.endsWith('/visit')), false, 'resuming is not a visit');
    assert.equal(streams.at(-1), '/api/v3/sessions/s1/events?after=7');
    assert.equal(rendered.length, 1, 'the transcript was drawn once, on open');
    assert.deepEqual(published, ['m8']);
    assert.equal(client.lastSeq('s1'), 8);
    client.disconnect();
    assert.equal(client.resumeIdle(), false, 'a closed chat is opened, not resumed');
  } finally { client.disconnect(); }
});

test('a stream the browser closed for good is opened again after the last delivered message', async () => {
  const streams = [], timers = [];
  const request = async (path) => (path.endsWith('/visit') || path.endsWith('/administrator/notices')) ? {}
    : { session: { history_revision: 0 }, messages: [{ id: 'm1', seq: 7 }], last_seq: 7, runs: [] };
  const createStream = (url) => { const stream = { url, readyState: 0, addEventListener() {}, close() {} }; streams.push(stream); return stream; };
  const client = createChatClient({ request, note() {}, createStream, EventSourceClass: class {}, cacheUser: () => '',
    setTimeoutFn: (fn, ms) => { timers.push({ fn, ms }); return timers.length; }, clearTimeoutFn() {} });
  try {
    await client.open('s1', () => {}, () => true);
    streams[0].onerror();
    assert.equal(timers.length, 0, 'an error the browser retries itself schedules nothing');
    streams[0].readyState = 2;
    streams[0].onerror();
    streams[0].onerror();
    assert.equal(timers.length, 1, 'one reopen at a time');
    timers[0].fn();
    assert.equal(streams.length, 2);
    assert.match(streams[1].url, /\/sessions\/s1\/events\?after=7$/);
  } finally { client.disconnect(); }
});

const withNotice = { ...opened, messages: [{ id: 'notice:r', seq: 6 }, { id: 'm1', seq: 7 }] };

test('a poll names the held notice cards; one named removed is forgotten and delivered again later', async () => {
  const delivered = [];
  const { client, calls } = scripted([withNotice, { ...withNotice, messages: [{ id: 'm1', seq: 7 }], removed_notices: ['notice:r', 'notice:x'] },
    { ...withNotice, messages: [{ id: 'm1', seq: 7 }, { id: 'notice:r', seq: 8 }], last_seq: 8 }]);
  try {
    await client.open('s1', () => {}, (item) => { delivered.push(item.id); return true; });
    const data = await client.poll('s1');
    assert.equal(calls[1], '/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.5.p&notices=notice%3Ar');
    // Only held ids are passed on; an id the answer names but this tab never held is still a notice id.
    assert.deepEqual(data.removed_notices, ['notice:r', 'notice:x']);
    // Forgotten: the next read names nothing, and the same id written again is delivered.
    await client.poll('s1');
    assert.equal(calls[2], '/sessions/s1?since=7&history_revision=3&tail=1&runs_after=i.5.p');
    client.pauseIdle(); client.resumeIdle();
    for (let i = 0; i < 5; i++) await new Promise((done) => setTimeout(done, 0));
    assert.deepEqual(delivered, ['notice:r']);
  } finally { client.disconnect(); }
});

test('an answer that names a notice it also sends does not remove it', async () => {
  const { client } = scripted([withNotice, { ...withNotice, removed_notices: ['notice:r'] }]);
  try {
    await client.open('s1', () => {}, () => true);
    assert.deepEqual((await client.poll('s1')).removed_notices, []);
  } finally { client.disconnect(); }
});

test('only the newest 50 held notice cards are named', async () => {
  const many = Array.from({ length: 60 }, (_, i) => ({ id: 'notice:n' + i, seq: i + 1 }));
  const { client, calls } = scripted([{ ...opened, messages: many, last_seq: 60 }]);
  try {
    await client.open('s1', () => {}, () => true);
    await client.poll('s1');
    const named = decodeURIComponent(calls[1].split('&notices=')[1]).split(',');
    assert.deepEqual(named, many.slice(10).map((m) => m.id));
  } finally { client.disconnect(); }
});

test('a waiting review is read again until its verdict, which redraws only that message', async () => {
  const row = (status) => ({ ...opened, messages: [{ id: 'm1', seq: 7, admission: { status, error: null } }, { id: 'm2', seq: 8 }], last_seq: 8 });
  const timers = [], drawn = [];
  const answers = [row('pending_review'), row('pending_review'), row('unacceptable')];
  let reads = 0;
  const request = async (path) => path.includes('?') ? answers[Math.min(reads++, 2)] : {};
  const client = createChatClient({ request, note() {}, createStream: () => ({ addEventListener() {}, close() {} }), EventSourceClass: class {}, cacheUser: () => '',
    setTimeoutFn: (run, ms) => timers.push({ run, ms }), clearTimeoutFn() {} });
  const step = async () => { timers.shift().run(); for (let i = 0; i < 20; i += 1) await new Promise(setImmediate); };
  try {
    await client.open('s1', () => {}, (item) => { drawn.push(item.id + ':' + item.admission?.status); });
    assert.deepEqual(timers.map((timer) => timer.ms), [2000]);
    await step();
    assert.deepEqual([drawn, timers.length], [[], 1], 'an unchanged status draws nothing and is read again');
    await step();
    assert.deepEqual([drawn, timers.length], [['m1:unacceptable'], 0], 'the verdict is drawn once and the reads stop');
  } finally { client.disconnect(); }
});

test('a session update passes on what changed about the people in the chat', async () => {
  const heard = {}, updates = [];
  const client = createChatClient({ request: async (path) => path.endsWith('/visit') ? {} : opened, note() {}, EventSourceClass: class {}, cacheUser: () => '',
    createStream: () => ({ addEventListener(name, fn) { heard[name] = fn; }, close() {} }) });
  try {
    await client.open('s1', () => {}, () => true, (session, people) => updates.push(people));
    heard.session_updated({ data: JSON.stringify({ session: { history_revision: 3 }, people: { revision: 4, last_seq: 9 } }) });
    assert.deepEqual(updates, [{ revision: 4, last_seq: 9 }]);
  } finally { client.disconnect(); }
});
