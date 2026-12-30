import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {provenance} from './task-links.js';
import {restState, installState, updateOpen, heldBy, kindOf, plannedKind, fileGroups, filesLine, goesLive, lateAudit, ICONS} from './release-state.js';
import {laneRows} from './lanes.js';

const NOW = 1798043549, clock = at => 'T' + (at - NOW);
const check = (kind, status = 'completed', more = {}) => ({job_id: kind + '-job', task_id: 'fix', operation: 'check', check_task: kind, status, created_at: NOW - 900, finished_at: NOW - 600, ...more});
const release = (status = 'completed', more = {}) => ({job_id: 'rel', task_id: 'fix', operation: 'build_deploy', status, created_at: NOW - 500, finished_at: NOW - 100, ...more});
const task = more => ({label: 'fix', state: 'owned', created: NOW - 5000, last_activity_at: NOW - 600, scopes: [], ...more});
const of = options => { const state = restState({clock, ...options}); return [state.tone, state.word, state.text, state.lane]; };

// The case of issue #539 as the broker and the host helper answered it on 12-23 at 11:32: the check had passed, the page said
// "ready to release" in green, and the install held every new build.
const TASK = 'issue-fix-12-pending-record';
const install = more => ({id: '8d7c2a26', action: 'broker_install', state: 'running', args: {task_id: TASK, tree_hash: '99'}, created_at: 1798042520.9, decided_at: 1798042521, finished_at: null,
  install_wait: {at: 1798043491.2, gap: false, phase: 'draining', since: 1798042579.3}, ...more});
const HELD = 'waits for the maintenance drain of the broker install of task ' + TASK + ' (session Issue fix 12: stale tasks) since 11:31; it starts when that install finishes';
const jobs = [{job_id: 'be7c286c', operation: 'check', check_task: 'combined', status: 'running', task_id: 'g1-git-tool'},
  {job_id: '38b6c88b', operation: 'build_deploy', status: 'queued', task_id: 'acct-hardening', waiting_reason: HELD},
  {job_id: '90891079', operation: 'check', check_task: 'combined', status: 'queued', task_id: 'local-time-welcome', waiting_reason: 'held by the broker install of task ' + TASK + ': starts by itself once the install ends'}];

test('a task whose broker update waits says so, names what it waits for and what it holds, in the Broker lane', () => {
  const state = restState({task: task({label: TASK}), jobs: [check('python_test')], installs: [install()], all: jobs, clock});
  assert.deepEqual([state.tone, state.word, state.title, state.lane], ['warning', 'broker update waits', 'Broker update waits', 'broker']);
  assert.match(state.text, /^Waits for 1 running check to end: g1-git-tool\. Holds 1 release since T-969/);
  // Before the drain the helper names the jobs itself, and jobs that ended since do not count.
  const gap = install({install_wait: {phase: 'gap', waiting_on: ['be7c286c.json', 'gone.json'], since: NOW - 60}});
  assert.match(installState(gap, {jobs, clock}).text, /1 running check to end: g1-git-tool\./);
  assert.deepEqual([installState(gap, {jobs: [], clock}).tone, installState(gap, {jobs: [], clock}).title], ['running', 'Broker update going in']);
});

test('a broker update is told from request to commit', () => {
  const words = (more, options = {}) => restState({task: task({label: TASK}), jobs: [check('python_test')], installs: [install({install_wait: null, ...more})], clock, ...options});
  assert.deepEqual([words({state: 'pending'}).word, words({state: 'pending'}).lane], ['needs approval', 'host']);
  const behind = restState({task: task({label: TASK}), jobs: [], installs: [install({state: 'approved', waiting_for: 'other'}), {id: 'other', action: 'broker_install', state: 'running', args: {task_id: 'first-task'}, created_at: 1}], clock});
  assert.match(behind.text, /the broker update of task first-task/);
  assert.deepEqual([words({}).tone, words({}).word], ['running', 'broker update starting']);
  const done = words({state: 'done', finished_at: NOW - 30});
  assert.deepEqual([done.tone, done.word, done.lane], ['ready', 'live, not committed', 'broker']);
  assert.equal(words({state: 'done', finished_at: NOW - 30, reverted_by: 'x'}).tone, 'danger');
  // Its own release failed: the new broker still runs and the task keeps its lane.
  const tried = words({state: 'done', finished_at: NOW - 300, created_at: NOW - 600}, {jobs: [release('failed', {operation: 'host_service_deploy', reason: 'boom'})]});
  assert.deepEqual([tried.tone, tried.word, tried.lane], ['danger', 'live, not committed', 'broker']);
  assert.match(tried.text, /The new broker runs since T-300\. Its own release, which commits it, failed at T-100: boom\./);
  const own = release('completed', {operation: 'host_service_deploy'}), went = install({state: 'done', created_at: NOW - 600});
  assert.deepEqual([updateOpen(went), updateOpen(went, [release('failed')]), updateOpen(went, [own]), updateOpen(undefined)], [true, true, false, false]);
  assert.equal(words({state: 'done', created_at: NOW - 600}, {jobs: [check('fmt', 'completed', {finished_at: NOW - 20}), own], closeout: {commit: 'abc'}}).word, 'ready to install');
  // The helper's list is cut before this task's check: an update may be missing from it.
  assert.match(restState({task: task(), planned: 'Broker update', jobs: [check('python_test')], installsFrom: NOW - 100, clock}).text, /older broker update would not show/);
  assert.match(restState({task: task(), planned: 'Broker update', jobs: [check('python_test')], heard: NOW - 9, clock}).text, /last answered at T-9, so a newer broker update would not show/);
  const failed = words({state: 'failed', finished_at: NOW - 30, error: 'trace\nthe trial broker did not start'});
  assert.deepEqual([failed.tone, failed.lane], ['danger', undefined]);
  assert.match(failed.text, /the trial broker did not start\. The change is not live\.$/);
  // A check after the failure counts again; a cancelled request leaves the task as it was.
  assert.equal(words({state: 'failed', finished_at: NOW - 700}).word, 'ready to install');
  assert.equal(words({state: 'cancelled', finished_at: NOW - 30}).word, 'ready to install');
});

