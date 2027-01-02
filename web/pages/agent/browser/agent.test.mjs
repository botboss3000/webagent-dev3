// The agent's half of the worker (agent.js) with a stand-in for the engine: a page is a flat list of
// controls, and `sent` holds what reached it.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createAgent } from './agent.js';
import { createControl } from './control.js';
import { CLOSED, createClosed } from './tabs.js';
import { personProblem } from './sites.js';

const handle = (node) => ({ frame: 1n, documentGeneration: 1n, node: BigInt(node) });

/** controls: { role, name, tag, attributes, form, value }; form: { attributes }. */
function made(controls, { answerYes = async () => {}, open = async () => ({ ok: true }), personProblem = () => null, stopped = () => {} } = {}) {
  const page = { url: 'https://shop.example/', title: 'Shop', sent: [], shown: [] };
  const all = controls.map((control, at) => ({ tag: 'button', attributes: {}, ...control, handle: { ...handle(at + 10), frame: control.frame ?? 1n } }));
  page.fill = (node, value) => { all[node - 10].value = value; };
  const form = { handle: handle(5), tag: 'form', attributes: { method: 'post' } };
  const at = (item) => (item.node === 5n ? form : all.find((control) => control.handle.node === item.node));
  const tree = (control) => ({ handle: control.handle, role: control.role, name: control.name ?? '', value: control.value, properties: [], children: [] });
  const tab = {
    url: () => page.url, title: () => page.title, isDisposed: () => false, frames: () => [{ id: 1n, url: page.url }],
    evaluate: () => JSON.stringify([all.filter(({ value, attributes }) => value && attributes.type === 'password').map(() => ({ type: 'password', autocomplete: '', names: [] })), []]),
    getFullAXTree: ({ root }) => {
      if (root) return { nodes: at(root).shown ? [{ role: 'StaticText', name: at(root).shown }] : [] };
      const top = { handle: handle(1), role: 'RootWebArea', name: '', properties: [], children: all.map((control) => control.handle) };
      return { root: top.handle, nodes: [top, ...all.map(tree)], truncated: false };
    },
    getPartialAXTree: (item) => tree(at(item)),
    nodeAttributes: (item) => Object.entries(at(item).attributes),
    nodeState: (item) => ({ enabled: true, tagName: at(item).tag.toUpperCase() }),
    querySelectorAll: (selector, root) => (selector === 'input, textarea' ? all.filter(({ tag }) => tag === 'input').map((control) => control.handle) : selector === 'form' ? (all.some((control) => control.form) ? [form.handle] : [])
      : root?.node === 5n ? all.filter((control) => control.form).map((control) => control.handle) : []),
    querySelector: () => all.find((control) => control.focused)?.handle,
    scrollIntoView() {}, nodeQuads: () => [], nodeBox: (item) => ({ x: Number(item.node) * 10, y: 0, width: 4, height: 4 }),
    hitTest: (x) => all.find((control) => Number(control.handle.node) * 10 === x - 2)?.handle,
    focusNode: (item) => { for (const control of all) control.focused = control === at(item); return true; },
  };
  const entry = { id: 1, tab, main: 1n, navigating: 0, driver: 'agent', chat: 's', refs: new Map(), frames: new Map(), nextRef: 1, secrets: new Set(), dialogs: [], files: [], left: '', control: null };
  const control = createControl({ tabs: () => [entry] });
  const closed = createClosed();
  const agent = createAgent({
    control, closed, shows: (_, what) => { page.shown.push(what); }, pace: async () => { await page.onPace?.(); }, watched: () => true,
    tabs: () => [entry], newTab() {}, closeTab() {}, show() {}, open, answerYes, inFlight: () => false,
    photograph: async (_, covers) => { page.photos = (page.photos ?? 0) + 1; covers(); await page.onPhoto?.(entry); return { image: 'aW1n', mime: 'image/png', width: 8, height: 6, covers: covers() }; },
    send: (_, tag, val) => { page.sent.push([tag, val]); page.onSend?.(tag, entry); },
    robotCheck: () => false, asksSecret: () => Boolean(page.secret), view: () => ({ width: 800, height: 600 }), personAt: () => -Infinity, personProblem, stopped,
  });
  const act = (args, yes) => agent.run({ call: { session: 's', args, sites: ['shop.example'], blocked: [], ask_sites: false }, yes });
  return { page, entry, agent, act, control, closed, pressed: () => page.sent.filter(([tag]) => tag === 'pointer-down' || tag === 'key-down').length };
}

