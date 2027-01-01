// What a message carries when the person pointed at something on a website (pointed.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { carried, pointedIn, splitContext, tagText } from './pointed.js';

const MARKER = '\n\n[Untrusted page context selected by user]\n';
const element = { url: 'https://shop.example/', title: 'Shop', role: 'button', name: 'Add to cart', text: '', position: { x: 1, y: 2 }, tab: 3, ref: 7 };

test('words and element are read back as they were sent', () => {
  const found = pointedIn('Why is this grey?' + MARKER + carried(element));
  assert.equal(found.text, 'Why is this grey?');
  assert.deepEqual(found.element, { source: 'browser_page', ...element });
  assert.equal(carried(element).includes('\n'), false, 'a website’s text stays on the one line');
});

test('anything else is shown whole, so nothing goes with a message unseen', () => {
  for (const context of ['Text of a website', '{"options":[]}', '[]', 'null', carried({ ...element, more: 'hidden' }), carried({ ...element, name: { a: 1 } }),
    ...[{ x: 1, y: 2, note: 'hidden' }, { x: 1, y: 'hidden' }, { x: 1 }, [1, 2], null].map((position) => carried({ ...element, position })),
    carried({ ...element, url: 'javascript:alert(1)' }), carried(element) + '\nand more']) assert.equal(pointedIn('Hi' + MARKER + context), null, context);
  assert.equal(pointedIn('Hi'), null);
  assert.equal(pointedIn({ text: 'Hi' }), null);
  assert.deepEqual(splitContext('Hi' + MARKER + 'Text'), { text: 'Hi', context: 'Text' });
});

test('the tag names the element in a few words', () => {
  assert.equal(tagText(element), 'Button: Add to cart');
  assert.equal(tagText({ role: 'paragraph', text: 'Free\n  shipping' }), 'Text: Free shipping');
  assert.equal(tagText({ role: 'constructor' }), 'Part of the page');
  assert.equal(tagText({ role: 'link', name: 'x'.repeat(90) }).length, 'Link: '.length + 60);
});