test('a held job names the task that holds it', () => {
  assert.deepEqual(heldBy(jobs[1], [install()]), {task: TASK, since: 1798042579.3, what: 'the broker update of task ' + TASK});
  assert.equal(heldBy(jobs[2], null).task, TASK);
  assert.equal(heldBy({...jobs[1], waiting_reason: 'broker install pending (task ' + TASK + '): new releases wait'}, []).task, TASK);
  assert.equal(heldBy({...jobs[1], task_id: TASK}, [install()]), null);
  assert.equal(heldBy({...jobs[1], waiting_reason: 'no compiler slot is free'}, [install()]), null);
  assert.equal(heldBy(jobs[0], [install()]), null);
});

test('green is only for finished and live', () => {
  assert.deepEqual(of({task: task(), jobs: []}).slice(0, 2), ['idle', 'draft']);
  assert.deepEqual(of({task: task({requested: ['path:a']}), jobs: []}).slice(0, 2), ['warning', 'waits to edit']);
  assert.deepEqual(of({task: task(), jobs: [check('ui_test')], installs: []}).slice(0, 2), ['ready', 'ready to release']);
  assert.deepEqual(of({task: task(), jobs: [check('ui_test')], complete: false}).slice(0, 2), ['idle', 'last check passed']);
  // Without the broker's word on later changes nothing is called ready.
  assert.deepEqual(of({task: task({last_activity_at: undefined}), jobs: [check('ui_test')]}).slice(0, 2), ['ready', 'last check passed']);
  assert.deepEqual(of({task: task({last_activity_at: NOW - 10}), jobs: [check('ui_test')]}).slice(0, 2), ['ready', 'last check passed']);
  assert.match(of({task: task({last_activity_at: NOW - 10}), jobs: [check('ui_test')]})[2], /changed again at T-10, so its files may be newer/);
  assert.deepEqual(of({task: task({state: 'orphaned'}), jobs: [check('ui_test')]}).slice(0, 2), ['danger', 'session gone']);
  // A failed check still counts beside a newer one of another kind that passed.
  assert.deepEqual(of({task: task(), jobs: [check('fmt'), check('test', 'failed', {reason: 'boom'})]}).slice(0, 3), ['danger', 'check failed', 'Ended at T-600: boom. Nothing is queued.']);
  assert.deepEqual(of({task: task(), jobs: [release()]}), ['ready', 'live, not committed', 'It went live at T-100. Its commit is not known here yet.', 'full']);
  // A check that ran after the release does not hide it.
  assert.deepEqual(of({task: task(), jobs: [check('fmt', 'completed', {created_at: NOW - 50, finished_at: NOW - 40}), release()]}).slice(1, 2), ['live, not committed']);
  assert.deepEqual(of({jobs: [release()], closeout: {commit: 'abcdef0123456', status: 'complete'}}).slice(0, 3), ['success', 'live and committed', 'It went live at T-100. Commit abcdef01.']);
  assert.deepEqual(of({jobs: [release()]}).slice(0, 2), ['success', 'live']);
  assert.deepEqual(of({task: task(), jobs: [release('failed', {reason: 'UI tests failed\nrest'})]}).slice(0, 3), ['danger', 'release failed', 'Ended at T-100: UI tests failed. Nothing is queued.']);
  assert.deepEqual(of({jobs: [release('completed', {operation: 'moon_deploy'})]}).slice(0, 2), ['idle', 'finished']);
  assert.deepEqual(of({jobs: [release('half_done')]}).slice(0, 2), ['idle', 'status “half_done”']);
  assert.deepEqual(of({jobs: [check('ui_test')]}).slice(0, 2), ['ready', 'check passed']);
  for (const tone of ['success', 'running', 'ready', 'warning', 'danger', 'idle']) assert.ok(ICONS[tone]);
  assert.equal(new Set(Object.values(ICONS)).size, 6);
  assert.match(of({task: task({scopes: ['path:build-service/host.py']}), planned: 'Broker update', jobs: [check('python_test')], installs: null})[2], /host helper has not answered yet/);
});