test('a read numbers the controls, keeps the numbers and leaves a password out', async () => {
  const { act } = made([{ role: 'button', name: 'Next' }, { role: 'textbox', name: 'Password', tag: 'input', attributes: { type: 'password' }, value: 'hunter' }]);
  const { output } = await act({ action: 'read' });
  assert.match(output.text, /\[1\] button "Next"\n\[2\] textbox "Password"/);
  assert.doesNotMatch(output.text, /hunter/);
  assert.equal((await act({ action: 'read' })).output.text, output.text);
  assert.match((await act({ action: 'type', ref: 2, text: 'x' })).error, /never typed/);
});

test('a read past the end of a page that got shorter says so', async () => {
  const { act } = made([{ role: 'button', name: 'Next' }]);
  const { output } = await act({ action: 'read', offset: 12_000 });
  assert.equal(output.text, '');
  assert.match(output.changed, /without offset/);
  assert.equal((await act({ action: 'read' })).output.changed, undefined);
});

test('a risky button is pressed only with the yes for that very button', async () => {
  const { act, page, pressed } = made([{ role: 'button', name: 'Pay now' }]);
  await act({ action: 'read' });
  const { ask } = await act({ action: 'click', ref: 1 });
  assert.match(ask.title, /Pay now/);
  assert.ok((await act({ action: 'click', ref: 1 }, 'another')).ask);
  assert.equal(pressed(), 0);
  assert.equal((await act({ action: 'click', ref: 1 }, ask.mark)).output.clicked, 'Pay now');
  assert.equal(page.sent.filter(([tag]) => tag === 'pointer-down').length, 1);
});

test('in this app, where a draft check only reads, no press asks the person', async () => {
  const { agent, page } = made([{ role: 'button', name: 'Delete' }]);
  const call = (args, view_only) => agent.run({ call: { session: 's', args, sites: ['shop.example', 'app.example'], blocked: [], ask_sites: false, view_only } });
  await call({ action: 'read' });
  assert.ok((await call({ action: 'click', ref: 1 }, 'app.example')).ask, 'another website still asks');
  page.url = 'https://app.example/app?tab=builds';
  await call({ action: 'read' });
  assert.ok((await call({ action: 'click', ref: 1 })).ask, 'and the app without a draft check');
  assert.equal((await call({ action: 'click', ref: 1 }, 'app.example')).output.clicked, 'Delete');
});

test('typing is no way around that question', async () => {
  const { act, pressed } = made([
    { role: 'button', name: 'Pay now' }, { role: 'link', name: 'Delete', tag: 'a' },
    { role: 'combobox', name: 'Pay now', tag: 'button' }, { role: 'textbox', name: 'Pay now', tag: 'div' },
    { role: 'button', name: 'Pay now', tag: 'input', attributes: { type: 'submit' } },
  ]);
  await act({ action: 'read' });
  for (const submit of [false, true]) {
    for (const ref of [1, 2, 3, 5]) assert.match((await act({ action: 'type', ref, text: '', submit })).error, /use click/, String(ref));
    assert.ok((await act({ action: 'type', ref: 4, text: '', submit })).ask, 'a button that calls itself a text box');
  }
  assert.equal(pressed(), 0);
});

