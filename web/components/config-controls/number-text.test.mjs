import test from 'node:test';
import assert from 'node:assert/strict';
import { groupTyped, numberText, textNumber } from './number-text.js';

test('a number shows a comma at every thousand', () => {
  assert.deepEqual([0, 400, 4000, 1234567, -4000, 0.5, 1234.25, '4000'].map(numberText), ['0', '400', '4,000', '1,234,567', '-4,000', '0.5', '1,234.25', '4,000']);
  assert.deepEqual(['', null, undefined, 'x'].map(numberText), ['', '', '', '']);
  assert.equal(numberText(0.1 + 0.2), '0.3');
});

test('the text reads back as the plain number', () => {
  for (const number of [0, 4000, 1234567, -4000, 0.25, 1234.5]) assert.equal(textNumber(numberText(number)), number);
  assert.deepEqual(['4000', ' 4,000 ', '4 000', '0,5', ''].map(textNumber), [4000, 4000, 4000, 0.5, 0]);
  assert.deepEqual(['0,05', '1,5', '12,25', '1,500', '1,234.5', '1.5'].map(text => textNumber(text, true)), [0.05, 1.5, 12.25, 1500, 1234.5, 1.5]);
  assert.ok(Number.isNaN(textNumber('4k')) && Number.isNaN(textNumber('-')));
});

test('typing gets its commas and the caret stays at the same digit', () => {
  assert.deepEqual(groupTyped('4000'), {text: '4,000', caret: 5});
  assert.deepEqual(groupTyped('4,0000'), {text: '40,000', caret: 6});
  assert.deepEqual(groupTyped('4,00'), {text: '400', caret: 3});
  assert.deepEqual(groupTyped('14,000', 1), {text: '14,000', caret: 1});
  assert.deepEqual(groupTyped('1234,567', 2), {text: '1,234,567', caret: 3});
  assert.deepEqual(groupTyped(''), {text: '', caret: 0});
  assert.deepEqual(groupTyped('-4000', 5), {text: '-4,000', caret: 6});
  assert.deepEqual(groupTyped('4000.5', 6), {text: '4000.5', caret: 6});
});
