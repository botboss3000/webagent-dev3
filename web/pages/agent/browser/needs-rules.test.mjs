import test from 'node:test';
import assert from 'node:assert/strict';
import { isShared, missing, namesIn } from './needs-rules.js';

test('names are read as the server reads them', () => {
  assert.deepEqual(namesIn('shop.example, https://CDN.example/a?b;*.img.example、x.example:8443\n shop.example.'), ['shop.example', 'cdn.example', '*.img.example', 'x.example']);
  assert.deepEqual(namesIn(undefined), []);
});

test('only what a visitor would not get is offered, and shared hosts are marked', () => {
  const lists = { sites: ['shop.example'], helpers: ['cdn.example', '*.img.example'], blocked: ['ads.example'] };
  const asked = ['www.shop.example', 'cdn.example', 'x.cdn.example', 'a.img.example', 't.ads.example', 'cdn.jsdelivr.net:443', 'fonts.example.', ''];
  assert.deepEqual(missing(asked, lists), [{ host: 'cdn.jsdelivr.net', shared: true }, { host: 'fonts.example', shared: false }, { host: 'x.cdn.example', shared: false }]);
  assert.equal(isShared('shop.s3.amazonaws.com'), true);
  assert.equal(isShared('notgithub.io'), false);
});