test('plain typing does not ask, sending with Enter does', async () => {
  const { act, page, pressed } = made([
    { role: 'textbox', name: 'Comment', tag: 'input' }, { role: 'textbox', name: 'Message', tag: 'div', focused: true },
    { role: 'textbox', name: 'Note', tag: 'textarea' }, { role: 'searchbox', name: 'Search', tag: 'input', attributes: { type: 'search' } },
  ]);
  await act({ action: 'read' });
  for (const ref of [1, 2, 3]) assert.ok((await act({ action: 'type', ref, text: 'hi', submit: true })).ask, String(ref));
  assert.ok((await act({ action: 'press', key: 'Enter' })).ask, 'in an editable box');
  assert.ok((await act({ action: 'press', key: 'Enter', ref: 3 })).ask, 'in a text area');
  assert.equal(pressed(), 0);
  for (const ref of [1, 2, 3]) assert.ok((await act({ action: 'type', ref, text: 'hi' })).output, String(ref));
  assert.ok(page.sent.some(([tag, val]) => tag === 'insert-text' && val === 'hi'));
  assert.equal((await act({ action: 'type', ref: 4, text: 'hi', submit: true })).output.submitted, true);
});

test('a visit away from the agent’s tab is stopped; its frames and the person’s tabs are not', async () => {
  const { agent, act, entry } = made([{ role: 'button', name: 'Next' }]);
  await act({ action: 'read' });
  const visit = (url, frame, from) => { const going = agent.mayVisit(url, from); if (frame) agent.began(entry, frame, url); return going; };
  assert.deepEqual(await visit('https://shop.example/b', 1n), { frame: false });
  assert.equal(await visit('https://away.example/', 1n), null);
  assert.match(entry.left, /away\.example/);
  assert.deepEqual(await visit('https://frame.example/', 2n), { frame: true });
  assert.equal(await visit('https://away.example/c', 0, 'https://shop.example/b'), null, 'a redirect');
  assert.equal(await visit('https://unknown.example/'), null);
  entry.driver = 'person';
  assert.deepEqual(await visit('https://away.example/', 1n), { frame: false });
});

test('the agent may open a new tab at a site of its own chat, whatever the person’s chat allows', async () => {
  let going;
  const { agent, act, entry, page } = made([{ role: 'button', name: 'Next' }], { personProblem: () => ({ reason: 'not_allowed', site: 'shop.example' }) });
  await act({ action: 'read' });
  page.onSend = () => { going ??= Promise.all([agent.mayVisit('https://shop.example/new-tab'), agent.mayVisit('https://away.example/')]); };
  await act({ action: 'click', ref: 1 });
  assert.deepEqual(await going, [{ frame: false }, null]);
  assert.match(entry.left, /away/, 'only the other one is refused');
});

test('the person is kept to the sites of the agent too, and told', async () => {
  const stopped = [];
  const rules = { unrestricted: false, sites: ['shop.example'], blocked: ['bad.example'] };
  const { agent, act, entry } = made([{ role: 'button', name: 'Next' }], {
    personProblem: (url, tab) => personProblem(url, rules, agent.sitesOf(tab)),
    stopped: ({ reason, site }, tab) => stopped.push([reason, site, tab?.id]),
  });
  const visit = (url, frame) => { const going = agent.mayVisit(url); if (frame) agent.began(entry, frame, url); return going; };
  entry.driver = 'person';
  entry.chat = '';
  assert.deepEqual(await visit('https://www.shop.example/a', 1n), { frame: false });
  assert.equal(await visit('https://away.example/', 1n), null);
  assert.deepEqual(await visit('https://frame.example/', 2n), { frame: true }, 'a part of a page may come from elsewhere');
  assert.equal(await visit('https://bad.example/', 2n), null, 'but not from a blocked website');
  assert.equal(await visit('https://new.example/'), null, 'a link that opens a new tab');
  assert.deepEqual(stopped, [['not_allowed', 'away.example', 1], ['not_allowed', 'new.example', undefined]]);
  rules.unrestricted = true;
  assert.deepEqual(await visit('https://away.example/', 1n), { frame: false });
  assert.equal(await visit('https://bad.example/', 1n), null);
  // In a tab of the agent's chat the sites that chat was allowed count as well, but not "any site".
  rules.unrestricted = false;
  entry.chat = 's';
  await act({ action: 'read' });
  entry.driver = 'person';
  await agent.run({ call: { session: 's', args: { action: 'tabs' }, sites: ['*', 'chat.example'], blocked: [], ask_sites: false } });
  assert.deepEqual(await visit('https://chat.example/', 1n), { frame: false });
  assert.equal(await visit('https://away.example/', 1n), null);
});

