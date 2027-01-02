// Chrome's page driver: the agent's tab is read and acted on with the debugger (DevTools
// Protocol), only through the commands guard.js lists. Input arrives as trusted events, as if
// from the user's own mouse and keyboard.
import {COMMANDS, NO_EFFECT_COMMANDS, addWindow, blockedSite, pinchReach, pinchWay, dialogAnswer, hostOf, overlayGate, frameInputIsPerson,
  INPUT_CHANGED, INPUT_GUARD_LOST, INPUT_NOT_ARMED} from './guard.js';
import {settleLoad} from './settle.js';
import './secret.js';

// The overlay and its take-over signal live in a separate script world, out of the page's reach.
const WORLD = 'webagent-overlay';
const KEYS = {Enter: 13, Tab: 9, Escape: 27, Space: 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39,
  ArrowDown: 40, PageUp: 33, PageDown: 34, Home: 36, End: 35, Backspace: 8};
const INTERACTIVE = new Set(['button', 'link', 'textbox', 'searchbox', 'combobox', 'checkbox', 'radio',
  'menuitem', 'menuitemcheckbox', 'menuitemradio', 'tab', 'option', 'switch', 'slider', 'spinbutton',
  'listbox', 'treeitem']);

// Those a person writes or picks a value in.
const EDITORS = new Set(['textbox', 'searchbox', 'combobox', 'spinbutton', 'listbox']);

// Controls whose items are controls of their own, read as well.
const CONTAINERS = new Set(['listbox']);
const MODAL_NOTE = '(The rest of the page is hidden behind this dialog: it cannot be used until the dialog closes.)';
// Same words as page.js (Firefox).
const COVER_NOTE = '[cover] Something is drawn over the middle of the page and is not marked as a dialog (an ad, a sign-up or consent box); it is listed first and the page behind it follows. Short texts in it marked "may be clickable" may close or answer it.';
const COVER_REST = '[page] The page behind it:';
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const failure = message => new Error(message);

const attached = new Set();
// Dialogs answered in each tab since its last action result (A2).
const dialogs = new Map();
let overlaySource, probeSource, describeSource, testingSource;
// Per tab: the overlay script behind its forbidden-host gate (overlayGate in guard.js).
const gated = new Map();

async function cdp(tabId, method, params = {}) {
  if (!COMMANDS.has(method)) throw failure(`DevTools command ${method} is not allowed`);
  // An input bound to a described element (B4): the guard's window is opened before each event.
  if (method.startsWith('Input.') && guarded.has(tabId)) {
    // An event that lets go of a press (release, touch end, key up) is always sent, so nothing stays
    // held down; the guard cancels its effect where it was refused, and the input stops after it.
    const stop = await guardEvent(tabId, method, params);
    // The release still sent after the guard ended; the guard is closed right after it.
    if (stop) { await sendInput(tabId, method, params); await closeGuard(stop.bound); throw stop.error; }
    const bound = guarded.get(tabId);
    const result = await sendInput(tabId, method, params);
    if (bound) {
      if (/^(mousePressed|touchStart|keyDown|rawKeyDown)$/.test(params.type)) bound.down += 1;
      if (/^(mouseReleased|touchEnd|touchCancel|keyUp)$/.test(params.type)) bound.down = Math.max(0, bound.down - 1);
      bound.sent = true;
    }
    return result;
  }
  // Marked before it is sent (#810): any command not known to leave no effect counts.
  return sendInput(tabId, method, params);
}

function sendInput(tabId, method, params) {
  if (!NO_EFFECT_COMMANDS.has(method)) effect();
  return chrome.debugger.sendCommand({tabId}, method, params);
}

async function detach(tabId) {
  attached.delete(tabId);
  guarded.delete(tabId);
  gated.delete(tabId);
  await chrome.debugger.detach({tabId}).catch(() => {});
}

// After the background restarts (0.18.1), Chrome may still hold this extension's earlier debugger
// link to the tab and refuses a new attach as "another debugger". Chrome takes a command only from
// the extension holding the link, so a harmless allowed command that succeeds shows the link is our
// own; when it fails, the tab belongs to someone else (DevTools, another extension) and stays refused.
async function ownEarlierLink(tabId, error) {
  if (!/^Another debugger is already attached/.test(String(error?.message))) return false;
  return cdp(tabId, 'Page.enable').then(() => true, () => false);
}

async function attach(tabId, blocked = []) {
  if (attached.has(tabId)) return;
  try {
    await chrome.debugger.attach({tabId}, '1.3');
  } catch (error) {
    if (!String(error.message).includes('Already attached') && !await ownEarlierLink(tabId, error)) throw error;
  }
  attached.add(tabId);
  // secret.js first: the overlay asks it what to cover.
  overlaySource ??= (await Promise.all(['secret.js', 'signin-look.js', 'overlay.js'].map(async file => (await fetch(chrome.runtime.getURL(file))).text()))).join('\n');
  probeSource ??= await (await fetch(chrome.runtime.getURL('probe.js'))).text();
  describeSource ??= await (await fetch(chrome.runtime.getURL('describe.js'))).text();
  testingSource ??= await (await fetch(chrome.runtime.getURL('testing.js'))).text();
  await cdp(tabId, 'Page.enable');
  await cdp(tabId, 'Runtime.enable');
  // Only the overlay's own world sees the take-over signal and the overlay controls, so page
  // scripts can neither hand control back nor silence the user's take-over.
  await cdp(tabId, 'Runtime.addBinding', {name: '__webagentUser', executionContextName: WORLD});
  gated.set(tabId, `${overlayGate(blocked)}{\n${overlaySource}\n}`);
  await cdp(tabId, 'Page.addScriptToEvaluateOnNewDocument', {source: gated.get(tabId), worldName: WORLD});
  await inWorld(tabId, gated.get(tabId)).catch(() => {});
  await watchLoadedFrames(tabId);
}

// Child frames already loaded when the tab is attached get their take-over watch now: the
// new-document script reaches only documents loaded after it (the gate gives a frame the watch,
// never the bar). Frames in another process are not in this tree's reach and stay without one.
async function watchLoadedFrames(tabId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree').catch(() => ({}));
  const frames = [];
  const walk = node => { for (const child of node?.childFrames || []) { frames.push(child.frame.id); walk(child); } };
  walk(frameTree);
  for (const frameId of frames) {
    try {
      const {executionContextId} = await cdp(tabId, 'Page.createIsolatedWorld', {frameId, worldName: WORLD});
      await cdp(tabId, 'Runtime.evaluate', {expression: gated.get(tabId), contextId: executionContextId});
    } catch { /* a frame that went away or lives in another process */ }
  }
}

// The overlay world of the tab's current document (created once per document, then reused).
async function world(tabId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  const {executionContextId} = await cdp(tabId, 'Page.createIsolatedWorld',
    {frameId: frameTree.frame.id, worldName: WORLD});
  return executionContextId;
}

// A document that is still loading may replace the world between the two calls: try again.
async function inWorld(tabId, expression, awaitPromise = false) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      return await cdp(tabId, 'Runtime.evaluate', {expression, contextId: await world(tabId), returnByValue: true, awaitPromise});
    } catch (error) {
      if (attempt >= 3 || !/context/i.test(String(error.message))) throw error;
      await sleep(150);
    }
  }
}

