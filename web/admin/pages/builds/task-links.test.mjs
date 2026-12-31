import test from 'node:test';
import assert from 'node:assert/strict';
import {taskParts, taskOwners, sessionOf, provenance, membersOf} from './task-links.js';

const owners = new Map([['broker-ability-files', {name: 'Roadmap: skill validation', href: ''}], ['task-b', {name: 'Chat B', href: '/app?session_id=b'}], ['task-c', {name: '', href: ''}],
  ['docs', {name: 'Docs chat', href: ''}], ['task-b2', {name: 'Chat B', href: ''}]]);
// [ID] for a task link, {name} for its session.
const said = (text, ...more) => taskParts(text, owners, ...more).map(part => typeof part === 'string' ? part : part.session ? '{' + part.session + '}' : '[' + part.task + ']').join('');

test('a task ID in the broker’s words is a link with its session in brackets', () => {
  assert.equal(said('Waits for broker install pending (task broker-ability-files): new releases wait so the install finds a gap.'),
    'Waits for broker install pending, task [broker-ability-files] ({Roadmap: skill validation}): new releases wait so the install finds a gap.');
  assert.equal(said('waits for the release of task task-b, whose broker install is live'), 'waits for the release of task [task-b] ({Chat B}), whose broker install is live');
  assert.equal(said('Cause: stale · Fix: task-c (abcdef01)'), 'Cause: stale · Fix: [task-c] (abcdef01)');
  assert.equal(said('task-b'), '[task-b] ({Chat B})');
});
test('a session the text names already is linked in place, not repeated', () => {
  assert.equal(said('behind task-b (session “Chat B”).'), 'behind [task-b] (session “{Chat B}”).');
  assert.equal(said('waits for build 4cd57878 (task task-b, session Chat B, running since 08:18)'), 'waits for build 4cd57878 (task [task-b], session {Chat B}, running since 08:18)');
  assert.equal(said('On task-b from task-b2 · broker (Chat B)'), 'On [task-b] ({Chat B}) from [task-b2] · broker ({Chat B})');
});
test('ordinary words, file paths and parts of longer IDs stay text', () => {
  assert.equal(said('Read the docs in docs/task-b/x.md and task-b-old, on task'), 'Read the docs in docs/task-b/x.md and task-b-old, on task');
  assert.equal(said('Task: docs · Retained'), 'Task: [docs] ({Docs chat}) · Retained');
  assert.equal(said('26 min'), '26 min');
});
test('an ID the page has not read about is a link where the text calls it a task', () => {
  assert.equal(said('Automatic: open task precheck-end-and-swap also changes build-service/README.md.'), 'Automatic: open task [precheck-end-and-swap] also changes build-service/README.md.');
});
test('quoted text gets links and no added words', () => {
  assert.equal(said('install (task task-b)', () => true), 'install (task [task-b])');
});
test('sessions: an app chat opens here, an operator’s on claude.ai when its task says where', () => {
  assert.deepEqual(sessionOf({session_id: 's 1', session_name: 'App chat'}), {name: 'App chat', href: '/app?session_id=s%201', id: 's 1', harness: 'This app'});
  assert.deepEqual(sessionOf({origin: 't480/claude-code', summary: 'X [origin=claude-code; session=Mine; session_id=u-1]'}), {name: 'Mine', href: '', id: 'u-1', harness: 'Claude Code'});
  assert.deepEqual(sessionOf({origin: 't480/claude-code', summary: 'X [origin=claude-code; session=Mine; session_id=u-1; chat=session_01Ab]'}), {name: 'Mine', href: 'https://claude.ai/code/session_01Ab', id: 'u-1', harness: 'Claude Code'});
  // A check's own summary says nothing: the broker sends its task's part as `provenance`, which may also stand first in a summary.
  assert.deepEqual(sessionOf({origin: 't480', session_name: 'Mine', summary: 'Isolated check', provenance: '[origin=codex; session=Mine; session_id=u-2]'}), {name: 'Mine', href: '', id: 'u-2', harness: 'Codex'});
  assert.deepEqual([provenance('[origin=codex; session=Mine] a fix').text, provenance('a fix [origin=codex; session=Mine]').text], ['a fix', 'a fix']);
  assert.deepEqual(sessionOf({origin: 't480', session_name: 'Mine'}), {name: 'Mine', href: '', id: '', harness: 'Outside the app'});
  assert.equal(sessionOf({summary: 'X [origin=claude-code; session=Mine; chat=session_1/../evil]'}).href, '');
  // What the session said of itself comes first; "" says it has no address.
  const told = {computer: 'T480', harness: 'claude-code', name: 'Mine', id: 'u-9', link: 'https://claude.ai/code/session_7'};
  assert.deepEqual(sessionOf({origin: 't480/claude-code', session_name: 'Mine', summary: 'X [origin=claude-code; session=Mine; session_id=u-1]', session_details: told}), {name: 'Mine', href: 'https://claude.ai/code/session_7', id: 'u-9', harness: 'T480: Claude Code'});
  for (const link of ['', 'javascript:alert(1)', 'https://user@evil.test/x', 'http://claude.ai/code/session_7']) assert.equal(sessionOf({origin: 't480', session_name: 'Mine', session_details: {...told, link}}).href, '');
  assert.deepEqual(membersOf({session_members: [{task_id: 'a-1', origin: 't480', session_name: 'Mine', session_details: told}, {job_id: '12345678-x', session_name: 'App chat', session_id: 's1'}]}).map(({task, session}) => [task, session.name, session.href]),
    [['a-1', 'Mine', 'https://claude.ai/code/session_7'], ['12345678', 'App chat', '/app?session_id=s1']]);
  assert.deepEqual(membersOf({}), []);
  // Details added later serve a build whose summary says nothing, also as the light row of an older release.
  assert.deepEqual(sessionOf({job_id: 'j', origin: 't480', summary: 'a fix', session_name: 'Mine', session_id: null, session_details: told}), {name: 'Mine', href: 'https://claude.ai/code/session_7', id: 'u-9', harness: 'T480: Claude Code'});
});
test('owners come from every part of the answer, and one session’s address serves its other tasks', () => {
  const found = taskOwners({jobs: [{task_id: 'a-1', session_name: 'One', session_id: 's1'}, null], scheduler: {tasks: [{label: 'a-2', session: 'One'}, {label: 'a-3', session: 'Two'}]},
    archived_tasks: [{task: 'a-4', restored_as: 'a-5', summary: ''}], steward: {open: [{task: 'a-6', task_session: 'Six', fix_task: 'a-7'}]}, board: {notes: [{from_task: 'a-8', to_task: 'a-9', session: 'Eight'}]}},
  [{task: {jobs: [{snapshot: {queue: {blocker: {task_id: 'b-1', session: 'B'}}, detail: {totals: {resource_wait: {behind_task: 'b-2'}}}}}]}}]);
  assert.deepEqual([...found.keys()].sort(), ['a-1', 'a-2', 'a-3', 'a-4', 'a-5', 'a-6', 'a-7', 'a-8', 'a-9', 'b-1', 'b-2']);
  assert.deepEqual([found.get('a-2'), found.get('a-3'), found.get('a-9')], [{name: 'One', href: '/app?session_id=s1', id: 's1', harness: 'This app'}, {name: 'Two', href: '', id: '', harness: ''}, {name: '', href: '', id: '', harness: ''}]);
  assert.deepEqual([...taskOwners({}).keys()], []);
});