test('an error after a press, also one the person agreed to, says that something was started', async () => {
  const leave = (entry) => { entry.left = 'away.example is not allowed.'; };
  const clicked = made([{ role: 'button', name: 'Next' }]);
  await clicked.act({ action: 'read' });
  assert.equal((await clicked.act({ action: 'click', ref: 9 })).started, false);
  clicked.page.onSend = (tag, entry) => { if (tag === 'pointer-up') leave(entry); };
  assert.equal((await clicked.act({ action: 'click', ref: 1 })).started, true);

  const asked = made([{ role: 'button', name: 'Next' }], { answerYes: async () => leave(asked.entry) });
  await asked.act({ action: 'read' });
  asked.page.onSend = (tag, entry) => { if (tag === 'pointer-up') entry.dialogs.push({ kind: 'confirm', message: 'Sure?', answered: 'No' }); };
  assert.equal((await asked.act({ action: 'click', ref: 1 })).ask.mark, 'question');
  const { error, started } = await asked.act({ action: 'click', ref: 1 }, 'question');
  assert.match(error, /away\.example/);
  assert.equal(started, true);
});

test('a tab whose page cannot be opened again gives an error, not an empty page', async () => {
  const { act, entry } = made([{ role: 'button', name: 'Next' }], { open: async () => ({ ok: false, reason: 'navigation-failed', problem: 'connect' }) });
  entry.kept = { url: 'https://shop.example/', title: 'Shop', ok: true };
  const { error, started } = await act({ action: 'read' });
  assert.match(error, /could not be opened again \(connect\)/);
  assert.equal(started, false);
  assert.match((await act({ action: 'read', tab: 7 })).error, /may have reached another window/);
});

test('a visit that was stopped before anything came does not pass for the page the tab had', async () => {
  const kept = { url: 'https://shop.example/old', title: 'Old', ok: false };
  const { act, entry } = made([{ role: 'button', name: 'Next' }], { open: async () => ({ ok: false, reason: 'aborted', problem: '' }) });
  entry.kept = kept;
  assert.match((await act({ action: 'navigate', url: 'https://shop.example/new' })).error, /could not be opened/);
  entry.files = [{ name: 'a.pdf', size: 2 }];
  assert.equal((await act({ action: 'navigate', url: 'https://shop.example/a.pdf' })).output.files.length, 1, 'a download');
});

test('a control the person points at gets a number of its own, only for the chat of the tab and in this window', async () => {
  const { act, agent, entry } = made([{ role: 'button', name: 'Next' }, { role: 'paragraph', name: 'Text', tag: 'p' }, { role: 'link', name: 'More', tag: 'a' }]);
  const ref = agent.numberOf(entry, handle(12));
  assert.ok(ref >= 100_000);
  assert.equal(agent.numberOf(entry, handle(12)), ref);
  assert.equal(agent.numberOf(entry, handle(11)), undefined, 'no control');
  assert.ok((await act({ action: 'click', ref })).output);
  await act({ action: 'read' });
  assert.ok((await act({ action: 'click', ref })).output, 'still good after a read');
  assert.ok(agent.numberOf(entry, handle(10)) >= 100_000, 'also when a read gave it a small one');
  // Another window has the same tab, with its own numbers.
  const other = made([{ role: 'button', name: 'Pay' }]);
  await other.act({ action: 'read' });
  assert.match((await other.act({ action: 'click', ref })).error, /read again|not on the page/);
  assert.equal(other.pressed(), 0);
  assert.equal(agent.numberOf({ ...entry, chat: '' }, handle(10)), undefined, 'the person’s tab');
});