// Screenshot (0.12.0): the overlay covers what the agent may not see (overlay.js mask), the
// cover is confirmed, the visible part of the tab is captured, the cover is confirmed again, and
// it is always taken away. Returns {data: base64 PNG} or {refused: why}.
async function shot(tabId, allowed) {
  const call = async (expression, awaitPromise = false) => (await inWorld(tabId, `${gated.get(tabId) ?? ''}\n${expression}`, awaitPromise)).result?.value;
  const rules = JSON.stringify(allowed);
  // Only true means the cover holds; anything else, nothing back included, is a refusal.
  const check = async () => {
    const holds = await call(`window.__webagentOverlay?.masked(${rules})`);
    return holds === true ? null : typeof holds === 'string' ? holds : 'the cover is gone';
  };
  try {
    let wrong = await closedRefusal(tabId);
    if (wrong) return {refused: wrong};
    const put = await call(`window.__webagentOverlay?.mask(${rules}) ?? null`);
    if (!put || put.refused) return {refused: put?.refused || 'the cover cannot be drawn on this page'};
    if (await call('window.__webagentOverlay?.painted()', true) !== true) return {refused: SHOT_HIDDEN};
    wrong = await check();
    if (wrong) return {refused: wrong};
    const {data} = await limited(cdp(tabId, 'Page.captureScreenshot', {format: 'png'}), SHOT_WAIT_MS, SHOT_SLOW);
    wrong = await check() || await closedRefusal(tabId);
    if (wrong) return {refused: wrong};
    return {data, covered: put.boxes, masks: put.rects || []};
  } catch (error) {
    if (error.refusal) return {refused: error.refusal};
    throw error;
  } finally {
    await call('window.__webagentOverlay?.unmask()').catch(() => {});
  }
}

const SHOT_WAIT_MS = 10000;
const SHOT_SLOW = 'the browser did not take the picture within 10 s';
const SHOT_HIDDEN = 'the window is minimised or hidden, so the page is not drawn; ask the person to show it';
const limited = (promise, ms, why) => {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => {
    timer = setTimeout(() => reject(Object.assign(new Error(why), {refusal: why})), ms);
  })])
    .finally(() => clearTimeout(timer));
};

// The overlay's script world cannot see into closed shadow roots, so it cannot cover what they
// hold: a frame or a secret field (secret.js) in one, child frames included, refuses the
// picture. Read with the whole tree (DOM.getDocument, pierce), within SHOT_WAIT_MS; user-agent
// roots do not count. The overlay's own closed root holds neither, so it passes like any other.
// The secret fields of each tab's document so far, by backend node id: one in a closed root stays
// secret too when its page turns it into an ordinary field.
const held = new Map();
function inTree(tabId, root, more = {}) {
  const before = held.get(tabId);
  const ids = before && before.document === root.backendNodeId ? before.ids : new Set();
  held.set(tabId, {document: root.backendNodeId, ids});
  const nodes = globalThis.__webagentSecret.inTree(root, {...more, known: node => ids.has(node.backendNodeId) || Boolean(more.known?.(node))});
  for (const node of nodes) ids.add(node.backendNodeId);
  return nodes;
}
export async function closedRefusal(tabId) {
  const {root} = await limited(cdp(tabId, 'DOM.getDocument', {depth: -1, pierce: true}), SHOT_WAIT_MS,
    'the page is too large to check within 10 s');
  const secrets = inTree(tabId, root);
  const hidden = node => node.nodeType === 1 && (/^(IFRAME|FRAME|OBJECT|EMBED)$/.test(node.nodeName) || secrets.has(node));
  const holds = node => hidden(node) || (node.children || []).some(holds) || (node.shadowRoots || []).some(holds)
    || (node.contentDocument ? holds(node.contentDocument) : false);
  const closed = node => {
    for (const shadow of node.shadowRoots || []) {
      // Its host's own children count too: they may be shown through a slot whose turn or scale
      // inside the closed root cannot be seen.
      if (shadow.shadowRootType === 'closed' && (holds(shadow) || (node.children || []).some(holds))) return true;
      if (closed(shadow)) return true;
    }
    return (node.children || []).some(closed) || (node.contentDocument ? closed(node.contentDocument) : false);
  };
  return closed(root) ? 'part of the page is closed to the extension and holds a frame or a secret field it cannot cover' : null;
}

// The windows in which the agent announced its own input in each tab ('expect'), [from, until]: a
// child frame's input report inside one is the agent's (frameInputIsPerson), any other the person's.
const announced = new Map();
// Marks the call under way as started (core.js effectTracker); set by init.
let effect = () => {};

// The bar makes way (overlay.js clear) before every hit test that decides where input lands
// (frameAt, pointInFrame), so that test sees the page and not the bar. Right before the input it is
// asked again only to confirm it stays put: if it would move there, the check saw another layout,
// and the input is refused instead of sent (0.14.0 review).
const makeWay = async (tabId, rect) => {
  const {result} = await inWorld(tabId, `${gated.get(tabId) ?? ''}\nwindow.__webagentOverlay?.clear(${JSON.stringify(rect)})`)
    .catch(() => ({}));
  return result?.value === true;
};
const OWN_BAR = "the agent's own bar, which had no room to move";
const barStays = async (tabId, rect) => {
  if (await makeWay(tabId, rect)) throw failure(`The agent's own bar had to move after the input was checked; nothing was sent. Try again`);
};
// Whether the node a hit test found is the overlay's own (its host, or inside its closed shadow root).
async function ownOverlay(tabId, backendNodeId) {
  try {
    const {object} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId, executionContextId: await world(tabId)});
    const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: object.objectId, returnByValue: true,
      functionDeclaration: `function(){ for (let n = this; n; n = n.parentNode || n.host) if (n.nodeName === 'WEBAGENT-OVERLAY') return true; return false; }`});
    return result?.value === true;
  } catch {
    const {node} = await cdp(tabId, 'DOM.describeNode', {backendNodeId}).catch(() => ({node: {}}));
    return node.nodeName === 'WEBAGENT-OVERLAY';
  }
}

// Announced again right before real input: aiming into a frame takes many debugger calls after the
// action's first 'expect', and a slow page could outlast it.
// A take-over while the announcement waited (a busy page) stops the input it was for: nothing more
// is sent (0.14.0 audit). Never called between a press and its release, so no button stays down.
const announce = async tabId => {
  await overlay(tabId, 'expect', 800).catch(() => {});
  if (await isPaused?.()) throw failure('The user took over this browser window. Wait until they hand control back, then read the page again.');
};

// The overlay script returns at once where it already runs, so a new world gets it here too.
async function overlay(tabId, method, ...args) {
  // The agent's window starts once the page has run the call (it may wait on a busy page), right
  // before the input that follows; a frame's report says when its input happened.
  if (method === 'expect') {
    // `from` once the page has run it: input from the person while the call waited on a busy page
    // stays theirs. No input of the agent goes out before this returns.
    try { await inWorld(tabId, `${gated.get(tabId) ?? ''}\nwindow.__webagentOverlay?.expect(${JSON.stringify(args[0] ?? 800)})`); }
    finally { const from = Date.now(); announced.set(tabId, addWindow(announced.get(tabId), from, from + (args[0] ?? 800))); }
    return;
  }
  await inWorld(tabId, `${gated.get(tabId) ?? ''}\nwindow.__webagentOverlay?.${method}(${args.map(a => JSON.stringify(a)).join(',')})`);
}

