// node --test web/browser-extension/read.test.mjs
// Chrome's read (driver-cdp.js) against a fake debugger: Chrome leaves "uninteresting" elements
// (a bare <p> or <span> whose click handler a script added) out of Accessibility.getFullAXTree
// and keeps only their text, so such a clickable is found by its text nodes and listed once.
import assert from 'node:assert/strict';
import test from 'node:test';

// `page.clickables`: [{id, name, outer?, texts: [text node ids]}]; `page.ax`: the tree's nodes.
function fakeChrome(page) {
  const marked = [null, ...page.clickables.map(c => c.id), null];
  globalThis.chrome = {debugger: {sendCommand: async (_target, method, params = {}) => {
    switch (method) {
      case 'Page.getFrameTree': return {frameTree: {frame: {id: 'F', url: 'https://shop.test/', loaderId: 'L'}}};
      case 'Page.createIsolatedWorld': return {executionContextId: 1};
      case 'Accessibility.getFullAXTree': return {nodes: page.ax};
      case 'Runtime.evaluate': {
        const at = params.expression.match(/__webagentMarked\[(\d+)\]/);
        if (at) return {result: marked[Number(at[1])] == null ? {} : {objectId: 'o' + at[1]}};
        if (params.returnByValue && params.expression.includes('__webagentProbe')) {
          return {result: {value: {extras: 0, names: page.clickables.map(c => c.name),
            outer: page.clickables.map(c => !!c.outer), leaves: []}}};
        }
        return {result: {}};
      }
      case 'DOM.describeNode': {
        if (params.objectId) return {node: {backendNodeId: marked[Number(params.objectId.slice(1))]}};
        const found = page.clickables.find(c => c.id === params.backendNodeId);
        return {node: {backendNodeId: params.backendNodeId, nodeType: 1,
          children: (found?.texts || []).map(id => ({backendNodeId: id, nodeType: 3}))}};
      }
      default: return {};
    }
  }}};
}
const text = (nodeId, backend, name, parentId) => ({nodeId, backendDOMNodeId: backend, parentId, role: {value: 'StaticText'}, name: {value: name}});
const root = (childIds) => ({nodeId: 'r', backendDOMNodeId: 1, role: {value: 'RootWebArea'}, name: {value: 'Shop'}, childIds});

test('a bare clickable left out of the tree is listed once, with its ref, not as plain text', async () => {
  fakeChrome({clickables: [{id: 10, name: 'Close', texts: [11]}],
    ax: [root(['a', 'b']), text('a', 2, 'Our cups', 'r'), text('b', 11, 'Close', 'r')]});
  const {driver} = await import('./driver-cdp.js?bare');
  const {lines, names} = await driver.read(7);
  assert.deepEqual(lines, ['Our cups', '[10] clickable "Close"']);
  assert.deepEqual([...names.entries()], [[10, 'clickable "Close"']]);
});

test('an outer clickable and the inner one inside it, both left out, each keep their own ref', async () => {
  fakeChrome({clickables: [{id: 20, name: 'Card title Go', outer: true, texts: [23, 22]}, {id: 21, name: 'Go', texts: [22]}],
    ax: [root(['a', 'b']), text('a', 23, 'Card title', 'r'), text('b', 22, 'Go', 'r')]});
  const {driver} = await import('./driver-cdp.js?nested');
  const {lines} = await driver.read(7);
  assert.deepEqual(lines, ['[20] clickable "Card title Go"', '[21] clickable "Go"']);
});

test('a clickable that is in the tree is read as before', async () => {
  fakeChrome({clickables: [{id: 30, name: 'More', texts: [31]}],
    ax: [root(['a']), {nodeId: 'a', backendDOMNodeId: 30, parentId: 'r', role: {value: 'generic'}, childIds: ['b']}, text('b', 31, 'More', 'a')]});
  const {driver} = await import('./driver-cdp.js?kept');
  assert.deepEqual((await driver.read(7)).lines, ['[30] clickable "More"']);
});