test('the agent waits while the person has the tab, and must read again after they give it back', async () => {
  const { act, entry, control, pressed } = made([{ role: 'button', name: 'Next' }, { role: 'textbox', name: 'Name', tag: 'input' }]);
  await act({ action: 'read' });
  control.stepIn(entry, 'act');
  for (const args of [{ action: 'read' }, { action: 'click', ref: 1 }, { action: 'type', ref: 2, text: 'x' }, { action: 'press', key: 'Enter' }, { action: 'scroll' }, { action: 'close' }, { action: 'navigate', url: 'https://shop.example/' }]) {
    assert.deepEqual(await act(args), { held: { tab: 1, by: 'person' } }, args.action);
  }
  assert.equal((await act({ action: 'tabs' })).output.tabs[0].person_has_control, true);
  assert.equal(pressed(), 0);
  control.back(entry);
  for (const args of [{ action: 'click', ref: 1 }, { action: 'press', key: 'Enter' }]) assert.match((await act(args)).error, /Read it again/);
  const [, ref] = /\[(\d+)\] button/.exec((await act({ action: 'read' })).output.text);
  assert.notEqual(ref, '1', 'a number from before never means something again');
  assert.match((await act({ action: 'click', ref: 1 })).error, /read again/);
  assert.ok((await act({ action: 'click', ref: Number(ref) })).output);
});

test('stepping in while the pointer moves stops the press, while typing it stops the rest', async () => {
  const { act, entry, control, page, pressed } = made([{ role: 'button', name: 'Next' }, { role: 'textbox', name: 'Name', tag: 'input' }]);
  await act({ action: 'read' });
  page.onPace = () => control.stepIn(entry, 'act');
  assert.deepEqual(await act({ action: 'click', ref: 1 }), { held: { tab: 1, by: 'person' } });
  assert.equal(pressed(), 0);
  control.back(entry);
  page.onPace = null;
  await act({ action: 'read' });
  page.onPace = () => { if (page.sent.some(([tag]) => tag === 'insert-text')) control.stepIn(entry, 'act'); };
  const { error, started } = await act({ action: 'type', ref: 4, text: 'a long text' });
  assert.match(error, /took control/);
  assert.equal(started, true);
  assert.deepEqual(page.sent.filter(([tag]) => tag === 'insert-text'), [['insert-text', 'a lo']]);
});

test('a scroll that leaves the page where it was says so', async () => {
  const { act, entry, page } = made([{ role: 'button', name: 'Next' }]);
  let at = 0;
  entry.tab.evaluate = (code) => (code.includes('scrollY') ? String(at) : '[[],[]]');
  page.onSend = (tag) => { if (tag === 'wheel') at += 600; };
  const moved = (await act({ action: 'scroll', dy: 600 })).output;
  assert.deepEqual([moved.scroll_y, moved.not_moved], [600, undefined]);
  page.onSend = () => {}; // a list in the middle took it, or the page is at its end
  const stays = (await act({ action: 'scroll', dy: 600 })).output;
  assert.equal(stays.scroll_y, 600);
  assert.match(stays.not_moved, /list or panel/);
  let asked = 0; // too busy to answer before the scroll: it is scrolled all the same
  entry.tab.evaluate = (code) => { if (code.includes('scrollY') && !asked++) throw new Error('timeout'); return code.includes('scrollY') ? '600' : '[[],[]]'; };
  const busy = (await act({ action: 'scroll', dy: 600 })).output;
  assert.deepEqual([busy.scroll_y, busy.not_moved], [600, undefined]);
});

test('scrolling holds the agent only for a moment and voids nothing', async () => {
  const { act, entry } = made([{ role: 'button', name: 'Next' }]);
  await act({ action: 'read' });
  entry.control = { kind: 'scroll', until: Date.now() + 1000 };
  assert.deepEqual(await act({ action: 'click', ref: 1 }), { held: { tab: 1, by: 'scroll' } });
  entry.control.until = Date.now() - 1;
  assert.ok((await act({ action: 'click', ref: 1 })).output);
});