// probe.js in the overlay world (it returns at once where it already runs).
async function probe(tabId, call) {
  const {result} = await inWorld(tabId, `${probeSource}\nwindow.__webagentProbe.${call}`);
  return result?.value ?? null;
}
const watch = tabId => probe(tabId, 'watch()');
const changes = tabId => probe(tabId, 'changes()');

async function evaluate(tabId, expression) {
  const {result} = await cdp(tabId, 'Runtime.evaluate', {expression, returnByValue: true});
  return result.value;
}

// Waits until the tab has loaded (settle.js settleLoad); true once it has. The tab's own status
// counts too: a new tab's first document (about:blank) is complete before the address starts loading.
const waited = new Map();
let isPaused = async () => false;
const LOAD_STATE = `({ready: document.readyState, doc: performance.timeOrigin,
  text: (document.body?.innerText || '').trim().length,
  shape: document.getElementsByTagName('*').length + ':' + (document.body?.innerText || '').length})`;
// The id settle() compares (`from`): the document's time origin.
async function documentId(tabId) {
  return (await inWorld(tabId, 'performance.timeOrigin').catch(() => null))?.result?.value;
}
// Why the tab's page did not load, or null: Chrome shows its own error page (chrome-error://) in
// place of the address, and the frame tree names the address it could not reach.
async function loadError(tabId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  const {unreachableUrl, url = ''} = frameTree.frame;
  if (!unreachableUrl && !url.startsWith('chrome-error:')) return null;
  const code = (await inWorld(tabId, String.raw`(document.body?.innerText || '').match(/\bERR_[A-Z_]+\b/)?.[0] || ''`).catch(() => null))?.result?.value;
  return `it did not load (${code || 'the address could not be reached'})`;
}
function settle(tabId, from) {
  return settleLoad({tab: tabId,
    status: async () => (await chrome.tabs.get(tabId)).status,
    pending: async () => { const t = await chrome.tabs.get(tabId); return !!t.pendingUrl && t.pendingUrl !== t.url; },
    stopped: () => isPaused(),
    state: async () => (await inWorld(tabId, LOAD_STATE)).result?.value ?? null}, waited, from);
}

// The document a tab's refs came from: backend node ids start again on a new document, so a
// ref from a page the tab has left could name a control on the new one.
const readFrom = new Map();
async function documentOf(tabId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  return frameTree.frame.loaderId;
}
async function sameDocument(tabId, ref) {
  if (readFrom.get(tabId) !== await documentOf(tabId)) throw failure(`ref ${ref} is no longer on the page; read again`);
}

const AIM = `function(){ this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
  return window.__webagentProbe.aim(this); }`;

// A control in a child frame of this tab's process (0.13.0): aimed in that frame's own overlay
// world (page scripts cannot reach it), its point moved by where the frame shows its document,
// and taken only when Chrome's own hit test there lands in that same frame, so something in an
// outer page drawn over the frame counts as covering it. Null when the control is in no such frame.
async function pointInFrame(tabId, ref, frameTree) {
  const frames = [];
  const walk = tree => { for (const child of tree.childFrames || []) { frames.push(child.frame.id); walk(child); } };
  walk(frameTree);
  for (const frameId of frames) {
    let contextId, object;
    try {
      ({executionContextId: contextId} = await cdp(tabId, 'Page.createIsolatedWorld', {frameId, worldName: WORLD}));
      ({object} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId: ref, executionContextId: contextId}));
    } catch { continue; }
    if (!object) continue;
    await cdp(tabId, 'Runtime.evaluate', {expression: probeSource, contextId});
    const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: object.objectId, returnByValue: true, functionDeclaration: AIM});
    const aimed = result?.value;
    // A frame this tab reaches but where the control could not be aimed: refused, never the box centre.
    if (!aimed) throw failure(`ref ${ref} could not be aimed at inside its frame; read the page again`);
    // Where the frame element shows its document, in the tab's viewport (DOM.getBoxModel), as four
    // corners clockwise from the top left. Taken only when it is drawn level, the right way round
    // and at its own size in both directions (no scale, skew, rotation or mirroring).
    const {backendNodeId: owner} = await cdp(tabId, 'DOM.getFrameOwner', {frameId});
    const {model} = await cdp(tabId, 'DOM.getBoxModel', {backendNodeId: owner});
    const q = model.content;
    const {result: size} = await cdp(tabId, 'Runtime.evaluate', {expression: '[innerWidth, innerHeight]', contextId, returnByValue: true});
    const [w, h] = size?.value || [0, 0];
    const near = (a, b) => Math.abs(a - b) <= 1;
    const shift = {x: q[0], y: q[1]};
    const rect = aimed.rect && {...aimed.rect, x: aimed.rect.x + shift.x, y: aimed.rect.y + shift.y};
    const level = near(q[1], q[3]) && near(q[5], q[7]) && near(q[0], q[6]) && near(q[2], q[4]);
    if (!level || !near(q[2] - q[0], w) || !near(q[5] - q[1], h)) return {covered: 'a frame drawn at another size', rect};
    if (aimed.x == null) return {...aimed, rect};
    const at = {x: aimed.x + shift.x, y: aimed.y + shift.y, rect};
    await makeWay(tabId, rect);
    const {result: scrolled} = await inWorld(tabId, '[scrollX, scrollY]');
    const [sx, sy] = scrolled?.value || [0, 0];
    const hit = await cdp(tabId, 'DOM.getNodeForLocation', {x: Math.round(at.x + sx), y: Math.round(at.y + sy)});
    if (await ownOverlay(tabId, hit.backendNodeId)) return {covered: OWN_BAR, rect};
    const outer = async () => {
      const {node} = await cdp(tabId, 'DOM.describeNode', {backendNodeId: hit.backendNodeId}).catch(() => ({node: {}}));
      return {covered: `a ${String(node.nodeName || 'element').toLowerCase()} element of an outer page`, rect};
    };
    if (hit.frameId !== frameId) return outer();
    // The node there is the control, inside it, its label, or the inner control aim() chose.
    let reached = false;
    try {
      const {object: there} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId: hit.backendNodeId, executionContextId: contextId});
      const {result: same} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: object.objectId, returnByValue: true,
        arguments: [{objectId: there.objectId}],
        functionDeclaration: `function(hit){ const chosen = window.__webagentProbe.chosen(this);
          const ok = n => n === this || n === chosen || this.contains(n) || chosen.contains(n)
            || [...(this.labels || [])].some(l => l === n || l.contains(n));
          for (let n = hit; n; n = n.parentNode || n.host) if (ok(n)) return true;
          return false; }`});
      reached = same?.value === true;
    } catch { /* not resolvable in this world: not taken */ }
    if (!reached) return {covered: 'something else at the aimed point', rect};
    return at;
  }
  return null;
}

