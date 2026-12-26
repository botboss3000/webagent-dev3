import test from 'node:test';
import assert from 'node:assert/strict';
import { signInCommand } from './sign-in-panel.js';

test('a message starting with /login or /signup is a command, whatever follows', () => {
  for (const text of ['/login', ' /LOGIN ', '/login someone words', '/login\nwords']) assert.equal(signInCommand(text), 'login', text);
  for (const text of ['/signup', '/SignUp me']) assert.equal(signInCommand(text), 'signup', text);
  for (const text of ['', null, undefined, 'login', '/logins', '/login-page', 'please /login', '/sign']) assert.equal(signInCommand(text), null, String(text));
});