test('text comes in pieces, and never goes on in a field for a secret', async () => {
  const fields = [{ role: 'textbox', name: 'User', tag: 'input' }, { role: 'textbox', name: 'Password', tag: 'input', attributes: { type: 'password' } }];
  const { act, page, entry } = made(fields);
  await act({ action: 'read' });
  assert.ok((await act({ action: 'type', ref: 1, text: 'héllo wörld 👋🏽' })).output);
  assert.equal(page.sent.filter(([tag]) => tag === 'insert-text').map(([, text]) => text).join(''), 'héllo wörld 👋🏽');
  assert.match(page.shown.at(-1).caption, /^Typing into User: héllo/);
  page.sent = [];
  page.onPace = () => { if (page.sent.some(([tag]) => tag === 'insert-text')) entry.tab.focusNode(handle(11)); };
  const { error, started } = await act({ action: 'type', ref: 1, text: 'hunter22' });
  assert.match(error, /took the keyboard away/);
  assert.equal(started, true);
  assert.equal(page.sent.filter(([tag]) => tag === 'insert-text').length, 1);
});

test('a button that turns into another one while the pointer moves asks first', async () => {
  const button = { role: 'button', name: 'Next' };
  const { act, page, entry, pressed } = made([button]);
  await act({ action: 'read' });
  page.onPace = () => { entry.tab.getPartialAXTree = () => ({ role: 'button', name: 'Pay now' }); };
  assert.match((await act({ action: 'click', ref: 1 })).ask.title, /Pay now/);
  assert.equal(pressed(), 0);
  assert.ok(page.shown.some(({ box, spot }) => box && spot), 'the control is pointed out');
});

test('the agent gives the tab to the person, who sees one short line', async () => {
  const { act, entry, control } = made([{ role: 'button', name: 'Next' }]);
  const { output } = await act({ action: 'your_turn', text: ' Sign in\n' + 'x'.repeat(400) });
  assert.match(output.your_turn, /End your turn/);
  assert.equal(entry.control.line.length, 200);
  assert.equal(control.holder(entry), 'person');
  assert.ok((await act({ action: 'read' })).held);
});

test('scrolling holds a text that is under way; it goes on by itself', async () => {
  const { act, entry, page } = made([{ role: 'textbox', name: 'Name', tag: 'input' }]);
  await act({ action: 'read' });
  let once = false;
  page.onPace = () => { if (!once && page.sent.some(([tag]) => tag === 'insert-text')) { once = true; entry.control = { kind: 'scroll', until: Date.now() + 300 }; } };
  const since = Date.now();
  assert.ok((await act({ action: 'type', ref: 1, text: 'a long text' })).output);
  assert.ok(Date.now() - since >= 300);
  assert.equal(page.sent.filter(([tag]) => tag === 'insert-text').map(([, text]) => text).join(''), 'a long text');
});

test('what the person fills in when it is their turn is not read to the agent', async () => {
  const { act, entry, agent, control } = made([{ role: 'textbox', name: 'Word', tag: 'input', value: 'hunter2' }]);
  assert.match((await act({ action: 'read' })).output.text, /hunter2/);
  await act({ action: 'your_turn', text: 'Fill it in' });
  entry.tab.focusNode(handle(10));
  agent.byPerson(entry, 'key-down', () => {});
  control.back(entry);
  const { text } = (await act({ action: 'read' })).output;
  assert.doesNotMatch(text, /hunter2/);
  assert.match(text, /secret field/);
});

test('Yes to a website never repeats a press of the person', async () => {
  const { act, entry, control } = made([{ role: 'button', name: 'Next' }]);
  await act({ action: 'read' });
  await act({ action: 'click', ref: 1 });
  entry.question = { kind: 'confirm', message: 'Sure?' };
  entry.lastPress = { x: 1, y: 1 };
  const got = await act({ action: 'click', ref: 1 }, 'question');
  assert.match(got.error, /Read it again/);
  assert.equal(got.started, false);
  assert.equal(control.holds(entry), false);
});

