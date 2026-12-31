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
test('only a box that paints nothing of its own fades', () => {
  const plain = {backgroundColor: 'rgba(0, 0, 0, 0)', backgroundImage: 'none', boxShadow: 'none', borderTopWidth: '0px', borderBottomWidth: '0px'};
  assert.equal(context.paintsBox(plain), false);
  assert.equal(context.paintsBox({...plain, backgroundColor: 'rgb(20, 20, 20)'}), true);
  assert.equal(context.paintsBox({...plain, backgroundColor: 'oklab(0.2 0 0 / 0)'}), false);
  assert.equal(context.paintsBox({...plain, backgroundColor: 'oklab(0.2 0 0 / 0.5)'}), true);
  assert.equal(context.paintsBox({...plain, backgroundImage: 'linear-gradient(red, blue)'}), true);
  assert.equal(context.paintsBox({...plain, boxShadow: 'rgb(0, 0, 0) 0px 4px 8px 0px'}), true);
  assert.equal(context.paintsBox({...plain, borderBottomWidth: '1px', borderBottomColor: 'rgb(9, 9, 9)'}), true);
  assert.equal(context.paintsBox({...plain, borderTopWidth: '1px', borderTopColor: 'rgba(0, 0, 0, 0)'}), false);
});
test('a bar pinned to an edge keeps its depth whole, and a part of one stops the fade there', () => {
  const box = {left: 0, right: 400, top: 100, bottom: 500}, at = (left, right, top, bottom) => ({left, right, top, bottom});
  const depth = (parts, edge) => context.pinnedDepth(box, parts, edge, 32);
  assert.equal(depth([], 'top'), 0);
  assert.equal(depth([at(0, 200, 100, 128), at(200, 400, 100, 128)], 'top'), 28, 'a table head, cell by cell');
  assert.equal(depth([at(0, 400, 300, 328)], 'top'), 0, 'not at the edge yet');
  assert.equal(depth([at(0, 400, 60, 90)], 'top'), 0, 'scrolled away');
  assert.equal(depth([at(0, 400, 440, 500)], 'bottom'), 60, 'the save shelf');
  assert.equal(depth([at(0, 0, 0, 0)], 'bottom'), 0, 'a hidden one');
  assert.equal(depth([at(340, 400, 106, 130)], 'top'), -1, 'one pinned button');
  const stack = [at(0, 400, 398, 432), at(0, 400, 432, 466), at(0, 400, 466, 500)];
  assert.equal(depth(stack, 'bottom'), 102, 'headings stacked at the bottom');
  assert.equal(depth([at(0, 400, 100, 134), at(0, 400, 134, 168)], 'top'), 68, 'headings stacked at the top');
  assert.equal(depth([at(0, 400, 200, 234), at(0, 400, 100, 134)], 'top'), 34, 'the next heading is still among the rows');
});
