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

test('a clickable inside a named heading keeps its ref; the heading text is not repeated', async () => {
  fakeChrome({clickables: [{id: 41, name: 'Shipping', texts: [42]}],
    ax: [root(['h', 'p']),
      {nodeId: 'h', backendDOMNodeId: 40, parentId: 'r', role: {value: 'heading'}, name: {value: 'Shipping'}, childIds: ['s']},
      {nodeId: 's', backendDOMNodeId: 41, parentId: 'h', role: {value: 'generic'}, childIds: ['t']},
      text('t', 42, 'Shipping', 's'), text('p', 43, 'Free over 50', 'r')]});
  const {driver} = await import('./driver-cdp.js?heading');
  assert.deepEqual((await driver.read(7)).lines, ['# Shipping', '[41] clickable "Shipping"', 'Free over 50']);
});

test('a named heading with only text reads as one line', async () => {
  fakeChrome({clickables: [],
    ax: [root(['h']), {nodeId: 'h', backendDOMNodeId: 50, parentId: 'r', role: {value: 'heading'}, name: {value: 'Prices'}, childIds: ['t']},
      text('t', 51, 'Prices', 'h')]});
  const {driver} = await import('./driver-cdp.js?plainheading');
  assert.deepEqual((await driver.read(7)).lines, ['# Prices']);
});

// closedRefusal (screenshot) against a fake whole-tree read.
async function closedVerdict(tree, tag) {
  globalThis.chrome = {debugger: {sendCommand: async (_t, method) => method === 'DOM.getDocument' ? {root: tree} : {}}};
  const {closedRefusal} = await import(`./driver-cdp.js?${tag}`);
  return closedRefusal(7);
}
const el = (nodeName, extra = {}) => ({nodeType: 1, nodeName, attributes: [], children: [], ...extra});
const page = body => ({nodeType: 9, nodeName: '#document', children: [el('HTML', {children: [el('BODY', {children: body})]})]});

test('a closed root holding a frame refuses, also on an element named like the overlay', async () => {
  const fake = el('WEBAGENT-OVERLAY', {shadowRoots: [{nodeType: 11, nodeName: '#document-fragment', shadowRootType: 'closed', children: [el('IFRAME')]}]});
  assert.match(await closedVerdict(page([fake]), 'named'), /closed to the extension/);
});

test('an ordinary page and the overlay\'s own closed root pass', async () => {
  const own = el('WEBAGENT-OVERLAY', {shadowRoots: [{nodeType: 11, nodeName: '#document-fragment', shadowRootType: 'closed',
    children: [el('DIV'), el('BUTTON')]}]});
  const date = el('INPUT', {attributes: ['type', 'date'], shadowRoots: [{nodeType: 11, shadowRootType: 'user-agent', children: [el('DIV')]}]});
  assert.equal(await closedVerdict(page([el('P'), date, own]), 'plain'), null);
});

test('a closed root whose host has a secret field as its own child refuses (shown through a slot)', async () => {
  const host = el('DIV', {children: [el('INPUT', {attributes: ['type', 'password']})],
    shadowRoots: [{nodeType: 11, shadowRootType: 'closed', children: [el('SLOT')]}]});
  assert.match(await closedVerdict(page([host]), 'slot'), /closed to the extension/);
});
