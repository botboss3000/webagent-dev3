import test from 'node:test';
import assert from 'node:assert/strict';
import { knownFrom, whatsNew } from './closed-chat.js';

const base = { staff: 0, help: 'h1', wrote: 4 };
const answer = (news = {}, session = {}, rest = {}) => ({ session: { flag: 'complete', flag_set_at: 10, notification: 'All done', ...session }, others: true, working: false, news: { open: true, help: 'h1', staff: 0, wrote: null, ...news }, ...rest });
const line = (seen, data, live = false) => whatsNew(seen, data, live).show;

test('each kind of news has its own general line, the newest thing said first', () => {
  assert.equal(line(base, answer()), null, 'the first answer only shows what differs from the open chat');
  assert.deepEqual(line(base, answer({ staff: 1 })), { flag: 'news', note: 'Someone from the team joined' });
  assert.equal(line(base, answer({ staff: 1, wrote: { seq: 5, staff: true } })).note, 'Someone from the team replied');
  assert.equal(line(base, answer({ wrote: { seq: 5, staff: false } })).note, 'New message from someone in the chat');
  assert.equal(line(base, answer({ help: null })).note, 'The request for a person has ended');
  assert.equal(line(base, answer({ help: 'h2' })), null, 'asked again');
  assert.equal(line({ ...base, staff: 1 }, answer({ wrote: { seq: 4, staff: true } })), null, 'seen already');
  assert.equal(line(null, answer({ staff: 1, wrote: { seq: 5, staff: true } })), null, 'nothing to compare with');
});

test('a run that ends shows once, and not while it is going', () => {
  const going = whatsNew(base, answer({}, { flag: 'running', flag_set_at: 11 }, { working: true }), true);
  assert.equal(going.show, null);
  const done = whatsNew(going.seen, answer({}, { flag_set_at: 11 }), true);
  assert.deepEqual(done.show, { flag: 'complete', note: 'The agent answered in the chat' }, 'in the same second too');
  assert.equal(line(done.seen, answer({}, { flag_set_at: 11 })), null);
  assert.deepEqual(line(done.seen, answer({}, { flag: 'error', flag_set_at: 12 })), { flag: 'error', note: '' });
  const waits = whatsNew(base, answer({}, {}, { working: true }), true);
  assert.equal(waits.show, null, 'while the agent waits for an approval the row still has the flag before it');
  assert.deepEqual(line(waits.seen, answer({}, { flag: 'stopped', flag_set_at: 12 }), true), { flag: 'stopped', note: '' });
  assert.equal(line(null, answer(), true).flag, 'complete', 'ended before the first answer');
  assert.equal(line(null, answer({}, {}, { others: false }), true).note, 'All done', 'their own chat keeps the note');
  assert.equal(line(null, answer({}, { flag: null }), true), null);
});

test('what the open chat knew decides whether to watch', () => {
  const sharing = (over = {}) => ({ help: { status: 'none' }, people: { last_seq: 2 }, participants: [{ you: true, role: 'owner' }], ...over });
  assert.equal(knownFrom(null), null);
  assert.equal(knownFrom(sharing()).open, false);
  assert.equal(knownFrom(sharing({ help: { id: 'h', status: 'closed' } })).open, false);
  assert.deepEqual(knownFrom(sharing({ help: { id: 'h', status: 'taken' }, participants: [{ you: true }, { role: 'staff' }, { role: 'joined' }] })), { open: true, seen: { staff: 1, help: 'h', wrote: 2 } });
});