async function point(tabId, ref) {
  await sameDocument(tabId, ref);
  await cdp(tabId, 'DOM.getDocument', {depth: 0});
  // Aimed in the overlay world: a point where the control itself is topmost, or what covers it.
  let object;
  try {
    await probe(tabId, 'changes()');
    ({object} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId: ref, executionContextId: await world(tabId)}));
  } catch { /* a control in a child frame lives in another world: aimed there below */ }
  if (object) {
    // Centred (clear of fixed headers and bottom bars) and instant, so aim() measures the final
    // position on smooth-scrolling pages too; as page.js.
    const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: object.objectId, returnByValue: true, functionDeclaration: AIM});
    if (result.value) return result.value;
  } else {
    const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
    const inFrame = await pointInFrame(tabId, ref, frameTree);
    if (inFrame) return inFrame;
  }
  // A control the overlay worlds do not reach (a frame in another process): aimed at its box.
  // DOM.scrollIntoViewIfNeeded follows the page's smooth scrolling, so it is used only here.
  await cdp(tabId, 'DOM.scrollIntoViewIfNeeded', {backendNodeId: ref}).catch(() => {});
  let model;
  try {
    ({model} = await cdp(tabId, 'DOM.getBoxModel', {backendNodeId: ref}));
  } catch {
    throw failure(`ref ${ref} is no longer on the page; read again`);
  }
  const q = model.border;
  const xs = [q[0], q[2], q[4], q[6]], ys = [q[1], q[3], q[5], q[7]];
  const rect = {x: Math.min(...xs), y: Math.min(...ys), width: Math.max(...xs) - Math.min(...xs),
    height: Math.max(...ys) - Math.min(...ys)};
  return {x: rect.x + rect.width / 2, y: rect.y + rect.height / 2, rect};
}

// The web address of the frame a click at (x, y) would land in: the hit node's own frame, or the
// frame a frame element (iframe, frame, object, embed) shows there. A child frame in another
// process is not in this tab's frame tree; its element's address stands in, and a frame whose
// address cannot be told is refused (cross-site frames run in another process).
const attribute = (node, name) => {
  const list = node.attributes || [];
  for (let i = 0; i + 1 < list.length; i += 2) if (list[i] === name) return list[i + 1];
  return null;
};
async function frameAt(tabId, ref, {x, y}, action = 'click', way = {x, y, width: 1, height: 1}) {
  await makeWay(tabId, way);
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  const urls = new Map();
  const walk = tree => { urls.set(tree.frame.id, tree.frame.url); (tree.childFrames || []).forEach(walk); };
  walk(frameTree);
  const top = frameTree.frame;
  const [noun, verb] = {hover: ['pointer', 'point'], wheel: ['wheel', 'scroll'], touch: ['tap', 'tap'],
    pinch: ['pinch', 'pinch']}[action] || ['click', 'click'];
  const unknown = `The ${noun} would land in a frame whose address cannot be read; the agent does not ${verb} there`;
  // DOM.getNodeForLocation takes document coordinates, the click viewport ones: add the scroll
  // offset (read in the overlay world, out of page scripts' reach).
  const {result: scrolled} = await inWorld(tabId, '[scrollX, scrollY]');
  const [sx, sy] = scrolled?.value || [0, 0];
  const hit = await cdp(tabId, 'DOM.getNodeForLocation', {x: Math.round(x + sx), y: Math.round(y + sy), includeUserAgentShadowDOM: true});
  // Never read the bar as the top page: what lies under it is not known.
  if (await ownOverlay(tabId, hit.backendNodeId)) throw failure(`The ${noun} would land on ${OWN_BAR}; the agent does not ${verb} there`);
  let url = top.url;
  if (hit.frameId && hit.frameId !== top.id) {
    url = urls.get(hit.frameId);
    if (!url) throw failure(unknown);
  }
  const {node} = await cdp(tabId, 'DOM.describeNode', {backendNodeId: hit.backendNodeId});
  if (/^(IFRAME|FRAME|OBJECT|EMBED|FENCEDFRAME|PORTAL)$/.test(node.nodeName || '')) {
    const source = attribute(node, 'src') ?? attribute(node, 'data');
    let shown = node.frameId && urls.get(node.frameId);
    if (!shown && source) { try { shown = new URL(source, url).href; } catch { /* refused below */ } }
    if (!shown) throw failure(unknown);
    url = shown;
  }
  return url;
}

async function click(tabId, ref, {x, y}) {
  await barStays(tabId, {x, y, width: 1, height: 1});
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mouseMoved', x, y});
  // Chrome sends the press only once the page has handled the move, which a busy page may take
  // long over: announced again, so the window is open when the press goes out.
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mousePressed', x, y, button: 'left', clickCount: 1});
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mouseReleased', x, y, button: 'left', clickCount: 1});
}

async function hover(tabId, ref, {x, y}) {
  await barStays(tabId, {x, y, width: 1, height: 1});
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mouseMoved', x, y});
  return {synthetic: false};
}

// The middle of the window, where a wheel without ref turns.
async function middle(tabId) {
  const {width, height} = await evaluate(tabId, '({width: innerWidth, height: innerHeight})');
  return {x: width / 2, y: height / 2};
}

// A wheel turn at the control's point, or the middle of the window without one.
async function wheel(tabId, ref, target, dx, dy) {
  const {x, y} = target || await middle(tabId);
  await barStays(tabId, {x, y, width: 1, height: 1});
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mouseWheel', x, y, deltaX: dx, deltaY: dy});
  await sleep(300);
  return {synthetic: false};
}

// A tap at the control's point (0.13.0): real touch input, which pages also see as pointer and
// mouse events and a click. A touch left down by a failed end is cancelled.
async function touch(tabId, ref, {x, y}) {
  await barStays(tabId, {x, y, width: 1, height: 1});
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
  try {
    await cdp(tabId, 'Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
  } catch (error) {
    await cdp(tabId, 'Input.dispatchTouchEvent', {type: 'touchCancel', touchPoints: []}).catch(() => {});
    throw error;
  }
  return {synthetic: false};
}

// Two fingers pinching at the control's point, or the middle of the window (0.13.0): the page
// sees touch events; the browser's own zoom does not change.
async function pinch(tabId, ref, target, scale) {
  const {x, y} = target || await middle(tabId);
  // Both fingers' whole path (guard.js pinchReach).
  await barStays(tabId, pinchWay({x, y}, scale));
  await announce(tabId);
  await cdp(tabId, 'Input.synthesizePinchGesture', {x, y, scaleFactor: scale, gestureSourceType: 'touch'});
  await sleep(300);
  return {synthetic: false};
}

async function focus(tabId, ref) {
  await sameDocument(tabId, ref);
  await cdp(tabId, 'DOM.focus', {backendNodeId: ref});
}

// A drop-down being typed into: typed text picks the first option it starts, as typing on a
// focused drop-down does. Input.insertText would go to another control.
const choosing = new Map();

async function prepareType(tabId, ref, clear) {
  choosing.delete(tabId);
  await focus(tabId, ref);
  // Resolved in the overlay's world, so page scripts cannot fake the check for a secret field.
  const {object} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId: ref, executionContextId: await world(tabId)});
  // It may select the field's text: an effect (#810).
  effect();
  const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: object.objectId, returnByValue: true,
    functionDeclaration: `function(clear){
      if (clear && typeof this.select === 'function') this.select();
      else if (clear && this.isContentEditable) { const r = document.createRange(); r.selectNodeContents(this);
        const s = getSelection(); s.removeAllRanges(); s.addRange(r); }
      return {select: this.tagName === 'SELECT', secret: window.__webagentSecret ? window.__webagentSecret.of(this) : true}; }`,
    arguments: [{value: clear}]});
  if (result.value?.select) choosing.set(tabId, {objectId: object.objectId, typed: ''});
  return result.value?.secret !== false || Boolean(held.get(tabId)?.ids.has(ref));
}

