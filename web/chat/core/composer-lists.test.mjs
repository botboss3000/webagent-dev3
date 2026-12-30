import test from 'node:test';
import assert from 'node:assert/strict';
import {
  BULLET,
  parseListItem,
  normalizeTrigger,
  continueList,
  enterContinuesList,
  removeMarker,
  typedInsertion,
  toDisplayBullets,
  toStorageBullets,
} from './composer-lists.js';

test('parseListItem reads bullets, ordered items and indentation, and ignores non-list lines', () => {
  assert.deepEqual(parseListItem('- one'), { kind: 'bullet', indent: '', marker: '-', contentStart: 2, content: 'one' });
  assert.deepEqual(parseListItem('  * two'), { kind: 'bullet', indent: '  ', marker: '*', contentStart: 4, content: 'two' });
  assert.equal(parseListItem('+ three').marker, '+');
  assert.equal(parseListItem(`${BULLET} four`).marker, BULLET);
  const ordered = parseListItem('12) five');
  assert.equal(ordered.kind, 'ordered');
  assert.equal(ordered.number, 12);
  assert.equal(ordered.delimiter, ')');
  assert.equal(ordered.content, 'five');
  for (const line of ['plain', '-dash', '1.5 is a number', '2026', '*bold*', '- - -', '* * *', '']) {
    assert.equal(parseListItem(line), null, line);
  }
});

test('normalizeTrigger turns typed bullets into the centered dot and 1) into 1. ', () => {
  assert.deepEqual(normalizeTrigger('- ', 2), { from: 0, to: 2, text: `${BULLET} `, caret: 2 });
  assert.deepEqual(normalizeTrigger('* ', 2), { from: 0, to: 2, text: `${BULLET} `, caret: 2 });
  assert.deepEqual(normalizeTrigger('+ ', 2), { from: 0, to: 2, text: `${BULLET} `, caret: 2 });
  assert.deepEqual(normalizeTrigger('   - ', 5), { from: 3, to: 5, text: `${BULLET} `, caret: 5 });
  assert.deepEqual(normalizeTrigger('1) ', 3), { from: 0, to: 3, text: '1. ', caret: 3 });
  assert.deepEqual(normalizeTrigger('12) ', 4), { from: 0, to: 4, text: '12. ', caret: 4 });
  assert.equal(normalizeTrigger(`${BULLET} `, 2), null, 'the centered dot is already canonical');
  assert.equal(normalizeTrigger('1. ', 3), null, '1. is already canonical');
  assert.equal(normalizeTrigger('hi - ', 5), null, 'mid-line markers never trigger');
  assert.equal(normalizeTrigger('1.5 ', 4), null);
  assert.equal(normalizeTrigger('- x', 3), null, 'text after the marker is not a trigger');
  assert.deepEqual(normalizeTrigger('- x\n* ', 6), { from: 4, to: 6, text: `${BULLET} `, caret: 6 });
});

test('continueList continues bullets with their own marker and numbers with the next number', () => {
  assert.deepEqual(continueList('- one', 5), { from: 5, to: 5, text: `\n${BULLET} `.replace(BULLET, '-'), caret: 8 });
  assert.deepEqual(continueList(`${BULLET} one`, 5), { from: 5, to: 5, text: `\n${BULLET} `, caret: 8 });
  assert.deepEqual(continueList('* one', 5), { from: 5, to: 5, text: '\n* ', caret: 8 });
  assert.deepEqual(continueList('1. one', 6), { from: 6, to: 6, text: '\n2. ', caret: 10 });
  assert.deepEqual(continueList('9) nine', 7), { from: 7, to: 7, text: '\n10) ', caret: 12 });
  assert.deepEqual(continueList('  - one', 7), { from: 7, to: 7, text: '\n  - ', caret: 12 });
  // Mid-line Enter splits the item: text after the caret becomes the new item's content.
  assert.deepEqual(continueList('- one two', 4), { from: 4, to: 4, text: '\n- ', caret: 7 });
  // A later line uses its own bounds.
  assert.deepEqual(continueList('intro\n1. one', 12), { from: 12, to: 12, text: '\n2. ', caret: 16 });
});

test('continueList exits an empty item, and ignores carets inside the marker and selections', () => {
  assert.deepEqual(continueList(`${BULLET} `, 2), { from: 0, to: 2, text: '', caret: 0 });
  assert.deepEqual(continueList('1. ', 3), { from: 0, to: 3, text: '', caret: 0 });
  assert.deepEqual(continueList('a\n  -   ', 8), { from: 2, to: 8, text: '', caret: 2 });
  assert.equal(continueList('- one', 1), null, 'caret inside the marker falls through');
  assert.equal(continueList('- one', 0), null);
  assert.equal(continueList('- one', 0, 5), null, 'a selection falls through');
  assert.equal(continueList('plain', 5), null);
  assert.equal(enterContinuesList('- one', 5), true);
  assert.equal(enterContinuesList('plain', 5), false);
});

