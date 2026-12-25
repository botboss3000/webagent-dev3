const {test} = require('node:test');
const assert = require('node:assert/strict'), fs = require('node:fs'), vm = require('node:vm');
// Without a document the installer exits, leaving only the pure helpers.
const context = vm.createContext({});
vm.runInContext(fs.readFileSync(__dirname + '/scrollbars.js', 'utf8'), context);
const thumb = (...a) => JSON.parse(JSON.stringify(context.scrollThumb(...a) ?? null));

test('no thumb until content overflows the view', () => {
  assert.equal(thumb(300, 300, 0), null);
  assert.equal(thumb(300, 301, 0), null);
  assert.deepEqual(thumb(300, 600, 0), {size: 150, offset: 0});
});
test('thumb travels from start to end with scroll position', () => {
  assert.deepEqual(thumb(300, 600, 150), {size: 150, offset: 75});
  assert.deepEqual(thumb(300, 600, 300), {size: 150, offset: 150});
  assert.deepEqual(thumb(300, 600, 900), {size: 150, offset: 150}, 'overscroll clamps');
  assert.deepEqual(thumb(300, 600, -40), {size: 150, offset: 0}, 'rubber-band clamps');
});
test('long content keeps a grabbable minimum length', () => {
  assert.deepEqual(thumb(300, 100000, 0), {size: 24, offset: 0});
  assert.deepEqual(thumb(300, 100000, 99700), {size: 24, offset: 276});
  assert.deepEqual(thumb(10, 100, 0), {size: 10, offset: 0}, 'never longer than the view');
});
test('vertical scrollers reserve a side gutter, sideways-only ones a bottom gutter', () => {
  assert.equal(context.gutterClass('visible', 'auto'), 'wa-scroll-y');
  assert.equal(context.gutterClass('auto', 'auto'), 'wa-scroll-y', 'both axes: the side gutter only');
  assert.equal(context.gutterClass('auto', 'hidden'), 'wa-scroll-x');
  assert.equal(context.gutterClass('scroll', 'visible'), 'wa-scroll-x');
  assert.equal(context.gutterClass('hidden', 'hidden'), '', 'clipping boxes reserve nothing');
  assert.equal(context.gutterClass('visible', 'visible'), '');
});
test('the bar shows only while the pointer rests near the edge it runs along', () => {
  const rect = {left: 0, top: 0, right: 200, bottom: 100};
  assert.equal(context.nearBarEdge(rect, 190, 50, 'y'), true);
  assert.equal(context.nearBarEdge(rect, 100, 50, 'y'), false, 'middle of the content');
  assert.equal(context.nearBarEdge(rect, 100, 95, 'x'), true);
  assert.equal(context.nearBarEdge(rect, 100, 95, 'y'), false, 'bottom edge of a vertical scroller');
  assert.equal(context.nearBarEdge(rect, 205, 50, 'y'), false, 'outside the scroller');
});
test('an edge fades only while content lies past it', () => {
  const edges = (...a) => JSON.parse(JSON.stringify(context.pastEdges(...a)));
  assert.deepEqual(edges(0, 300, 300), {above: false, below: false}, 'all in view');
  assert.deepEqual(edges(0, 300, 600), {above: false, below: true}, 'at the top');
  assert.deepEqual(edges(150, 300, 600), {above: true, below: true});
  assert.deepEqual(edges(299.5, 300, 600), {above: true, below: false}, 'the end, rounded');
  assert.deepEqual(edges(-40, 300, 600), {above: false, below: true}, 'rubber band');
});