async function insertText(tabId, text) {
  const select = choosing.get(tabId);
  if (!select) { await announce(tabId); await cdp(tabId, 'Input.insertText', {text}); return; }
  select.typed += text;
  // It may change the drop-down's value: an effect (#810).
  effect();
  const bound = guarded.get(tabId);
  const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: select.objectId, returnByValue: true,
    functionDeclaration: `function(typed, nonce){
      // A bound input (B4): only the described drop-down, checked in the same task as the change.
      if (nonce && window.__webagentDescribe?.marked(nonce) !== this) return 'changed';
      const want = typed.replace(/\\s+/g, ' ').trim().toLowerCase();
      const option = [...this.options].find(o => o.textContent.replace(/\\s+/g, ' ').trim().toLowerCase().startsWith(want));
      if (!option) return false;
      if (!option.selected) { this.value = option.value;
        this.dispatchEvent(new Event('input', {bubbles: true})); this.dispatchEvent(new Event('change', {bubbles: true})); }
      return true; }`,
    arguments: [{value: select.typed}, {value: bound?.nonce ?? null}]});
  if (result.value === 'changed') throw bindRefusal('changed', INPUT_CHANGED);
  if (result.value !== true) throw failure(`No option of this drop-down starts with "${select.typed}"`);
}

async function key(tabId, name) {
  const code = KEYS[name];
  const text = name === 'Enter' ? '\r' : name === 'Space' ? ' ' : undefined;
  const base = {key: name === 'Space' ? ' ' : name, code: name === 'Space' ? 'Space' : name,
    windowsVirtualKeyCode: code, nativeVirtualKeyCode: code};
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchKeyEvent', {type: text ? 'keyDown' : 'rawKeyDown', text, ...base});
  await cdp(tabId, 'Input.dispatchKeyEvent', {type: 'keyUp', ...base});
}

async function scroll(tabId, dy) {
  const {width, height} = await evaluate(tabId, '({width: innerWidth, height: innerHeight})');
  await barStays(tabId, {x: width / 2, y: height / 2, width: 1, height: 1});
  await announce(tabId);
  await cdp(tabId, 'Input.dispatchMouseEvent', {type: 'mouseWheel', x: width / 2, y: height / 2, deltaX: 0, deltaY: dy});
  await sleep(300);
  return evaluate(tabId, 'scrollY');
}

async function navigate(tabId, url) {
  await cdp(tabId, 'Page.navigate', {url});
}

// probe.js's unmarked clickable elements and open modal (shared with Firefox's read), as backend
// node ids: {clickable: Map(id -> name), modal: id or null, extras: [id]}. The elements stay in the
// extension's world (never marked in the page, which would see it), are fetched by index with
// commands guard.js allows already, and are let go of afterwards.
async function marked(tabId) {
  const contextId = await world(tabId);
  const {result} = await cdp(tabId, 'Runtime.evaluate', {contextId, returnByValue: true, expression:
    `${probeSource}\n(() => { const p = window.__webagentProbe; const m = p.modal(); const c = p.clickables();
      const o = m ? null : p.cover();
      window.__webagentMarked = [m?.el || null, ...(m?.extras || []), ...c, o?.el || null, ...(o?.leaves || [])];
      return {extras: m?.extras.length || 0, names: c.map(p.clickableName),
        outer: c.map(el => c.some(other => other !== el && el.contains(other))),
        leaves: (o?.leaves || []).map(p.clickableName)}; })()`});
  const {extras: count = 0, names = [], outer = [], leaves: leafNames = []} = result?.value || {};
  const idOf = async index => {
    const {result: item} = await cdp(tabId, 'Runtime.evaluate', {contextId, expression: `window.__webagentMarked[${index}]`});
    return item?.objectId ? (await cdp(tabId, 'DOM.describeNode', {objectId: item.objectId})).node.backendNodeId : null;
  };
  try {
    const modal = await idOf(0);
    const extras = [];
    for (let i = 1; i <= count; i += 1) extras.push(await idOf(i));
    const clickable = new Map(), nested = new Set();
    for (let i = 0; i < names.length; i += 1) {
      const id = await idOf(1 + count + i);
      if (id == null) continue;
      clickable.set(id, names[i] || '');
      if (outer[i]) nested.add(id);
    }
    const base = 1 + count + names.length;
    const cover = await idOf(base);
    const maybe = new Map();
    for (let i = 0; i < leafNames.length; i += 1) {
      const id = await idOf(base + 1 + i);
      if (id != null) maybe.set(id, leafNames[i] || '');
    }
    return {clickable, nested, modal, extras: extras.filter(id => id != null), cover, maybe};
  } finally {
    await cdp(tabId, 'Runtime.evaluate', {contextId, expression: 'delete window.__webagentMarked'}).catch(() => {});
  }
}

// The fields that hold a secret (secret.js) or did earlier, closed shadow roots and the frames of this
// process included, by backend node id; all elements `seen`, and the `names` of those whose own name
// could repeat what such a field holds. Null when the page cannot be checked.
async function secretFields(tabId) {
  const ids = new Set(), seen = new Set(), names = new Map(), earlier = new Set();
  const {root} = await limited(cdp(tabId, 'DOM.getDocument', {depth: -1, pierce: true}), SHOT_WAIT_MS, 'too large');
  if (!root) return null;
  const contextId = await world(tabId);
  const run = expression => cdp(tabId, 'Runtime.evaluate', {contextId, expression, returnByValue: /length/.test(expression)});
  const {result} = await run('(window.__webagentRemembered = window.__webagentSecret?.remembered() ?? []).length');
  for (let at = 0; at < (Number(result?.value) || 0); at += 1) {
    const {result: item} = await run(`window.__webagentRemembered[${at}]`);
    if (item?.objectId) earlier.add((await cdp(tabId, 'DOM.describeNode', {objectId: item.objectId})).node.backendNodeId);
  }
  if (result?.value) await run('delete window.__webagentRemembered').catch(() => {});
  for (const node of inTree(tabId, root, {known: node => earlier.has(node.backendNodeId), seen: node => seen.add(node.backendNodeId),
    named: (node, name) => names.set(node.backendNodeId, name)})) ids.add(node.backendNodeId);
  return {ids, seen, names};
}

