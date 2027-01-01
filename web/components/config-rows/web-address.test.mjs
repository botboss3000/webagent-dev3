// How a typed web address is completed, and what a list of addresses saves.
import test from 'node:test';
import assert from 'node:assert/strict';
import { ADDRESSES, completeAddress } from './web-address.js';

test('a whole site gets https://www., one of its own hosts only https://', () => {
  for (const [typed, whole] of [
    ['google.com', 'https://www.google.com'], ['Google.com ', 'https://www.google.com'], ['google.com/maps', 'https://www.google.com'],
    ['dev.webagent.live', 'https://dev.webagent.live'], ['www.google.com', 'https://www.google.com'], ['shop.example.co.uk', 'https://shop.example.co.uk'],
    ['example.co.uk', 'https://www.example.co.uk'], ['example.com:8443', 'https://www.example.com:8443'],
    ['www.gov.uk', 'https://www.gov.uk'], ['localhost:3000', 'http://localhost:3000'], ['10.0.0.1', 'https://10.0.0.1'],
  ]) assert.equal(completeAddress(typed), whole, typed);
});

test('an address typed with its https:// keeps its host, and a slip in it is put right', () => {
  assert.equal(completeAddress('https://google.com'), 'https://google.com');
  assert.equal(completeAddress('https://example.com/'), 'https://example.com');
  assert.equal(completeAddress('http://localhost'), 'http://localhost');
  assert.equal(completeAddress('https:/dev.webagent.live'), 'https://dev.webagent.live');
  assert.equal(completeAddress('HTTPS://Example.com/Shop'), 'https://example.com');
});

test('what is no web address completes to nothing', () => {
  for (const typed of ['', '  ', 'google', 'foo bar.com', 'javascript:alert(1)', 'me@example.com', 'https://', 'ftp://example.com', '-x-.com']) assert.equal(completeAddress(typed), '', typed);
});

test('a page keeps its path', () => {
  assert.equal(completeAddress('google.com/help?a=1,2', { page: true }), 'https://www.google.com/help?a=1,2');
  assert.equal(completeAddress('example.com', { page: true }), 'https://www.example.com');
});

test('a site is shown whole and saved as the host that covers its subdomains', () => {
  const { show, complete, save } = ADDRESSES.site;
  assert.equal(show('google.com'), 'https://www.google.com');
  assert.equal(show('*.example.com'), 'https://www.example.com');
  assert.equal(show('dev.webagent.live'), 'https://dev.webagent.live');
  for (const [typed, saved] of [['google.com', 'google.com'], ['https://www.google.com', 'google.com'], ['admin.example.com', 'admin.example.com'],
    ['example.com:8443', 'example.com'], ['localhost', 'localhost']]) assert.equal(save(complete(typed)), saved, typed);
});