test('removeMarker removes the marker and its spaces at the content start, keeping indentation', () => {
  assert.deepEqual(removeMarker('- one', 2), { from: 0, to: 2, text: '', caret: 0 });
  assert.deepEqual(removeMarker('  - one', 4), { from: 2, to: 4, text: '', caret: 2 });
  assert.deepEqual(removeMarker('1. one', 3), { from: 0, to: 3, text: '', caret: 0 });
  assert.equal(removeMarker('- one', 3), null, 'not at the content start');
  assert.equal(removeMarker('- one', 0), null);
  assert.equal(removeMarker('- one', 0, 2), null, 'a selection is left to the browser');
  assert.equal(removeMarker('plain', 2), null);
});

test('toDisplayBullets shows the centered dot and toStorageBullets stores the Markdown dash', () => {
  assert.equal(toDisplayBullets('- a\n* b\n+ c\n• d'), `${BULLET} a\n${BULLET} b\n${BULLET} c\n${BULLET} d`);
  assert.equal(toStorageBullets(`${BULLET} a\n* b\n+ c\n- d`), '- a\n- b\n- c\n- d');
  assert.equal(toDisplayBullets('  1. one\n2) two'), '  1. one\n2) two', 'ordered markers are left alone');
  assert.equal(toDisplayBullets('-foo\n**bold**\n- - -'), '-foo\n**bold**\n- - -');
  const fenced = 'intro\n```\n- keep\n* keep\n```\n- show';
  assert.equal(toDisplayBullets(fenced), `intro\n\`\`\`\n- keep\n* keep\n\`\`\`\n${BULLET} show`);
  assert.equal(toStorageBullets(`\`\`\`\n${BULLET} keep\n\`\`\`\n${BULLET} store`), `\`\`\`\n${BULLET} keep\n\`\`\`\n- store`);
  assert.equal(toStorageBullets(toDisplayBullets('- a\n* b\n\n1. c')), '- a\n- b\n\n1. c', 'round trip keeps the stored form');
});

test('list triggers, continuation and Backspace ignore lines inside a fenced code block', () => {
  const fenced = '```yaml\n- ';
  assert.equal(normalizeTrigger(fenced, fenced.length), null, 'no trigger inside an open fence');
  const closed = '```yaml\n```\n- ';
  assert.deepEqual(normalizeTrigger(closed, closed.length), { from: 12, to: 14, text: `${BULLET} `, caret: 14 }, 'after the fence closes the trigger normalizes');
  assert.equal(continueList('```yaml\n- one', 13), null, 'Enter inside a fence does not continue a list');
  const block = '```\n- one\n```\n- two';
  assert.equal(continueList(block, 9), null, 'no continuation inside the fence');
  assert.deepEqual(continueList(block, 19), { from: 19, to: 19, text: `\n${BULLET} `.replace(BULLET, '-'), caret: 22 }, 'continuation resumes after the fence');
  assert.equal(removeMarker('```\n- one', 6), null, 'Backspace inside a fence leaves the marker');
  assert.equal(removeMarker(block, 6), null);
  assert.deepEqual(removeMarker(block, 16), { from: 14, to: 16, text: '', caret: 14 });
});

test('the fence scanner follows Markdown fence length, closing and info-string rules', () => {
  const nested = '````\n```\n* keep\n````\n* show';
  assert.equal(toDisplayBullets(nested), `\`\`\`\`\n\`\`\`\n* keep\n\`\`\`\`\n${BULLET} show`);
  assert.equal(toStorageBullets(toDisplayBullets(nested)), '````\n```\n* keep\n````\n- show', 'a shorter fence inside a longer one stays code');
  const inline = '```code```\n' + BULLET + ' store';
  assert.equal(toStorageBullets(inline), '```code```\n- store', 'a one-line backtick run opens no fence');
  assert.equal(toDisplayBullets('```code```\n- show'), '```code```\n' + BULLET + ' show');
  assert.equal(toDisplayBullets('```\n- keep\n``` extra\n- show'), '```\n- keep\n``` extra\n- show', 'a closing fence with text after it does not close');
  assert.equal(toDisplayBullets('~~~\n- keep\n~~~\n- show'), '~~~\n- keep\n~~~\n' + BULLET + ' show');
});

test('typedInsertion accepts trusted text insertions with or without input data', () => {
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertText', data: ' ' }), true);
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertText', data: null }), true);
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertText', data: '1) ' }), true);
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertText', data: 'a' }), false);
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertFromPaste', data: ' ' }), false);
  assert.equal(typedInsertion({ isTrusted: true, inputType: 'insertCompositionText', data: ' ' }), false);
  assert.equal(typedInsertion({ isTrusted: false, inputType: 'insertText', data: null }), false);
  assert.equal(typedInsertion(null), false);
  assert.deepEqual(normalizeTrigger('1) ', 3), { from: 0, to: 3, text: '1. ', caret: 3 }, 'the no-data event normalizes the ordered trigger');
});