// The page's accessibility tree as text lines; each control is `[ref] role "name"`, where ref
// is its backend node id. A frame's own tree is read where the frame sits; a frame in another
// process (a cross-site frame) shows only its host. `peek` (wait_for) leaves the record of which
// document the latest read's refs came from as it is.
async function read(tabId, {peek = false, blocked = []} = {}) {
  await cdp(tabId, 'Accessibility.enable');
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  // A frame from one of the agent's blocked sites (0.14.0) is named by its host only, never read.
  const frameUrls = new Map();
  const note = tree => { frameUrls.set(tree.frame.id, tree.frame.url); (tree.childFrames || []).forEach(note); };
  note(frameTree);
  const lines = [];
  const names = new Map();
  // The overlay is aria-hidden, yet Chrome can still list its text once the user has clicked
  // in it; its subtree is left out by element.
  let overlayNode = null;
  try {
    const {result} = await cdp(tabId, 'Runtime.evaluate', {expression: 'window.__webagentOverlay?.host', contextId: await world(tabId)});
    if (result.objectId) overlayNode = (await cdp(tabId, 'DOM.describeNode', {objectId: result.objectId})).node.backendNodeId;
  } catch { /* no overlay in this document yet */ }
  const {clickable, nested, modal, extras, cover, maybe} = await marked(tabId)
    .catch(() => ({clickable: new Map(), nested: new Set(), modal: null, extras: [], cover: null, maybe: new Map()}));
  // What a secret field holds is read as dots; on a page that cannot be checked, every field's.
  const secrets = await secretFields(tabId).catch(() => null);
  // A field that came after they were looked up was not checked either.
  const isSecret = id => !secrets || secrets.ids.has(id) || !secrets.seen.has(id);
  let skip = null;
  const walkFrame = async (frameId, depth) => {
    const {nodes} = await cdp(tabId, 'Accessibility.getFullAXTree', frameId ? {frameId} : {});
    const byId = new Map(nodes.map(node => [node.nodeId, node]));
    // Chrome leaves "uninteresting" elements (a bare <p> or <span>) out of this tree and keeps only
    // their text, so a clickable or cover leaf drawn that way is found by its text nodes instead
    // and listed once, in place of its first text (top document only, as marked() is).
    const owners = new Map(), listed = new Set();
    if (!frameId) {
      const have = new Set(nodes.map(node => node.backendDOMNodeId));
      for (const id of [...clickable.keys(), ...maybe.keys()]) {
        if (have.has(id)) continue;
        const {node: element} = await cdp(tabId, 'DOM.describeNode', {backendNodeId: id, depth: -1}).catch(() => ({}));
        const texts = [];
        const collect = item => { if (item.nodeType === 3) texts.push(item.backendNodeId); (item.children || []).forEach(collect); };
        if (element) collect(element);
        for (const text of texts) owners.set(text, id);
      }
    }
    const walk = async (node, depth) => {
      if (!node || depth > 200 || (overlayNode != null && node.backendDOMNodeId === overlayNode)) return;
      if (skip != null && node.backendDOMNodeId === skip) return;
      const owner = owners.get(node.backendDOMNodeId);
      if (owner != null) {
        if (listed.has(owner)) return;
        listed.add(owner);
        node = {backendDOMNodeId: owner};
      }
      const id = node.backendDOMNodeId, role = node.role?.value || '';
      // Chrome names an element after the fields inside it too, with what they hold; on a page that
      // could not be checked no name keeps a digit.
      const named = (node.name?.value || '').replace(/\s+/g, ' ').trim();
      const unsure = !secrets && (INTERACTIVE.has(role) || role === 'heading');
      const name = secrets?.names.get(id) ?? (unsure ? named.replace(/\d/g, '•') : named);
      const state = (node.properties || [])
        .filter(p => ['checked', 'selected', 'expanded', 'disabled', 'focused'].includes(p.name) && p.value?.value)
        .map(p => p.name + (p.value.value === true ? '' : '=' + p.value.value));
      if (secrets?.ids.has(id)) {
        // Whatever role its page gave it: nothing it holds follows, neither as text nor as options.
        if (node.ignored) return;
        const kind = INTERACTIVE.has(role) ? role : 'textbox', value = String(node.value?.value ?? '');
        const dots = '•'.repeat(EDITORS.has(role) && role !== 'listbox' ? value.length : 3);
        names.set(id, `${kind} "${name}"`);
        lines.push(`[${id}] ${kind} "${name}"` + (dots ? ` value="${dots}"` : '') + (state.length ? ` (${state.join(', ')})` : ''));
        return;
      }
      if (maybe.has(node.backendDOMNodeId)) {
        const label = maybe.get(node.backendDOMNodeId);
        names.set(node.backendDOMNodeId, `may be clickable "${label}"`);
        lines.push(`[${node.backendDOMNodeId}] may be clickable "${label}"`);
        return;
      }
      if (clickable.has(node.backendDOMNodeId)) {
        const label = clickable.get(node.backendDOMNodeId);
        names.set(node.backendDOMNodeId, `clickable "${label}"`);
        lines.push(`[${node.backendDOMNodeId}] clickable "${label}"`);
        // Clickables inside it are listed by themselves (CONTAINERS for the same reason).
        if (!nested.has(node.backendDOMNodeId)) return;
        for (const child of node.childIds || []) await walk(byId.get(child), depth + 1);
        return;
      }
      if (!node.ignored) {
        let value = node.value?.value;
        if (value && EDITORS.has(role) && isSecret(node.backendDOMNodeId)) value = '•'.repeat(String(value).length);
        if (INTERACTIVE.has(role) && node.backendDOMNodeId) {
          names.set(node.backendDOMNodeId, `${role} "${name}"`);
          lines.push(`[${node.backendDOMNodeId}] ${role} "${name}"` + (value != null && value !== '' ? ` value="${value}"` : '')
            + (state.length ? ` (${state.join(', ')})` : ''));
        } else if (role === 'heading' && name) {
          // Its text is the name; only the controls inside it (an accordion's button) are kept.
          lines.push('# ' + name);
          const at = lines.length;
          for (const child of node.childIds || []) await walk(byId.get(child), depth + 1);
          lines.splice(at, Infinity, ...lines.slice(at).filter(line => /^\[\d+\] /.test(line)));
          return;
        } else if ((role === 'StaticText' || role === 'image') && name) {
          lines.push(role === 'image' ? `[image] ${name}` : name);
        } else if (role === 'Iframe' && node.backendDOMNodeId && depth < 200) {
          await frameNode(node.backendDOMNodeId, depth);
          return;
        }
        // A heading without a computed name keeps its text in its children; a list of options or
        // a tree lists its items as well.
        if (INTERACTIVE.has(role) && !CONTAINERS.has(role)) return;
      }
      for (const child of node.childIds || []) await walk(byId.get(child), depth + 1);
    };
    // With a modal open only it is read (the top document's own modal; frames read whole).
    const shut = !frameId && modal != null ? nodes.find(node => node.backendDOMNodeId === modal) : null;
    // Something drawn over the page without dialog markup: listed first, the page follows.
    const over = !frameId && !shut && cover != null ? nodes.find(node => node.backendDOMNodeId === cover) : null;
    if (over) {
      lines.push(COVER_NOTE);
      await walk(over, depth);
      lines.push(COVER_REST);
      skip = cover;
    }
    await walk(shut || nodes[0], depth);
    if (shut) {
      // What a dialog opened outside itself (an option list at the end of the page) is read too.
      for (const id of extras) await walk(nodes.find(node => node.backendDOMNodeId === id), depth);
      lines.push(MODAL_NOTE);
    }
  };
  const frameNode = async (backendNodeId, depth) => {
    const {node} = await cdp(tabId, 'DOM.describeNode', {backendNodeId});
    try {
      if (!node.frameId) throw failure('no frame');
      const host = hostOf(frameUrls.get(node.frameId) || '');
      if (blockedSite(host, blocked)) { lines.push(`[frame] ${host} (a site this agent is blocked from)`); return; }
      await walkFrame(node.frameId, depth + 1);
    } catch {
      const source = attribute(node, 'src');
      let host = '';
      try { host = new URL(source, frameTree.frame.url).host; } catch { /* no address */ }
      if (host) lines.push(`[frame] ${host}`);
    }
  };
  await walkFrame(null, 0);
  if (!peek) readFrom.set(tabId, frameTree.frame.loaderId);
  return {lines, names};
}