test('every kind of build has a name, and an unknown one says so', () => {
  const kinds = {build_deploy: 'App release with Rust compile', ui_deploy: 'Page and asset release', plugin_deploy: 'Ability, settings and docs release', host_service_deploy: 'Broker update',
    production: 'Production release', build: 'App build, not released', moon_deploy: 'Unknown kind of build (moon deploy)'};
  for (const [operation, name] of Object.entries(kinds)) assert.equal(kindOf({operation}), name);
  assert.equal(kindOf({operation: 'build_deploy', release_mode: 'stable'}), 'Stable rebuild of the app');
  for (const kind of ['python_test', 'test', 'ui_test', 'combined', 'fmt', 'check', 'crate', 'clippy', 'dependencies', 'compile_ahead', 'test_group', 'merge_precheck', 'early_release', undefined, 'new_kind']) {
    assert.match(kindOf({operation: 'check', check_task: kind}), /^Check only: \w/);
  }
  assert.equal(goesLive({operation: 'build'}) || goesLive({operation: 'moon_deploy'}) || goesLive(check('test')), false);
  assert.equal(plannedKind(['path:build-service/host.py', 'path:tests/a.py']), 'Broker update');
  assert.equal(plannedKind(['path:crates/modules/chat/src/lib.rs', 'path:web/chat/a.js']), 'App release with Rust compile');
  assert.equal(plannedKind(['path:web/chat/a.js', 'path:docs/a.md']), 'Page and asset release');
  assert.equal(plannedKind(['path:docs/a.md']), 'Ability, settings and docs release');
  assert.equal(plannedKind([]), '');
});

test('changed files stand in readable groups', () => {
  const groups = fileGroups(['path:build-service/host.py', 'v3/build-service/scheduler.py', 'tests/test_a.py', 'web/admin/pages/builds/builds.js', 'crates/modules/chat/src/lib.rs', 'abilities/Core/base/skills/base.skill.md', 'docs/a.md']);
  assert.equal(filesLine(groups), 'Build broker (2 files), Tests (1 file), Page builds (1 file), App module chat (1 file), Ability base (1 file), Docs (1 file)');
});

test('a failed closing step says what is true: committed with reservations held, or commit unknown', () => {
  // The five receipts of 12-24 (issue-lane-b9-side-names among them): the broker made the commit, then refused its own release_claims.
  const refused = {status: 'failed', reason: 'Current synchronized completed release required'}, why = 'the broker did not accept the release as finished and in step with the source';
  const held = 'Its file reservations are still held; other work isn’t blocked. They were not given back because ';
  assert.deepEqual(of({task: task(), jobs: [release()], closeout: refused}), ['success', 'live and committed', 'It went live at T-100. ' + held + why + '.', 'recent']);
  assert.deepEqual(of({task: task(), jobs: [release()], closeout: {status: 'failed', reason: 'boom.', commit: 'd3019eeb2abc'}}), ['success', 'live and committed', 'It went live at T-100. Commit d3019eeb. ' + held + 'boom.', 'recent']);
  // A step still being tried again after the commit, a complete one whose task is not closed yet, and a task closed since.
  assert.match(of({task: task(), jobs: [release()], closeout: {status: 'retrying', commit: 'd3019eeb2abc'}})[2], /Commit d3019eeb\. Its file reservations are still held; other work isn’t blocked\.$/);
  assert.deepEqual(of({task: task(), jobs: [release()], closeout: {status: 'complete', commit: 'd3019eeb2abc'}}).slice(1), ['live and committed', 'It went live at T-100. Commit d3019eeb.', 'recent']);
  assert.deepEqual(of({jobs: [release()], closeout: refused}), ['success', 'live and committed', 'It went live at T-100.', undefined]);
  // Its session is gone, or a check ran since: still live and committed.
  assert.deepEqual(of({task: task({state: 'orphaned'}), jobs: [release()], closeout: refused}).slice(1, 2), ['live and committed']);
  assert.deepEqual(of({task: task(), jobs: [check('fmt', 'completed', {created_at: NOW - 50, finished_at: NOW - 40}), release()], closeout: {status: 'failed', reason: 'Task has unresolved execution'}}).filter((_, at) => at !== 2), ['success', 'live and committed', 'recent']);
  // The shared build files are the one reservation others wait for; without reservations none are named.
  assert.match(of({task: task({scopes: ['module:workspace']}), jobs: [release()], closeout: refused})[2], /still held; only tasks that change the shared build files may have to wait for it\./);
  assert.equal(of({task: task(), jobs: [release()], closeout: {status: 'failed', reason: 'Explicit held scopes required'}})[2], 'It went live at T-100.');
  assert.match(of({task: task(), jobs: [release()], closeout: {status: 'failed', reason: 'Release dependency changed; revalidate'}})[2], /something the release depends on changed since\.$/);
  // Stopped before the commit, or by something this page does not know: the commit is not claimed.
  const unknown = {status: 'failed', reason: 'Checkout differs from the released files; release left uncommitted'};
  assert.deepEqual(of({task: task(), jobs: [release()], closeout: unknown}), ['danger', 'live, closing failed',
    'It went live at T-100. The step that commits it and gives back its file reservations failed: the source files changed after the release. Whether it is committed is not known here.', 'full']);
  assert.match(of({task: task(), jobs: [release()], closeout: {status: 'failed'}})[2], /reservations failed\. Whether/);
  assert.match(of({jobs: [release()], closeout: {status: 'failed', reason: 'git: index locked'}})[2], /Its commit is not known here\. The step that commits it failed: git: index locked\.$/);
});

