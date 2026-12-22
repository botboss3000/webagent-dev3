import test from 'node:test';
import assert from 'node:assert/strict';
import {accessState, actionName, left, requestView, shareLeft, who} from './host-access.js';

const HOST = {opens: true, approves: true};
test('the state names what is open, the widest first', () => {
  const now = 1000, state = page => { const {on, all, until, words} = accessState(page, now); return [on, all, until, words]; };
  assert.deepEqual(state({windows: {}}), [false, false, null, 'Locked']);
  assert.deepEqual(state({windows: {'*': now + 600, a: now + 6000}, file_grants: {admin: now + 60}}), [true, true, now + 600, 'Unlocked for everyone']);
  assert.deepEqual(state({windows: {a: now + 60, b: now + 1800}}), [true, false, now + 1800, 'Unlocked for 2 requesters']);
  assert.deepEqual(state({windows: {}, terminal_grants: {admin: now + 3600}}), [true, false, now + 3600, 'File access is open']);
  assert.equal(state({windows: {'*': now - 1}})[0], false);
  assert.match(state(null)[3], /does not answer/);
});
test('the time left as a share of the time it was opened for', () => {
  assert.equal(shareLeft(2000, 1000, 1750), 25);
  assert.equal(shareLeft(2000, 1000, 2500), 0);
  // Without a start: the shortest limit the rest still fits in.
  assert.equal(shareLeft(1000 + 1800, null, 1000), 50);
  assert.equal(shareLeft(1000 + 3600 * 4, undefined, 1000), 100);
});
test('what a request needs follows its kind and the host rules', () => {
  assert.deepEqual(requestView({id: 'a', action: 'unit_restart', undo: 'best_effort', allow_key: 's'}, HOST), {needsPassword: false, grant: false, sshOnly: false, command: 'sudo buildctl host approve a', canWindow: true});
  const write = requestView({id: 'b', action: 'file_write', undo: 'exact', root: true, allow_key: 's'}, {opens: false, approves: false});
  assert.ok(write.needsPassword && write.sshOnly && !write.canWindow);
  assert.equal(requestView({id: 'c', action: 'files_grant', undo: 'exact', passphrase: true, allow_key: 's'}, HOST).canWindow, false);
  assert.equal(requestView({id: 'c', action: 'files_grant', undo: 'exact', passphrase: true}, HOST).command, 'sudo buildctl host approve c --hours 1');
  assert.equal(requestView({id: 'd', action: 'unit_restart', undo: 'none', allow_key: 's'}, HOST).canWindow, false);
  assert.equal(requestView({id: 'd', action: 'file_write', undo: 'exact', boot_disk: true, allow_key: 's'}, HOST).canWindow, false);
});
test('names in plain words', () => {
  assert.equal(actionName('unit_restart'), 'Restart a service');
  assert.equal(actionName('boot_launcher_update'), 'Update the boot launcher');
  assert.equal(actionName('new_action'), 'New action');
  assert.equal(left(1000, 990), '1 min left');
  assert.equal(who({channel: 'ssh', identity: 'ops'}), 'SSH key ops');
  assert.equal(who({user: 'admin'}), 'File manager, administrator admin');
});