// ---- Describe and bound input (B4, 0.17.0) ------------------------------------------------

// Per tab: the input guard armed for the input under way, {contextId, nonce} (guard.js inputGuard).
const guarded = new Map();
// Nonces whose guard cancelled an event, as its signal told (the page may be gone when asked).
const cancelled = new Set();
const bindRefusal = (answer, message) => Object.assign(failure(message), {answer});

// The element a describe or a bound input aims at, as an object in the overlay world of its own
// frame: {object, contextId}, or {cross: true} for one in a frame of another process (or a frame
// the overlay may not run in), whose events the guard cannot see. `target`: {ref}, {x, y} (window
// point) or {focused: true}.
async function targetIn(tabId, target) {
  let backendNodeId, covered = false;
  if (target.ref != null) {
    await sameDocument(tabId, target.ref);
    backendNodeId = target.ref;
  } else if (target.focused) {
    const found = await focusedNode(tabId);
    if (found.cross) return found;
    backendNodeId = found.backendNodeId;
  } else {
    const {result: scrolled} = await inWorld(tabId, '[scrollX, scrollY]');
    const [sx, sy] = scrolled?.value || [0, 0];
    const hit = await cdp(tabId, 'DOM.getNodeForLocation', {x: Math.round(target.x + sx), y: Math.round(target.y + sy)});
    if (await ownOverlay(tabId, hit.backendNodeId)) return {cross: false, covered: true, none: true};
    backendNodeId = hit.backendNodeId;
    const {node} = await cdp(tabId, 'DOM.describeNode', {backendNodeId}).catch(() => ({node: {}}));
    // A frame element whose document is not in this process's reach.
    if (/^(IFRAME|FRAME|OBJECT|EMBED|FENCEDFRAME|PORTAL)$/.test(node.nodeName || '')) {
      const inner = node.frameId && await contextOf(tabId, node.frameId);
      if (!inner) return {cross: true};
    }
  }
  const own = await ownWorld(tabId, backendNodeId);
  return own ? {...own, covered} : {cross: true};
}

// The overlay world of a frame, with describe.js in it; null when the frame is not reachable.
async function contextOf(tabId, frameId) {
  try {
    const {executionContextId: contextId} = await cdp(tabId, 'Page.createIsolatedWorld', {frameId, worldName: WORLD});
    await cdp(tabId, 'Runtime.evaluate', {expression: describeSource, contextId});
    return contextId;
  } catch {
    return null;
  }
}

// The node resolved in the overlay world of the frame it belongs to (the top document's first).
async function ownWorld(tabId, backendNodeId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  const frames = [frameTree.frame.id];
  const walk = tree => { for (const child of tree.childFrames || []) { frames.push(child.frame.id); walk(child); } };
  walk(frameTree);
  for (const frameId of frames) {
    const contextId = await contextOf(tabId, frameId);
    if (!contextId) continue;
    try {
      const {object} = await cdp(tabId, 'DOM.resolveNode', {backendNodeId, executionContextId: contextId});
      if (object?.objectId) return {object, contextId};
    } catch { /* the node lives in another frame */ }
  }
  return null;
}

// The focused element: the innermost frame of this process whose document has focus, or a frame of
// another process when the focus is inside one.
async function focusedNode(tabId) {
  const {frameTree} = await cdp(tabId, 'Page.getFrameTree');
  const frames = [];
  const walk = (tree, depth) => { frames.push([tree.frame.id, depth]); for (const child of tree.childFrames || []) walk(child, depth + 1); };
  walk(frameTree, 0);
  frames.sort((a, b) => b[1] - a[1]);
  for (const [frameId] of frames) {
    const contextId = await contextOf(tabId, frameId);
    if (!contextId) continue;
    const {result} = await cdp(tabId, 'Runtime.evaluate', {contextId, expression: `(() => {
      if (!document.hasFocus() && window !== window.top) return null;
      let a = document.activeElement; while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;
      return a; })()`}).catch(() => ({}));
    if (!result?.objectId) continue;
    const {node} = await cdp(tabId, 'DOM.describeNode', {objectId: result.objectId});
    // The top document's focus on a frame element whose inside was not found above: another process.
    if (/^(IFRAME|FRAME|OBJECT|EMBED|FENCEDFRAME|PORTAL)$/.test(node.nodeName || '')) return {cross: true};
    return {backendNodeId: node.backendNodeId};
  }
  return {cross: true};
}

const DESCRIBE = `function(nonce, extra){ return window.__webagentDescribe.describe(this, nonce, extra); }`;
const RECHECK = `function(nonce, extra, withNearby){ return window.__webagentDescribe.recheck(this, nonce, extra, withNearby); }`;

// What the target would hit (describe.js), with the input's own reach: covered (the aim found
// something over it, or the agent's bar), and a frame of another process, which cannot be guarded.
// `extra`: {tab, top, covered}.
async function describe(tabId, target, nonce, extra) {
  const found = await targetIn(tabId, target);
  if (found.cross || found.none) {
    // Nothing of such a frame is read; the input it would need is refused (bind), so the person does it.
    return {description: {armable: false, covered: !!(extra.covered || found.covered), cross_origin_frame: !!found.cross},
      digest: null, digest_nearby: null};
  }
  const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: found.object.objectId, returnByValue: true,
    functionDeclaration: DESCRIBE, arguments: [{value: nonce}, {value: {...extra, covered: !!(extra.covered || found.covered)}}]});
  if (!result?.value) throw failure('The target could not be described; read the page again');
  return result.value;
}

// The bound input's own check, last before it (B4): the same element as described, with the same
// digest, then the guard armed in its frame. Refused with nothing sent otherwise.
async function bind(tabId, target, expect, extra) {
  // A binding left from the same action (type and press bind twice) is closed in the page as well.
  await unbind(tabId);
  const found = await targetIn(tabId, target);
  if (found.cross || found.none) throw bindRefusal('not_armed', INPUT_NOT_ARMED);
  const {result} = await cdp(tabId, 'Runtime.callFunctionOn', {objectId: found.object.objectId, returnByValue: true,
    functionDeclaration: RECHECK, arguments: [{value: expect.nonce}, {value: extra}, {value: expect.with_nearby === true}]});
  const fresh = result?.value;
  if (!fresh?.same || fresh.digest !== expect.digest) throw bindRefusal('changed', INPUT_CHANGED);
  const {result: armed} = await cdp(tabId, 'Runtime.evaluate', {contextId: found.contextId, returnByValue: true,
    expression: `window.__webagentArm?.arm(${JSON.stringify(expect.nonce)}, ${JSON.stringify(fresh.plain)}, ${JSON.stringify(extra)}, ${JSON.stringify(fresh.address)}) ?? 'not_armed'`});
  if (armed?.value === 'changed') throw bindRefusal('changed', INPUT_CHANGED);
  if (armed?.value !== 'armed') throw bindRefusal('not_armed', INPUT_NOT_ARMED);
  guarded.set(tabId, {tabId, contextId: found.contextId, nonce: expect.nonce, objectId: found.object.objectId, down: 0, sent: false});
}