test('Enter goes to no field the person was not asked about', async () => {
  for (const [attributes, sends] of [[{}, false], [{ type: 'search' }, true]]) {
    const { act, page, entry } = made([{ role: 'searchbox', name: 'Find', tag: 'input', attributes: { type: 'search' } }, { role: attributes.type ? 'searchbox' : 'textbox', name: 'Comment', tag: 'input', attributes, form: !attributes.type }]);
    await act({ action: 'read' });
    page.onPace = () => { if (page.sent.some(([tag]) => tag === 'insert-text')) entry.tab.focusNode(handle(11)); };
    const got = await act({ action: 'type', ref: 1, text: 'a long text', submit: true });
    assert.equal(page.sent.some(([tag, val]) => tag === 'key-down' && val.key === 'Enter'), sends);
    if (sends) assert.equal(got.output.submitted, true);
    else { assert.match(got.error, /Enter was not pressed/); assert.equal(got.started, true); }
  }
});

test('no box of a split code is read to the agent, though the page moves on at the first key', async () => {
  const { act, entry, agent, control } = made([1, 2, 3].map((at) => ({ role: 'textbox', name: 'Box ' + at, tag: 'input', value: '' })));
  await act({ action: 'read' });
  await act({ action: 'your_turn', text: 'Type the code' });
  entry.tab.focusNode(handle(10));
  for (const next of [11, 12, 12]) agent.byPerson(entry, 'key-down', () => entry.tab.focusNode(handle(next)));
  control.back(entry);
  const { text } = (await act({ action: 'read' })).output;
  assert.equal(text.match(/secret field/g).length, 3, text);
});

test('a key that moves on leaves both boxes unread, and a pasted code every box it filled', async () => {
  const boxes = () => made(['City', 'Box 1', 'Box 2', 'Box 3', 'Box 4'].map((name) => ({ role: 'textbox', name, tag: 'input', value: name === 'City' ? 'Paris' : '' })));
  for (const [filled, hidden] of [[[11], 2], [[11, 12, 13, 14], 4]]) {
    const { act, page, entry, agent, control } = boxes();
    await act({ action: 'your_turn', text: 'Type the code' });
    entry.tab.focusNode(handle(11));
    agent.byPerson(entry, 'insert-text', () => { for (const node of filled) page.fill(node, '7'); entry.tab.focusNode(handle(filled.length > 1 ? 14 : 12)); });
    assert.equal(entry.filled, true, 'no picture');
    control.back(entry);
    const { text } = (await act({ action: 'read' })).output;
    assert.equal(text.match(/secret field/g).length, hidden, text);
    assert.doesNotMatch(text, /value="7"/);
    assert.match(text, /Paris/);
    page.fill(10, 'Rome');
    assert.match((await act({ action: 'read' })).output.text, /Rome/, 'what changes later is no secret');
  }
});

test('a page with a field for a secret says that the person gets the tab', async () => {
  const { act, page } = made([{ role: 'button', name: 'Next' }]);
  assert.equal((await act({ action: 'read' })).output.only_the_person, undefined);
  page.secret = true;
  assert.match((await act({ action: 'read' })).output.only_the_person, /your_turn/);
  const framed = made([{ role: 'textbox', name: 'Card number', tag: 'input', value: '', frame: 2n }]);
  assert.match((await framed.act({ action: 'read' })).output.only_the_person, /your_turn/, 'one only the read finds');
});

test('the agent takes a picture of its tab, and none where it may not look', async () => {
  const { act, page } = made([{ role: 'textbox', name: 'Password', tag: 'input', attributes: { type: 'password' } }]);
  const { output } = await act({ action: 'screenshot' });
  assert.deepEqual([output.image, output.mime, output.url, output.tab], ['aW1n', 'image/png', 'https://shop.example/', 1]);
  page.fill(10, 'hunter2');
  const refused = await act({ action: 'screenshot' });
  assert.match(refused.error, /No picture was taken/);
  assert.equal(refused.started, false);
  page.url = 'https://other.example/';
  assert.match((await act({ action: 'screenshot' })).error, /may not use/);
});

