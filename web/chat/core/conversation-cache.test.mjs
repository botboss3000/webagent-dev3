import test from 'node:test';
import assert from 'node:assert/strict';
import { mergeDelta, settledCopy, readConversation, saveConversation, clearConversations, readActivity, saveActivity, forgetActivity } from './conversation-cache.js';

const message = (seq, text = 'm' + seq) => ({seq, id: 'id' + seq, text});

test('a delta keeps cached messages older than it and takes the rest from the server', () => {
  const cached = [1, 2, 3, 4, 5].map(seq => message(seq));
  const merged = mergeDelta(cached, {delta: true, messages: [message(4, 'changed'), message(5), message(6)]});
  assert.deepEqual(merged.map(m => m.seq), [1, 2, 3, 4, 5, 6]);
  assert.equal(merged.find(m => m.seq === 4).text, 'changed', 'recent messages take the server copy');
});

test('a full snapshot replaces the cache, and an empty delta keeps it', () => {
  const cached = [message(1), message(2)];
  assert.deepEqual(mergeDelta(cached, {delta: false, messages: [message(9)]}).map(m => m.seq), [9]);
  assert.deepEqual(mergeDelta(cached, {delta: true, messages: []}).map(m => m.seq), [1, 2]);
});

test('after an undo the cached messages from the cut go, even when nothing replaced them', () => {
  const cached = [1, 2, 3, 4, 5, 6].map(seq => message(seq));
  // Messages 4..6 were undone and a new message 4 was written since.
  const replaced = mergeDelta(cached, {delta: true, history_cut: 4, messages: [message(3), message(4, 'new')]});
  assert.deepEqual(replaced.map(m => m.seq), [1, 2, 3, 4]);
  assert.equal(replaced.find(m => m.seq === 4).text, 'new');
  // Undo of the newest messages with nothing new: the delta resends only the newest kept ones.
  const trimmed = mergeDelta(cached, {delta: true, history_cut: 5, messages: [message(3), message(4)]});
  assert.deepEqual(trimmed.map(m => m.seq), [1, 2, 3, 4]);
});

test('without IndexedDB the cache is a quiet no-op', async () => {
  assert.equal(globalThis.indexedDB, undefined);
  await saveConversation('u', 's', {history_revision: 0, last_seq: 1, messages: []});
  assert.equal(await readConversation('u', 's'), null);
  await saveActivity('u', 's', {cursor: 3, requested: ['q'], segments: [{id: 'g', first_seq: 1, last_seq: 3}]});
  assert.equal(await readActivity('u', 's'), null);
  await forgetActivity('u', 's');
  await clearConversations();
});

// Property check (as for the changed-runs cursor): a saved copy that starts as a tail read and
// grows by older pages below and cursor reads above always equals the same range of a fresh full
// read, whatever the order, while the server adds messages and rewrites its newest ones in place.
test('a partial saved copy plus cursor reads and older pages equals a fresh full read', () => {
  let seed = 7;
  const random = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
  for (let round = 0; round < 200; round++) {
    const chat = Array.from({ length: 1 + random(180) }, (_, i) => message(i + 1));
    const last = () => chat.at(-1).seq;
    // The tail read: the newest 50.
    let copy = chat.slice(-50), lastSeq = last();
    for (let step = 0; step < 12; step++) {
      const kind = random(3);
      if (kind === 0) {
        // An older page of up to 50 below the copy.
        const page = chat.filter((m) => m.seq < copy[0].seq).slice(-50);
        copy = [...page, ...copy];
      } else if (kind === 1) {
        // The server adds messages and rewrites some of its newest 50 in place, and the tab reads
        // before the next change (the stream announces each one). That is the cursor read's own
        // assumption, for whole and partial copies alike: only the newest 50 change in place.
        for (let k = random(5); k > 0; k--) chat.push(message(last() + 1));
        for (let k = random(3); k > 0; k--) { const at = chat.length - 1 - random(Math.min(50, chat.length)); chat[at] = message(chat[at].seq, 'edited ' + round + step); }
        copy = mergeDelta(copy, {delta: true, messages: chat.filter((m) => m.seq > lastSeq || m.seq > last() - 50)});
        lastSeq = last();
      } else {
        // A cursor read: everything after lastSeq plus the newest 50.
        const delta = {delta: true, messages: chat.filter((m) => m.seq > lastSeq || m.seq > last() - 50)};
        copy = mergeDelta(copy, delta);
        lastSeq = last();
      }
      // The copy is one unbroken run from its lowest seq.
      copy.forEach((m, i) => { if (i) assert.equal(m.seq, copy[i - 1].seq + 1); });
    }
    // Catch up and load every older page: the copy is now the whole chat.
    copy = mergeDelta(copy, {delta: true, messages: chat.filter((m) => m.seq > lastSeq || m.seq > last() - 50)});
    while (copy[0].seq > chat[0].seq) copy = [...chat.filter((m) => m.seq < copy[0].seq).slice(-50), ...copy];
    assert.deepEqual(copy, chat, 'round ' + round);
  }
});

test('the saved copy leaves out a newest live or kept message and ends its cursor before it', () => {
  const say = (seq, id, role = 'assistant') => ({seq, id, role});
  for (const id of ['live:r:1:0', 'working:r:1:kept:echo:0']) {
    const read = [say(1, 'user:q', 'user'), say(4, id), say(6, 'notice:r', 'notice')];
    assert.deepEqual(settledCopy(read, 6), {messages: [read[0]], last_seq: 3});
  }
  // Followed by anything but a notice it can never be deleted again, so it is kept.
  for (const read of [[say(1, 'live:r:1:0'), say(2, 'user:q', 'user')], [say(1, 'working:r:1:kept:echo:0'), say(2, 'assistant:p')],
    [say(1, 'working:r:1:0')], []]) assert.deepEqual(settledCopy(read, 9), {messages: read, last_seq: 9});
});

// End to end at the merge level: save, let the server delete the live row and add more rows than a
// cursor read resends, then merge that read into the saved copy.
test('a live row deleted after the save does not survive the next cursor read', () => {
  const row = (seq, id = 'id' + seq) => ({seq, id, role: 'assistant'});
  const opened = [...Array.from({length: 40}, (_, i) => row(i + 1)), row(41, 'live:r:1:0')];
  const saved = settledCopy(opened, 41);
  const delta = (chat, since) => ({delta: true, messages: chat.filter((m) => m.seq > since || m.seq > chat.at(-1).seq - 50)});
  // Replaced by the final reply, then 60 newer rows.
  const later = [...opened.slice(0, 40), row(42, 'assistant:r'), ...Array.from({length: 60}, (_, i) => row(43 + i))];
  assert.deepEqual(mergeDelta(saved.messages, delta(later, saved.last_seq)), later);
  // Frozen by a later message instead: the same cursor brings it back.
  const frozen = [...opened, ...Array.from({length: 60}, (_, i) => row(42 + i))];
  assert.deepEqual(mergeDelta(saved.messages, delta(frozen, saved.last_seq)), frozen);
});