// The bound input is over: 'done', 'changed' when the guard cancelled one of its events ('pressed' when
// that came after its press reached the element), or 'person'.
async function unbind(tabId) {
  const bound = guarded.get(tabId);
  guarded.delete(tabId);
  if (!bound) return 'done';
  const {result} = await cdp(tabId, 'Runtime.evaluate', {contextId: bound.contextId, returnByValue: true,
    expression: `window.__webagentArm?.done(${JSON.stringify(bound.nonce)}) ?? 'not_armed'`}).catch(() => ({}));
  const signalled = cancelled.delete(bound.nonce);
  if (result?.value === 'pressed') return 'pressed';
  if (signalled || result?.value === 'changed') return 'changed';
  // The person's own input during it; otherwise done (the page may have left with the input).
  return result?.value === 'person' ? 'person' : 'done';
}

// Before each event of a bound input: the guard's window opened. An event that ends a press already
// sent (release, touch end, key up) still goes after a cancelled one, so nothing stays held down;
// the guard cancels it too. A person's own input meanwhile stops the input as a take-over does.
// Returns the error to stop with once this ending event is sent; throws when nothing is to be sent.
async function guardEvent(tabId, method, params) {
  const bound = guarded.get(tabId);
  const {result} = await cdp(tabId, 'Runtime.evaluate', {contextId: bound.contextId, returnByValue: true,
    expression: `window.__webagentArm?.push(${JSON.stringify(bound.nonce)}) ?? 'not_armed'`}).catch(() => ({}));
  const state = result?.value;
  if (state === 'armed') return null;
  const ending = bound.down > 0 && ['mouseReleased', 'touchEnd', 'touchCancel', 'keyUp'].includes(params.type);
  if (state === 'changed') { if (ending) return null; throw bindRefusal('changed', INPUT_CHANGED); }
  guarded.delete(tabId);
  const stop = state === 'person'
    ? failure('The user took over this browser window. Wait until they hand control back, then read the page again.')
    : bindRefusal('not_armed', bound.sent ? INPUT_GUARD_LOST : INPUT_NOT_ARMED);
  if (ending) return {error: stop, bound};
  await closeGuard(bound);
  throw stop;
}

// The page's guard closed for a binding the driver dropped, so its window judges nothing later.
async function closeGuard(bound) {
  await cdp(bound.tabId, 'Runtime.evaluate', {contextId: bound.contextId, returnByValue: true,
    expression: `window.__webagentArm?.done(${JSON.stringify(bound.nonce)}) ?? 'not_armed'`}).catch(() => {});
}

// browser_test's read-only tools (testing.js) in the overlay world of the tab's top document, beside
// probe.js and describe.js (whose shownText names elements). Arguments go in as JSON.
async function test(tabId, name, args) {
  const call = `${probeSource}\n${describeSource}\n${testingSource}\nwindow.__webagentTest.${name}(...${JSON.stringify(args)})`;
  const {result, exceptionDetails} = await inWorld(tabId, call, true);
  if (exceptionDetails) throw new Error(`The page did not answer: ${String(exceptionDetails.exception?.description || exceptionDetails.text).slice(0, 200)}`);
  return result.value;
}

// browser_test's page settings (0.18.0): a state from guard.js emulationOf, or null to clear them
// all. Chrome drops them by itself when the debugger detaches. Each command has EMULATE_MS (0.18.1): a
// take-over or an undo never hangs on one that does not answer. Chrome's own answer that the debugger
// is not attached is marked `detached` (the settings went with it); any other error stays an error.
const EMULATE_MS = 5000;
const EMULATE_SLOW = 'a page setting command did not answer in 5 s';
async function emulate(tabId, settings) {
  effect();
  const send = async command => {
    try {
      await limited(command, EMULATE_MS, EMULATE_SLOW);
    } catch (error) {
      if (/^Debugger is not attached to the tab with id: \d+\.?$/.test(String(error?.message))) throw Object.assign(new Error('not attached'), {detached: true});
      throw Object.assign(new Error(String(error?.message || error)), {timedOut: error?.refusal === EMULATE_SLOW});
    }
  };
  if (settings?.metrics) await send(cdp(tabId, 'Emulation.setDeviceMetricsOverride', settings.metrics));
  else await send(cdp(tabId, 'Emulation.clearDeviceMetricsOverride'));
  await send(cdp(tabId, 'Emulation.setTouchEmulationEnabled', {enabled: !!settings?.touch, maxTouchPoints: settings?.touch ? 5 : 1}));
  await send(cdp(tabId, 'Emulation.setEmulatedMedia', {features: settings?.media || [{name: 'prefers-color-scheme', value: ''}, {name: 'prefers-reduced-motion', value: ''}]}));
}

export const driver = {
  name: 'Chrome',
  init({userSignal, paused, markEffect}) {
    isPaused = paused;
    if (markEffect) effect = markEffect;
    chrome.debugger.onDetach.addListener(source => attached.delete(source.tabId));
    chrome.tabs.onRemoved.addListener(tabId => {
      attached.delete(tabId); guarded.delete(tabId); readFrom.delete(tabId); waited.delete(tabId); choosing.delete(tabId); held.delete(tabId); dialogs.delete(tabId);
    });
    chrome.debugger.onEvent.addListener(async (source, method, params) => {
      if (method === 'Page.javascriptDialogOpening') {
        // Only the agent's own tabs are attached. During a take-over the dialog is the person's.
        if (!attached.has(source.tabId) || await paused()) return;
        const {accept, record} = dialogAnswer(params.type, params.message, params.url);
        await cdp(source.tabId, 'Page.handleJavaScriptDialog', {accept}).catch(() => {});
        dialogs.set(source.tabId, [...dialogs.get(source.tabId) || [], record].slice(-5));
        return;
      }
      if (method !== 'Runtime.bindingCalled' || params.name !== '__webagentUser') return;
      // The input guard cancelled an event of a bound input (B4); not the person's take-over.
      if (String(params.payload).startsWith('guard-changed:')) {
        cancelled.add(String(params.payload).slice('guard-changed:'.length));
        while (cancelled.size > 50) cancelled.delete(cancelled.values().next().value);
        return;
      }
      if (String(params.payload).startsWith('frame-input:')) {
        if (frameInputIsPerson(params.payload, announced.get(source.tabId))) userSignal(source.tabId, 'took-over');
        return;
      }
      userSignal(source.tabId, params.payload);
    });
  },
  // Chrome tells the opener of every new tab, popup windows included (core.js adopts them).
  takePopups: async () => 0,
  // The dialogs answered in the tab since the last call, then forgotten.
  takeDialogs(tabId) {
    const taken = dialogs.get(tabId) || [];
    dialogs.delete(tabId);
    return taken;
  },
  attached: tabId => attached.has(tabId),
  describe, bind, unbind,
  attach, detach, overlay, settle, loadError, documentId, watch, changes, navigate, read, point, frameAt, click, hover, wheel, touch, pinch, focus,
  scrollY: tabId => evaluate(tabId, 'scrollY'), middle, prepareType, insertText, key, scroll, shot, test, emulate,
};