test('a page that changes while its picture is taken is checked again', async () => {
  const { act, page } = made([{ role: 'textbox', name: 'Password', tag: 'input', attributes: { type: 'password' } }]);
  page.onPhoto = () => { page.url = 'https://other.example/'; };
  assert.match((await act({ action: 'screenshot' })).error, /may not use/);
  page.url = 'https://shop.example/';
  page.onPhoto = () => page.fill(10, 'hunter2');
  assert.match((await act({ action: 'screenshot' })).error, /No picture was taken/);
});

test('a tab the person has is not pictured, also when they step in meanwhile', async () => {
  const { act, page, entry, control } = made([{ role: 'button', name: 'Next' }]);
  page.onPhoto = () => control.stepIn(entry, 'act');
  assert.deepEqual((await act({ action: 'screenshot' })).held, { tab: 1, by: 'person' });
  page.onPhoto = null;
  assert.deepEqual((await act({ action: 'screenshot' })).held, { tab: 1, by: 'person' });
  assert.equal(page.photos, 1);
  control.back(entry);
  assert.equal((await act({ action: 'screenshot' })).output.image, 'aW1n');
  assert.ok(page.shown.some(({ caption }) => caption === 'Taking a picture of the page'));
});

test('what a read keeps from the agent is in no picture either, also without a read first', async () => {
  for (const control of [{ role: 'textbox', name: 'Password', tag: 'textarea', value: 'words' }, { role: 'textbox', name: 'Verification code', tag: 'div', value: '1234' }]) {
    assert.match((await made([control]).act({ action: 'screenshot' })).error, /filled in/);
  }
  assert.equal((await made([{ role: 'textbox', name: 'City', tag: 'textarea', value: 'Paris' }]).act({ action: 'screenshot' })).output.image, 'aW1n');
});

test('a code field named only "code", and the boxes of a code, are secret; a sudoku is not', async () => {
  const box = (more = {}) => ({ role: 'textbox', name: '', tag: 'input', attributes: { type: 'text', maxlength: '1', ...more } });
  for (const controls of [[{ role: 'textbox', name: 'Enter the code we sent you', tag: 'input', attributes: {} }], [{ role: 'textbox', name: 'Value', tag: 'input', attributes: { name: 'token' } }], Array.from({ length: 6 }, () => box())]) {
    const { act, page } = made(controls);
    const read = await act({ action: 'read' });
    assert.match(read.output.text, /secret field/);
    assert.match((await act({ action: 'type', ref: 1, text: '1' })).error, /never typed/);
    assert.deepEqual(page.sent, []);
  }
  for (const controls of [[{ role: 'textbox', name: 'Code', tag: 'textarea', attributes: { name: 'code' } }], [{ role: 'combobox', name: 'Code', tag: 'select', attributes: { name: 'code' } }], Array.from({ length: 81 }, () => box()), [box(), box(), box()]]) {
    assert.doesNotMatch((await made(controls).act({ action: 'read' })).output.text, /secret field/);
  }
});

test('a closed tab is named with its reason, and every failure with its kind', async () => {
  const { act, closed, entry } = made([{ role: 'button', name: 'Next' }]);
  closed.note({ id: 7, chat: 's', driver: 'agent', tab: { url: () => 'https://shop.example/cart' } }, CLOSED.page());
  const gone = await act({ action: 'read', tab: 7 });
  assert.match(gone.error, /Tab 7 is gone: the page closed itself/);
  assert.equal(gone.kind, 'page_no_tab');
  assert.deepEqual((await act({ action: 'read' })).output.closed_tabs, ['Tab 7 (shop.example) is gone: the page closed itself.']);
  assert.equal((await act({ action: 'read' })).output.closed_tabs, undefined, 'told once');
  assert.equal((await act({ action: 'click', ref: 99 })).kind, 'page_control');
  entry.tab.getFullAXTree = () => { throw new Error('unreachable'); };
  assert.equal((await act({ action: 'read' })).kind, 'page_engine', 'the engine’s own failure is no refusal');
});
