import test from 'node:test';
import assert from 'node:assert/strict';
import { auditorLink } from './auditor-link.js';

const doc = { createElement: () => ({}) };

test('an audit card links its auditor chat only when a valid session id is recorded', () => {
  const link = auditorLink({ auditor_session_id: 'abc-123' }, doc);
  assert.equal(link.href, '/app?session_id=abc-123');
  assert.equal(link.textContent, 'Open auditor chat');
  assert.equal(auditorLink({ auditor_session_id: null }, doc), null);
  assert.equal(auditorLink({ auditor_session_id: 'bad/../id' }, doc), null);
  assert.equal(auditorLink({}, doc), null);
});
