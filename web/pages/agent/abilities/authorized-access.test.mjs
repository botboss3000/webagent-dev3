import assert from 'node:assert/strict';
import test from 'node:test';
import {
  credentialState, credentialWords, expiryChoice, expiryWords, formProblem, grantChips,
  parseList, reachWords,
} from './authorized-access-rules.js';

const DAY = 86_400;
const now = Date.UTC(2026, 10, 30, 12, 0, 0);
const at = (days) => Math.floor((now + days * DAY * 1000) / 1000);

test('expiry words read as a person would say them', () => {
  assert.equal(expiryWords(null, now), 'never');
  assert.equal(expiryWords(0, now), 'never');
  assert.equal(expiryWords(at(-1), now), 'expired');
  assert.equal(expiryWords(at(0.2), now), 'expires within a day');
  assert.equal(expiryWords(at(3), now), 'expires in 3 days');
});

test('credential state warns only when the token is near its end', () => {
  assert.equal(credentialState(null, now), 'unknown');
  assert.equal(credentialState({}, now), 'ok');
  assert.equal(credentialState({ expires_at_unix: at(30) }, now), 'ok');
  assert.equal(credentialState({ expires_at_unix: at(3) }, now), 'expiring');
  assert.equal(credentialState({ expires_at_unix: at(-1) }, now), 'expired');
});

test('the credential line names the account and token kind', () => {
  assert.match(credentialWords(null), /not checked/i);
  assert.equal(
    credentialWords({ login: 'octo-user', token_kind: 'fine_grained', scopes: [] }),
    'octo-user · fine-grained token',
  );
  assert.match(
    credentialWords({ login: 'octo-user', token_kind: 'classic', scopes: ['repo'] }),
    /classic token · repo/,
  );
});

test('grant chips carry access, extra permissions, agents and expiry', () => {
  assert.deepEqual(
    grantChips({ access: 'read', allow: {}, agents: ['*'], expires_at: at(30) }, now),
    ['Read only', 'all agents', 'expires in 30 days'],
  );
  const chips = grantChips({
    access: 'read_write',
    allow: { merge: true, force_push: true, delete_branch: true, create_repo: true },
    agents: ['shared_default'],
    expires_at: at(-1),
  }, now);
  assert.deepEqual(chips, ['Read and write', 'merge', 'force push', 'delete branches',
    'create repositories', 'one agent', 'expired']);
  assert.deepEqual(grantChips({ access: 'read', agents: [], expires_at: null }, now),
    ['Read only', '0 agents', 'never']);
});

test('reach words come from the server text or the scope shape', () => {
  assert.equal(reachWords({ reach: 'All repositories' }), 'All repositories');
  assert.equal(reachWords({ scope: { kind: 'account' } }), 'All repositories this token can reach');
  assert.equal(reachWords({ scope: { kind: 'repos', repos: [{ name: 'a/b' }] } }), 'a/b');
  assert.equal(reachWords({ scope: { kind: 'repos', repos: [{ name: 'a/b' }, { name: 'c/d' }] } }),
    '2 repositories: a/b, c/d');
  assert.equal(reachWords({ scope: { kind: 'branch', repo: { name: 'a/b' }, branches: ['main', 'agent/*'] } }),
    'a/b → branches main, agent/*');
});

test('form lists and problems are validated before sending', () => {
  assert.deepEqual(parseList('a/b, c/d\n e/f'), ['a/b', 'c/d', 'e/f']);
  assert.deepEqual(parseList('  '), []);
  assert.equal(formProblem({ reach: 'account', repos: [], repo: '', branches: [] }), '');
  assert.match(formProblem({ reach: 'repos', repos: [], repo: '', branches: [] }), /repository/);
  assert.match(formProblem({ reach: 'branch', repos: [], repo: '', branches: ['main'] }), /repository/);
  assert.match(formProblem({ reach: 'branch', repos: [], repo: 'a/b', branches: [] }), /branch/);
  assert.equal(formProblem({ reach: 'branch', repos: [], repo: 'a/b', branches: ['main'] }), '');
});

test('expiry choice keeps a grant inside the offered windows', () => {
  assert.equal(expiryChoice(null, now), '0');
  assert.equal(expiryChoice(at(0.5), now), '1');
  assert.equal(expiryChoice(at(5), now), '7');
  assert.equal(expiryChoice(at(20), now), '30');
});
