import test from 'node:test';
import assert from 'node:assert/strict';
import {lifecycleActions, deleteConfirmed} from './lifecycle.js';

test('owner of an active agent can archive or delete; a member can leave', () => {
  assert.deepEqual(lifecycleActions('a1', {status: 'active', is_owner: true}), {archived: false, actions: ['archive', 'delete']});
  assert.deepEqual(lifecycleActions('a1', {status: 'active', is_owner: false}), {archived: false, actions: ['leave']});
});

test('owner of an archived agent can unarchive or delete; others get nothing', () => {
  assert.deepEqual(lifecycleActions('a1', {status: 'archived', is_owner: true}), {archived: true, actions: ['unarchive', 'delete']});
  assert.deepEqual(lifecycleActions('a1', {status: 'archived_disabled', is_owner: true}).actions, ['unarchive', 'delete']);
  assert.deepEqual(lifecycleActions('a1', {status: 'archived', is_owner: false}).actions, []);
});

test('built-in agents and an unknown agent offer no actions', () => {
  for (const id of ['shared_default', 'shared_designer', 'build_auditor', 'broker_steward']) {
    assert.deepEqual(lifecycleActions(id, {status: 'active', is_owner: true}).actions, [], id);
  }
  assert.deepEqual(lifecycleActions('a1', null).actions, []);
});

test('delete needs the exact agent name', () => {
  assert.equal(deleteConfirmed('Support Bot', 'Support Bot'), true);
  assert.equal(deleteConfirmed('  Support Bot ', 'Support Bot'), true);
  assert.equal(deleteConfirmed('support bot', 'Support Bot'), false);
  assert.equal(deleteConfirmed('', ''), false);
});