test('an uncommitted task and one whose update waits keep a place in the lane of their kind', () => {
  const live = {task_id: 'b', main: {job_id: 'j', operation: 'check', status: 'running'}, jobs: [{job_id: 'j', operation: 'check', status: 'running'}]};
  const rows = laneRows([live], job => job.status === 'running', [{row: {label: 'a'}, lane: 'full'}, {row: {label: 'c'}, lane: 'broker'}], group => (group.task_id === 'b' ? 'broker' : 'checks'));
  assert.deepEqual(rows.map(row => [row.lane.id, row.items.map(item => item.row?.label || item.job.job_id)]), [['full', ['a']], ['broker', ['c', 'j']]]);
});

test('the app itself, not only the test pages, knows every state colour in dark and light', () => {
  const tokens = readFileSync(new URL('../../../shell/tokens.css', import.meta.url), 'utf8');
  for (const name of ['running', 'ready', 'success', 'warning', 'danger']) assert.equal(tokens.match(new RegExp('^\\s*--' + name + ':', 'gm'))?.length, 2, name);
});

test('test numbers of a check are never shown as its description', () => {
  assert.equal(provenance({passed: 30, failed: 0}).text, '');
  assert.equal(provenance('Fix cards [origin=codex; session=Night]').text, 'Fix cards');
});

test('a suspended task says Paused with its last real work, whatever its checks said', () => {
  for (const jobs of [[check('ui_test')], [check('ui_test', 'failed')], []]) {
    const [tone, word, text] = of({task: task({suspended: true, state: 'waiting'}), jobs});
    assert.deepEqual([tone, word], ['idle', 'paused']);
    assert.match(text, /^Last worked on at T-600\. Its draft is deleted for good after 7 days without work\./);
  }
  assert.equal(of({task: task({suspended: false}), jobs: []})[1], 'draft');
});

test('a late audit has one line for each word, warnings only for faults and never audited', () => {
  assert.deepEqual(Object.fromEntries(['waiting', 'running', 'passed', 'faults', 'never'].map(word => [word, lateAudit({late_audit: word}).tone])),
    {waiting: null, running: null, passed: null, faults: 'warning', never: 'warning'});
  assert.equal(lateAudit({late_audit: 'never'}).word, 'never audited');
  assert.equal(lateAudit({late_audit: 'faults'}).word, 'faults found after release');
  assert.match(lateAudit({late_audit: 'passed'}).text, /no proven fault; what it could not check is in its verdict\.$/);
  assert.equal(lateAudit({late_audit: 'never'}).text, 'This release was never audited.');
  for (const job of [{}, null, {late_audit: 'later'}, {late_audit: 'toString'}]) assert.equal(lateAudit(job), null);
  // One that was asked for never says the release went live without an audit.
  for (const word of ['waiting', 'running', 'passed', 'faults', 'never']) assert.match(lateAudit({late_audit: word, late_audit_asked: true}).text, /asked for/);
  assert.equal(lateAudit({late_audit: 'never', late_audit_asked: true}).tone, null);
});
