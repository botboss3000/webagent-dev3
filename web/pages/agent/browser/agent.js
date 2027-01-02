// The agent's side of the browser, inside its worker (docs/browser-page.md, "The agent in this
// browser"): reading a page as numbered controls, and pressing and typing by those numbers. The
// website rules hold here, at every action and before a page is left; agent-link.js brings the
// calls and asks the person.
import { inUse } from './tabs.js';
import { POINTED } from './control.js';
import { toCover } from './screenshot.js';
import { isRow, isSecret, oneSign, reasonToAsk, said, siteName, siteProblem } from './agent-rules.js';

const MAX_NODES = 6000;
const MAX_LINES = 4000;
/** Characters of one read; the rest follows with `offset`. */
const PART = 12_000;
const WAIT_429 = 30_000;
/** How long a page the person just used stays in view when the agent acts in another. */
const PERSON_MS = 10_000;

const SKIP = new Set(['row', 'cell', 'gridcell', 'rowgroup', 'table', 'LayoutTable', 'LayoutTableRow', 'LayoutTableCell', 'generic', 'none', 'presentation', 'InlineTextBox', 'LineBreak', 'StaticText', 'text', 'RootWebArea', 'document']);
const CONTROLS = new Set(['link', 'button', 'textbox', 'searchbox', 'combobox', 'checkbox', 'radio', 'switch', 'slider', 'spinbutton', 'tab', 'menuitem', 'option', 'menuitemcheckbox', 'menuitemradio', 'treeitem', 'listbox', 'DisclosureTriangle']);
const FLAGS = new Set(['checked', 'disabled', 'expanded', 'selected', 'focused', 'required']);
const EDITORS = new Set(['textbox', 'searchbox', 'combobox', 'spinbutton']);
const PRESSES = { Tab: ['Tab'], 'Shift+Tab': ['Tab', 8], Enter: ['Enter'], Escape: ['Escape'], Space: [' '], ArrowUp: ['ArrowUp'], ArrowDown: ['ArrowDown'], ArrowLeft: ['ArrowLeft'], ArrowRight: ['ArrowRight'], Home: ['Home'], End: ['End'], PageUp: ['PageUp'], PageDown: ['PageDown'] };

const bare = (url) => url.split('#')[0];
const blank = (url) => !url || url === 'about:blank';
const later = (ms) => new Promise((done) => { setTimeout(done, ms); });
const clean = (text) => String(text ?? '').replace(/\s+/g, ' ').trim().slice(0, 200);
const isText = (role) => /text$/i.test(role) && !CONTROLS.has(role);
export const sameNode = (a, b) => a.node === b.node && a.frame === b.frame && a.documentGeneration === b.documentGeneration;
const idOf = (handle) => `${handle.frame}:${handle.documentGeneration}:${handle.node}`;

/** `kind` names the cause where no text of a page may go: the app's issue list. The server knows the same ones (page.rs `TROUBLES`). */
const refuse = (text, kind = 'page_refused') => Object.assign(new Error(text), { kind });
/** How long the agent's pointer takes to get somewhere (browser.css), and a control is shown before it is pressed. */
const MOVE_MS = 400;
/** Typing goes in pieces, so the person can follow it and step in: at most this many, each of at least four characters. */
/** A text under way waits at most this long for somebody who scrolls: other calls wait behind it. */
const CALM_MS = 20_000;
const PIECES = 150;
const PIECE_MS = 25;
const USED = 'The person used this page after you last read it. Read it again before you act on it.';
const TOOK = 'The person took control of this tab while this was being done, so it may be done only in part. Your next call waits for them; then read the page again first.';
/** How long a tab whose agent asked the person something is kept for the answer. */
const ASKED_MS = 120_000;

/**
 * The agent in the browser of worker.js, which hands over: `tabs()`, `newTab()`, `closeTab(entry)`,
 * `show(entry)`, `open(entry, url)`, `send(entry, tag, val)`, `answerYes(question)`,
 * `photograph(entry, covers)`, `inFlight(entry)`, `robotCheck(tab)`, `view()`, `personAt()`, when the person last pressed or
 * typed, `personProblem(url, entry)`, why they may not open an address in a tab, and `stopped(problem, entry)`, which tells them so.
 * `closed` is tabs.js `createClosed()`; `control` is control.js; `shows(entry, what)`, `pace(entry, ms)` and `watched(entry)` let the person follow what is done (overlay.js).
 */
export function createAgent(host) {
  /** The rules of each chat: { sites, blocked, agreed, viewOnly }, from its newest call. */
  const rules = new Map();
  /** The tab each chat works in. */
  const current = new Map();
  /** Websites that asked for fewer requests, and until when. */
  const tired = new Map();
  /** The tab an action runs in, to blame for a visit nothing else explains. */
  let acting = null;
  /** Whether the running call already pressed or typed something. */
  let touched = false;

  // ── Websites ──
  const rulesOf = (entry) => rules.get(entry.chat) ?? { sites: [], blocked: [] };
  /** Why a press needs the person's yes, or ''. Not in this app while the agent checks its own draft: the
   *  sign-in there only reads, and the server refuses everything else. */
  const reasonFor = (entry, about, enter) => {
    const only = rulesOf(entry).viewOnly;
    return only && siteName(entry.tab.url()) === only ? '' : reasonToAsk(about, enter);
  };
  const problemAt = (entry, url) => siteProblem(url, rulesOf(entry));
  /** Where a tab is, or was before the app was reloaded. */
  const placeAt = (entry) => entry.kept?.url ?? entry.tab.url();

  // A visit is stopped before it is sent. The engine says which frame a visit belongs to just after
  // asking for it, so the request waits for that. A frame inside an allowed page may load unless it
  // is blocked; the page itself may not leave. Unknown counts as leaving.
  const begun = new Map();
  const waiting = new Set();
  function began(entry, frame, address) {
    const url = bare(address);
    const place = { entry, main: frame === entry.main };
    begun.delete(url);
    begun.set(url, place);
    if (begun.size > 200) begun.delete(begun.keys().next().value);
    for (const item of [...waiting]) if (item.url === url) item.done(place);
  }
  function placeOf(url) {
    return new Promise((done) => {
      const item = { url, done: (place) => { clearTimeout(timer); waiting.delete(item); done(place); } };
      const timer = setTimeout(() => item.done(null), 400);
      waiting.add(item);
    });
  }

  /** Why the person may not be led to `url` in the tab `entry` (or an unknown one), or null. */
  const personProblemAt = (entry, url) => host.personProblem(url, entry);

  /**
   * Whether the visit to `address`, reached from `from` by a redirect, may be sent: { frame }, or null. The
   * agent keeps to the sites of its call, the person to those of the agent (sites.js).
   */
  async function mayVisit(address, from) {
    const url = bare(address);
    const during = acting; // the call may end while this waits
    // A redirect belongs to the visit that led to it.
    const led = from && begun.get(bare(from));
    if (led) begun.set(url, led);
    const mine = host.tabs().filter((entry) => entry.driver === 'agent');
    if (!mine.some((entry) => problemAt(entry, url)) && !personProblemAt(null, url)) return { frame: false };
    const opening = host.tabs().find((entry) => entry.driver === 'person' && entry.opening === url);
    const place = led || (opening && { entry: opening, main: true }) || await placeOf(url);
    // A press of the agent can open a tab whose first visit nothing names yet, and its chat may allow
    // more than the one the person is in.
    if (!place && during && !problemAt(during, url)) return { frame: false };
    // So can one of the person.
    const person = place ? place.entry.driver !== 'agent' : !during && (!mine.length || performance.now() - host.personAt() < 2000);
    const entry = place?.entry ?? during;
    const problem = person ? personProblemAt(entry, url) : entry && problemAt(entry, url);
    if (place && !place.main && problem?.reason !== 'blocked') return { frame: true };
    if (!problem && (place || person)) return { frame: false };
    if (person) { if (!place || place.main) host.stopped(problem, entry); }
    else if (entry && (!place || place.main)) entry.left = problem?.text ?? `${siteName(url) || 'An address'} is not allowed.`;
    return null;
  }

  // ── Reading ──
  const frameUrl = (entry, frame) => entry.tab.frames().find((item) => item.id === frame)?.url ?? '';
  /** Whether what a frame shows may be read and pressed; one without an address belongs to its page. */
  function frameAllowed(entry, frame) {
    if (frame === entry.main) return true;
    const url = frameUrl(entry, frame);
    return !siteName(url) ? /^(about:|$)/.test(url) : !problemAt(entry, url);
  }
  const attributes = (tab, handle) => Object.fromEntries(tab.nodeAttributes(handle));

  const treeOf = ({ tab }) => tab.getFullAXTree({ maxNodes: MAX_NODES, includeText: true, includeIgnored: false, includeFrames: true });
  /** The nodes of a tree → its fields for one sign, in each frame; where there are too many for a code, in each form of the page. */
  const signs = new WeakMap();
  function inRow(entry, handle, nodes) {
    if (!signs.has(nodes)) {
      const counts = new Map();
      for (const item of nodes) if (EDITORS.has(item.role) && oneSign(attributes(entry.tab, item.handle))) counts.set(item.handle.frame, (counts.get(item.handle.frame) ?? 0) + 1);
      signs.set(nodes, counts);
    }
    const count = signs.get(nodes).get(handle.frame) ?? 0;
    if (count <= 16 || handle.frame !== entry.main) return isRow(count);
    const shown = new Set(nodes.map((item) => idOf(item.handle)));
    return entry.tab.querySelectorAll('form').some((form) => {
      const boxes = entry.tab.querySelectorAll('input', form).filter((box) => shown.has(idOf(box)) && oneSign(attributes(entry.tab, box)));
      return isRow(boxes.length) && boxes.some((box) => sameNode(box, handle));
    });
  }
  /** Whether a field holds a secret, also after its page turned it into an ordinary one. `nodes`: those of the page's tree, when at hand. */
  function secret(entry, handle, name = '', nodes = null) {
    const id = idOf(handle);
    if (entry.secrets.has(id)) return true;
    const its = attributes(entry.tab, handle);
    const names = [its.name, its.id, its.placeholder, name].filter(Boolean);
    const line = entry.tab.nodeState(handle).tagName.toLowerCase() === 'input';
    if (!isSecret({ type: (its.type || '').toLowerCase(), autocomplete: its.autocomplete || '', hint: names.join(' '), names: line ? names : [], boxed: line && oneSign(its) && inRow(entry, handle, nodes ?? treeOf(entry).nodes) })) return false;
    entry.secrets.add(id);
    return true;
  }

  /** The page as short lines; every control gets a number it keeps while the page stays. */
  function read(entry) {
    const { nodes, root, truncated } = treeOf(entry);
    const byId = new Map(nodes.map((item) => [idOf(item.handle), item]));
    const numbers = new Map([...entry.refs].map(([ref, handle]) => [idOf(handle), ref]));
    const refs = new Map();
    const frames = new Map();
    const lines = [];
    let cut = truncated;
    entry.asks = false;
    const say = (depth, text) => { if (lines.length < MAX_LINES) lines.push('  '.repeat(depth) + text); else cut = true; };
    const walk = (handle, depth, above) => {
      const item = byId.get(idOf(handle));
      if (!item) return;
      const name = (item.name || '').replace(/\s+/g, ' ').trim();
      let deeper = depth;
      let last = above;
      if (CONTROLS.has(item.role)) {
        const id = idOf(item.handle);
        const ref = numbers.get(id) ?? entry.nextRef++;
        refs.set(ref, item.handle);
        // Filled in since the person typed the secret they were asked for: a pasted code fills every box at once.
        if (entry.before?.has(id) && entry.before.get(id) !== (item.value || '')) entry.secrets.add(id);
        const hidden = EDITORS.has(item.role) && secret(entry, item.handle, name, nodes);
        const value = hidden ? ' (a secret field; only the person fills it in)' : item.value ? ` value="${item.value.slice(0, 120)}"` : '';
        const flags = item.properties.filter(({ name: flag, value: its }) => FLAGS.has(flag) && [true, 'true', 'mixed'].includes(its.val)).map((its) => its.name);
        say(depth, `[${ref}] ${item.role} "${name.slice(0, 160)}"${value}${flags.length ? ` (${flags.join(', ')})` : ''}`);
        if (hidden && !item.value && item.handle.frame !== entry.main && entry.tab.nodeBox(frames.get(item.handle.frame))?.height > 0) entry.asks = true; // the page cannot be asked about a frame of another website
        if (hidden) return;
        deeper++;
        last = name;
      } else if (name && !above.includes(name)) {
        if (isText(item.role)) say(depth, name.slice(0, 1000));
        else if (!SKIP.has(item.role)) { say(depth, `${item.role}: ${name.slice(0, 400)}`); deeper++; last = name; }
      }
      for (const child of item.children) {
        if (child.frame !== handle.frame) {
          if (!frameAllowed(entry, child.frame)) { say(deeper, '(a part of the page from a website that is not allowed is left out)'); continue; }
          frames.set(child.frame, handle);
        }
        walk(child, deeper, last);
      }
    };
    if (root) walk(root, 0, '');
    entry.before = null;
    entry.refs = refs;
    entry.frames = frames;
    if (cut) lines.push('(the page goes on; this is as much as can be read of it)');
    return lines.join('\n');
  }

  // ── Finding a control again ──
  function find(entry, ref) {
    const handle = entry.refs.get(Number(ref));
    if (!handle) throw refuse(`ref ${ref} is not on the page as last read; read again.`, 'page_control');
    return handle;
  }

  /** Where to press a control, and its `box`. Refuses when something else covers it, instead of pressing that. */
  function aim(entry, ref, handle = find(entry, ref)) {
    const { tab } = entry;
    // A control inside frames counts its position from its own frame, so each frame's is added.
    const hosts = [];
    for (let { frame } = handle; entry.frames.has(frame) && hosts.length < 8; { frame } = hosts.at(-1)) hosts.push(entry.frames.get(frame));
    const target = hosts.at(-1) ?? handle;
    if (!tab.nodeState(handle).enabled) throw refuse(`Control ${ref} is switched off on the page.`, 'page_control');
    for (const frame of [...hosts].reverse()) tab.scrollIntoView(frame);
    tab.scrollIntoView(handle);
    const shift = { x: 0, y: 0 };
    for (const frame of hosts) {
      const box = tab.nodeBox(frame);
      shift.x += box?.x ?? 0;
      shift.y += box?.y ?? 0;
    }
    // Everything inside the control counts as the control, and so does its label: styled
    // checkboxes sit under theirs.
    const inside = (item) => [item, ...tab.querySelectorAll('*', item)];
    const labels = () => {
      if (hosts.length) return [];
      const { id } = attributes(tab, handle);
      return tab.querySelectorAll('label').filter((label) => (id && attributes(tab, label).for === id)
        || tab.querySelectorAll('*', label).some((part) => sameNode(part, handle)));
    };
    let parts = null;
    const isIt = (hit) => {
      parts ??= [...inside(target), ...labels().flatMap(inside)];
      if (parts.some((part) => sameNode(part, hit))) return true;
      for (let item = hit, up = 0; item && up < 40; up++) {
        if (sameNode(item, target)) return true;
        try { item = tab.getPartialAXTree(item).parent; } catch { return false; }
      }
      return false;
    };
    const { width, height } = host.view();
    const inView = (at, most) => Math.min(Math.max(at, 1), most - 1);
    const whole = tab.nodeBox(handle);
    for (const box of [...tab.nodeQuads(handle).filter((its) => its.width > 0 && its.height > 0), ...(whole ? [whole] : [])]) {
      const x = inView(shift.x + box.x + box.width / 2, width);
      const y = inView(shift.y + box.y + box.height / 2, height);
      const hit = tab.hitTest(x, y);
      if (hit && isIt(hit)) {
        const { x: left, y: top, width: wide, height: tall } = whole ?? box;
        return { x, y, box: { x: shift.x + left, y: shift.y + top, width: wide, height: tall } };
      }
    }
    throw refuse(`Control ${ref} is hidden or covered by something else on the page.`, 'page_control');
  }

  function formOf(entry, handle, id) {
    const { tab } = entry;
    if (handle.frame !== entry.main) return { unknown: true };
    for (const form of tab.querySelectorAll('form')) {
      const its = attributes(tab, form);
      const parts = tab.querySelectorAll('*', form);
      if (!(id && id === its.id) && !parts.some((part) => sameNode(part, handle))) continue;
      const fields = parts.map((part) => ({ part, tag: tab.nodeState(part).tagName.toLowerCase(), ...attributes(tab, part) }));
      const button = fields.find(({ tag, type }) => (tag === 'button' && (type || 'submit') === 'submit') || (tag === 'input' && /^(submit|image)$/.test(type || '')));
      return {
        method: (its.method || 'get').toLowerCase(),
        search: its.role === 'search' || fields.some(({ type }) => type === 'search'),
        button: button ? clean(tab.getPartialAXTree(button.part).name) : '',
      };
    }
    return null;
  }

  /** What a control is, in words a person can judge; `mark` tells whether it is still the same. */
  function describe(entry, handle) {
    const { tab } = entry;
    const its = attributes(tab, handle);
    const tag = tab.nodeState(handle).tagName.toLowerCase();
    const { role, name } = tab.getPartialAXTree(handle);
    // The words painted inside it: a website can name a control harmlessly and paint "Pay now" on it.
    const shown = tab.getFullAXTree({ root: handle, maxNodes: 200, includeText: true, includeIgnored: false, includeFrames: false })
      .nodes.filter((item) => isText(item.role)).map((item) => item.name || '').join(' ');
    const type = (its.type || { button: 'submit', input: 'text' }[tag] || '').toLowerCase();
    const form = formOf(entry, handle, its.form);
    const field = tag === 'textarea' || (tag === 'input' && !/^(submit|button|image|reset|checkbox|radio|file|range|color)$/.test(type));
    // Editable without being a field of its own, such as the message box of a chat website.
    const editor = !field && EDITORS.has(role) && !['button', 'a', 'input'].includes(tag);
    const about = {
      role, tag, type, form, field, editor,
      name: clean(name),
      shown: field ? '' : clean(shown || its.value),
      href: its.href || '',
      submits: ['button', 'input'].includes(tag) && /^(submit|image)$/.test(type) && Boolean(form),
      url: tab.url(),
    };
    return { ...about, mark: JSON.stringify([idOf(handle), about]) };
  }

  function focused(entry) {
    try {
      const handle = entry.tab.querySelector(':focus');
      return handle && entry.tab.nodeState(handle).tagName.toLowerCase() !== 'iframe' ? handle : null;
    } catch { return null; }
  }

  // ── Acting ──
  async function settle(entry, most = 4000) {
    const until = performance.now() + most;
    do { await later(60); } while (performance.now() < until && !entry.tab.isDisposed() && (entry.navigating || host.inFlight(entry)));
    await later(60);
  }
  /** Throws when the person has the tab; asked right before everything that is sent to the page. */
  function free(entry) {
    if (host.control.holds(entry)) throw Object.assign(refuse(TOOK), { held: entry });
  }
  // A press and its release go together: nobody steps in between them.
  const press = (entry, { x, y }) => {
    free(entry);
    touched = true;
    const spot = { x, y };
    host.shows(entry, { ripple: spot });
    entry.lastPress = entry.agentPress = { ...spot, hit: entry.tab.hitTest(spot.x, spot.y), at: performance.now() };
    for (const tag of ['pointer-move', 'pointer-down', 'pointer-up']) host.send(entry, tag, { ...spot, button: 0 });
  };
  const key = (entry, name, modifiers = 0) => {
    free(entry);
    touched = true;
    entry.lastPress = entry.agentPress = { key: { key: name, modifiers }, at: performance.now() };
    for (const tag of ['key-down', 'key-up']) host.send(entry, tag, { key: name, modifiers });
  };

  /** Somebody who only scrolls holds a text that is under way for a moment; it goes on afterwards. */
  async function calm(entry) {
    for (const until = performance.now() + CALM_MS; host.control.holder(entry) === 'scroll' && performance.now() < until;) await later(100);
  }
  /**
   * The person uses the tab while they have control: what they fill in is kept from the agent also when the page shows a
   * password in plain letters, and every field they type in when the agent asked them to (`your_turn`).
   */
  function keepSecret(entry, typed) {
    if (host.control.holder(entry) !== 'person') return;
    try {
      for (const field of entry.tab.querySelectorAll('input[type=password]')) entry.secrets.add(idOf(field));
      if (!typed || !entry.control.line) return;
      entry.filled = true; // no small picture of this page any more
      entry.before ??= new Map();
      for (const each of entry.tab.querySelectorAll('input, textarea')) {
        if (!entry.before.has(idOf(each))) entry.before.set(idOf(each), entry.tab.getPartialAXTree(each).value || '');
      }
      const field = focused(entry);
      if (field) entry.secrets.add(idOf(field));
    } catch { /* the page is just changing */ }
  }

  /** Something the person does in the tab, which `send` passes on to the page. */
  function byPerson(entry, tag, send) {
    const typed = ['key-down', 'insert-text'].includes(tag);
    // Also before it: some pages move on to the next box of a code at once.
    if (typed) keepSecret(entry, true);
    send();
    if (typed || tag === 'pointer-down') keepSecret(entry, typed);
  }

  /** Brings the agent's pointer to a control, where the person can see it, before anything is pressed. */
  async function lead(entry, ref, caption) {
    const { box, ...spot } = aim(entry, ref);
    host.shows(entry, { caption, box, spot });
    await host.pace(entry, MOVE_MS);
    free(entry);
    here(entry);
  }
  /** The control the person is asked about stands out while they decide. */
  function pointOut(entry, ref, handle) {
    try {
      const { box, ...spot } = aim(entry, ref, handle);
      host.shows(entry, { box, spot });
    } catch { /* covered, or switched off: said when it is pressed */ }
  }

  /** Types into the field `handle`, which has the keyboard. Stops when the page or the person takes it away. */
  async function enter(entry, handle, text, caption) {
    const letters = Array.from(text);
    const size = host.watched(entry) ? Math.max(4, Math.ceil(letters.length / PIECES)) : 400;
    for (let from = 0; from === 0 || from < letters.length; from += size) {
      if (from) {
        await calm(entry);
        free(entry);
        here(entry);
        keepsKeyboard(entry, handle);
      }
      host.send(entry, 'insert-text', letters.slice(from, from + size).join(''));
      host.shows(entry, { caption: `${caption}: ${letters.slice(Math.max(0, from + size - 60), from + size).join('')}` });
      await host.pace(entry, PIECE_MS);
    }
  }
  /** A page can move the keyboard while it is typed to, to a password field as well. */
  function keepsKeyboard(entry, handle) {
    if (handle.frame !== entry.main) { if (entry.tab.focusNode(handle)) return; }
    else {
      const now = focused(entry);
      if (now && sameNode(now, handle)) return;
      // Some fields make way for another one at the first letter.
      if (now && now.documentGeneration === handle.documentGeneration) {
        const it = describe(entry, now);
        if ((it.field || it.editor) && !secret(entry, now, it.name)) return;
      }
    }
    throw refuse('The page took the keyboard away while the text was typed, so it may be there only in part and nothing more was pressed. Read the page again.');
  }

  /** Throws unless the agent may be on the page of `entry` right now. */
  function here(entry) {
    if (entry.tab.isDisposed()) throw refuse('The tab was closed.', 'page_no_tab');
    const url = placeAt(entry);
    const problem = blank(url) ? null : problemAt(entry, url);
    if (problem) throw refuse(`The tab is at a website the agent may not use. ${problem.text}`, 'page_site');
  }

  function about(entry) {
    const url = placeAt(entry).slice(0, 2048);
    // A link to this tab names this address (worker.js `visit`).
    if (!blank(url)) entry.seen = [url, ...(entry.seen ?? []).filter((its) => its !== url)].slice(0, 10);
    return { tab: entry.id, url, title: (entry.kept?.title ?? entry.tab.title()).slice(0, 300) };
  }

  /** The result of an action, with what the person would have noticed besides. */
  function report(entry, extra = {}) {
    if (entry.left) throw refuse(`The page wanted to leave for another website and was stopped. ${entry.left}`, 'page_site');
    here(entry);
    const { dialogs, files } = entry;
    entry.dialogs = [];
    entry.files = [];
    const opened = host.tabs().filter((item) => item.chat === entry.chat && item.fresh);
    for (const item of opened) item.fresh = false;
    return {
      ...about(entry), ...extra,
      ...(dialogs.length ? { dialogs } : {}),
      ...(files.length ? { files, files_note: 'The website offered these files; the person can save them on the Browser page.' } : {}),
      ...(opened.length ? { new_tabs: opened.map((item) => (problemAt(item, item.tab.url()) ? { tab: item.id } : about(item))) } : {}),
      ...((extra.text !== undefined && entry.asks) || host.asksSecret(entry.tab) ? { only_the_person: 'This page shows an empty password, code or card field, which only the person can fill in. If they want to sign in, have it ready or ask where to type it, do not explain the page: first call browser_read with action your_turn and text such as "Type your password here", then reply. If they only want to look or ask about the page, no your_turn.' } : {}),
      ...(host.robotCheck(entry.tab) ? { robot_check: 'This website wants to check that a person is here. Call your_turn with what the person should do here; read again when they are done.' } : {}),
    };
  }

  /** The website asked a question during the press and got No; the person may still say Yes. */
  function afterPress(entry, extra) {
    const output = report(entry, extra);
    const question = output.dialogs?.findLast(({ kind }) => kind === 'confirm');
    if (!question) return { output };
    entry.question = question;
    entry.asked = Date.now();
    return { output, ask: { mark: 'question', title: 'The website asks', text: `${siteName(entry.tab.url())}: ${question.message}`, yes: 'Yes', no: 'No' } };
  }

  function ask(entry, title, why, mark, text = '') {
    entry.asked = Date.now();
    return { ask: { mark, title: title + '?', text: [`On ${siteName(entry.tab.url()) || 'this page'}.`, text && `Text: ${text.slice(0, 300)}`, `You are asked because ${why}.`].filter(Boolean).join('\n\n'), yes: 'Allow once', no: 'Don’t allow' } };
  }

  async function open(call, entry) {
    const url = String(call.args.url);
    const problem = siteProblem(url, rules.get(call.session));
    if (problem?.reason === 'ask') {
      return { ask: { site: problem.site, title: `Let the agent use ${problem.site}?`, text: 'This includes its subdomains, and stays so on this device until you clear the browsing data.', yes: 'Allow', no: 'Don’t allow' } };
    }
    if (problem) throw refuse(problem.text, 'page_site');
    const site = siteName(url);
    const left = Math.ceil(((tired.get(site) ?? 0) - performance.now()) / 1000);
    if (left > 0) throw refuse(`${site} asked for fewer requests. Wait ${left} seconds before opening it again.`, 'page_not_opened');
    const unused = !entry && host.tabs().find((item) => !item.chat && !item.navigating && blank(placeAt(item)));
    const mine = entry || unused || host.newTab();
    take(call, mine);
    acting = mine;
    host.shows(mine, { caption: 'Opening ' + site });
    const got = await host.open(mine, url);
    if (!mine.tab.isDisposed()) await settle(mine, 3000);
    if (got.status === 429) tired.set(site, performance.now() + WAIT_429);
    if (got.problem) throw refuse(`${site} could not be opened (${got.problem}).`, 'page_not_opened');
    if (!got.ok && got.reason === 'navigation-failed' && !mine.left) throw refuse(`${site} could not be opened.`, 'page_not_opened');
    // The tab went back to the address it had; a download leaves it empty on purpose.
    if (!got.ok && mine.kept && !mine.files.length && !mine.left) throw refuse(`${site} could not be opened.`, 'page_not_opened');
    return { output: report(mine, { ...(got.status ? { status: got.status } : {}), ...(got.reason === 'timeout' ? { still_loading: 'The page was still loading; read it again in a moment.' } : {}) }) };
  }

  const actions = {
    read(entry, { offset = 0 }) {
      free(entry);
      host.shows(entry, { caption: 'Reading the page' });
      const text = read(entry);
      entry.unread = false;
      const to = offset + PART;
      return { output: report(entry, { text: text.slice(offset, to), next_offset: to < text.length ? to : null,
        ...(offset && offset >= text.length ? { changed: 'The page has changed and its text is shorter now; read it again without offset.' } : {}),
        ...(host.inFlight(entry) ? { still_loading: 'The page is still loading something; if a part is missing, read it again in a moment.' } : {}) }) };
    },
    async screenshot(entry) {
      free(entry);
      host.shows(entry, { caption: 'Taking a picture of the page' });
      const shot = await host.photograph(entry, () => {
        free(entry);
        here(entry);
        return toCover(entry, {
          allowed: (frame) => frameAllowed(entry, frame),
          isSecret: ({ role, handle, name }, nodes) => entry.secrets.has(idOf(handle)) || (EDITORS.has(role) && secret(entry, handle, name, nodes)),
        });
      });
      return { output: report(entry, { ...shot, ...(host.inFlight(entry) ? { still_loading: 'The page was still loading something; if a part is missing, take another picture in a moment.' } : {}) }) };
    },
    async scroll(entry, { dy = 600 }) {
      const { width, height } = host.view();
      free(entry);
      host.shows(entry, { caption: 'Scrolling' });
      const where = () => Number(entry.tab.evaluate('Math.round(scrollY)', { timeoutMs: 500 })) || 0;
      let before; // stays empty when the page is too busy to say
      try { before = where(); } catch { /* it is scrolled all the same */ }
      host.send(entry, 'wheel', { x: width / 2, y: height / 2, deltaX: 0, deltaY: dy });
      await settle(entry, 1500);
      const at = where();
      return { output: report(entry, { scroll_y: at, ...(at === before ? { not_moved: 'The page itself did not move: a list or panel in its middle may have scrolled instead, or the page ends here. A screenshot shows which; read gives the whole page without scrolling.' } : {}) }) };
    },
    async click(entry, { ref }, yes) {
      const handle = find(entry, ref);
      if (!frameAllowed(entry, handle.frame)) throw refuse(`Control ${ref} is in a part of the page from a website that is not allowed.`, 'page_site');
      const asks = () => {
        const now = describe(entry, handle);
        const why = reasonFor(entry, now);
        return why && yes !== now.mark ? ask(entry, 'Press ' + said(now), why, now.mark) : null;
      };
      const it = describe(entry, handle);
      let question = asks();
      if (question) { pointOut(entry, ref, handle); return question; }
      await lead(entry, ref, 'Clicking ' + (it.name || it.shown || 'a control'));
      question = asks(); // the page may have made it another button meanwhile
      if (question) return question;
      press(entry, aim(entry, ref));
      await settle(entry);
      return afterPress(entry, { clicked: it.name || it.shown });
    },
    async type(entry, { ref, text = '', clear = true, submit = false }, yes) {
      const handle = find(entry, ref);
      if (!frameAllowed(entry, handle.frame)) throw refuse(`Control ${ref} is in a part of the page from a website that is not allowed.`, 'page_site');
      const it = describe(entry, handle);
      if (secret(entry, handle, it.name)) throw refuse('Passwords, codes and card numbers are never typed by the agent here. Call your_turn and say what the person should fill in here.');
      if (!it.field && !it.editor) throw refuse(`Control ${ref} is not a field to type in; use click.`);
      // Typing starts with a press, and anything can call itself a text box.
      const asks = () => {
        const now = describe(entry, handle);
        const why = (submit && reasonFor(entry, now, true)) || (now.editor && reasonFor(entry, now)) || '';
        return why && yes !== now.mark ? ask(entry, `Type into ${said(now)}${submit ? ' and press Enter' : ''}`, why, now.mark, String(text)) : null;
      };
      let question = asks();
      if (question) { pointOut(entry, ref, handle); return question; }
      const caption = 'Typing into ' + (it.name || 'a field');
      await lead(entry, ref, caption);
      question = asks();
      if (question) return question;
      if (secret(entry, handle, it.name)) throw refuse('This became a field for a secret, which only the person fills in.');
      press(entry, aim(entry, ref));
      if (!entry.tab.focusNode(handle)) throw refuse(`Control ${ref} does not take text.`);
      key(entry, ...(clear ? ['a', 2] : ['End']));
      await enter(entry, handle, String(text), caption);
      if (submit) {
        await calm(entry);
        free(entry);
        here(entry);
        keepsKeyboard(entry, handle);
        // The keyboard may have gone on to another field while the text came: Enter there can send something else.
        const now = (handle.frame === entry.main && focused(entry)) || handle;
        const agreed = yes !== undefined && sameNode(now, handle);
        if (!agreed && reasonFor(entry, describe(entry, now), true)) throw refuse('The text was typed, but Enter was not pressed: the keyboard is in a field where it may send something the person was not asked about. Read the page again.');
        key(entry, 'Enter');
      }
      await settle(entry);
      return afterPress(entry, { typed_into: it.name || it.role, submitted: submit });
    },
    async press(entry, { key: name, ref }, yes) {
      if (!Object.hasOwn(PRESSES, name)) throw refuse(`There is no key ${name}. Keys: ${Object.keys(PRESSES).join(', ')}.`);
      const handle = ref === undefined ? focused(entry) : find(entry, ref);
      if (handle && !frameAllowed(entry, handle.frame)) throw refuse('The keyboard is in a part of the page from a website that is not allowed.', 'page_site');
      const it = handle && describe(entry, handle);
      const typing = Boolean(it?.field || it?.editor);
      const why = name === 'Enter' || (name === 'Space' && !typing) ? reasonFor(entry, it, typing) : '';
      const mark = it?.mark ?? 'nothing';
      if (why && yes !== mark) { if (handle) pointOut(entry, ref, handle); return ask(entry, `Press ${name}${it ? ' on ' + said(it) : ''}`, why, mark); }
      free(entry);
      host.shows(entry, { caption: `Pressing ${name}${ref !== undefined && it ? ' on ' + (it.name || 'a control') : ''}` });
      if (ref !== undefined && !entry.tab.focusNode(handle)) throw refuse(`Control ${ref} does not take the keyboard.`);
      key(entry, ...PRESSES[name]);
      await settle(entry);
      return afterPress(entry, { pressed: name });
    },
  };

  /** Makes `entry` the tab this chat works in, and shows it unless the person is busy in another. */
  function take(call, entry) {
    entry.chat = call.session;
    entry.driver = 'agent';
    if (call.look) entry.look = call.look;
    entry.mine = false;
    entry.used = Date.now();
    entry.run = { id: call.run || '', at: Date.now() }; // '' when the page does not know the run yet
    entry.left = '';
    current.set(call.session, entry);
    if (performance.now() - host.personAt() > PERSON_MS) host.show(entry);
  }

  const mineOf = (session) => host.tabs().filter((entry) => entry.chat === session);
  function pick({ session, args }) {
    const mine = mineOf(session);
    if (args.tab === undefined) return mine.includes(current.get(session)) ? current.get(session) : mine.toSorted((a, b) => (a.used ?? 0) - (b.used ?? 0)).at(-1);
    const entry = mine.find((item) => item.id === args.tab);
    if (!entry) {
      const why = host.closed.why(session, args.tab);
      throw refuse(why ? `Tab ${args.tab} is gone: ${why}. Open the address again if you need it; tabs lists the ones that are open.`
        : `This chat has no tab ${args.tab}; tabs lists the ones it has. This call may have reached another window of the app; open the address again.`, 'page_no_tab');
    }
    return entry;
  }

  /** The agent cannot or may not do the next step: the person gets the tab, and is told what to do. */
  async function yourTurn(call, entry) {
    if (!entry) throw refuse('This chat has no page open here yet; open the one the person should use first.', 'page_none_open');
    here(entry);
    take(call, entry);
    host.show(entry);
    if (entry.kept) await host.open(entry, entry.kept.url);
    host.control.yourTurn(entry, call.args.text);
    return { output: { ...about(entry), your_turn: 'The person has control of this tab now and sees your line at it. End your turn: tell them in the chat what to do there, and to send a message when it is done. Then read the page first. The fields they type in are left out of what you read.' } };
  }

  async function act(call, yes) {
    const { session, args } = call;
    if (args.action === 'tabs') {
      return { output: { tabs: mineOf(session).map((entry) => ({ ...(blank(placeAt(entry)) || !problemAt(entry, placeAt(entry)) ? about(entry) : { tab: entry.id, not_allowed: true }), ...(host.control.holder(entry) === 'person' ? { person_has_control: true } : {}), current: entry === pick({ session, args: {} }) })) } };
    }
    if (args.action === 'open') return open(call, null);
    const entry = pick(call);
    // Where the person went on by themselves stays theirs.
    const theirs = entry?.driver === 'person' && !blank(placeAt(entry)) && problemAt(entry, placeAt(entry));
    if (args.action === 'your_turn') return yourTurn(call, entry);
    if (entry) free(entry);
    if (args.action === 'navigate') return open(call, theirs ? null : entry);
    if (!entry) throw refuse('This chat has no page open here yet; open one with navigate.', 'page_none_open');
    if (args.action === 'close') { if (theirs) here(entry); host.closeTab(entry); return { output: { closed: entry.id } }; }
    if (!Object.hasOwn(actions, args.action)) throw refuse(`${args.action} is not available in the browser inside the app.`);
    if (yes === 'question') {
      const { question } = entry;
      entry.question = null;
      if (!question) throw refuse('The website no longer asks this.');
      // What would be repeated is the last press in the tab, and that may be the person's by now.
      if (entry.unread || entry.lastPress !== entry.agentPress) throw refuse(USED, 'page_used');
      take(call, entry);
      await host.answerYes({ tab: entry.id, ...question });
      touched = true;
      return { output: report(entry, { answered: `Yes to “${question.message}”` }) };
    }
    if (entry.navigating) await settle(entry, 10_000);
    here(entry);
    free(entry);
    if (entry.unread && ['click', 'type', 'press'].includes(args.action) && !(Number(args.ref) >= POINTED)) throw refuse(USED, 'page_used');
    if (yes === undefined) entry.dialogs = [];
    take(call, entry);
    acting = entry;
    if (entry.kept) {
      const site = siteName(entry.kept.url);
      const { problem } = await host.open(entry, entry.kept.url);
      if (!entry.tab.isDisposed()) await settle(entry, 3000);
      free(entry);
      if (entry.kept) throw refuse(`${site} could not be opened again${problem ? ` (${problem})` : ''}, so nothing was done.`, 'page_not_opened');
    }
    return actions[args.action](entry, args, yes);
  }

  /** Chat → the run its last call came from. */
  const runs = new Map();
  let line = Promise.resolve();
  /**
   * Does one call of the agent: { output }, or { error, started }, or { ask } when the person must
   * agree first; then it comes again with `yes`, the question's `mark`. { held: { tab, by } } when the person
   * has the tab and nothing was done. One at a time, so nothing here waits for a person.
   */
  function run({ call, yes, agreed }) {
    rules.set(call.session, { sites: call.sites ?? [], blocked: call.blocked ?? [], agreed: call.ask_sites ? agreed ?? [] : null, viewOnly: call.view_only ?? '' });
    const turn = line.then(async () => {
      touched = false;
      runs.set(call.session, call.run || '');
      host.control.called(call.session);
      host.control.heard(call.session, call.spoke);
      try {
        const got = await act(call, yes);
        const gone = got.output ? host.closed.tell(call.session) : [];
        if (gone.length) got.output.closed_tabs = gone;
        return got;
      }
      catch (error) {
        // Nothing was done yet: the call can wait until the person gives the tab back (agent-link.js).
        if (error?.held && !touched) return { held: { tab: error.held.id, by: host.control.holder(error.held) || 'person' } };
        return { error: error?.message || String(error), started: touched, kind: error?.kind || 'page_engine' };
      }
      finally { acting = null; }
    });
    line = turn;
    return turn;
  }

  /**
   * A number for a control the person points at, for the agent of its chat; undefined where that agent cannot
   * use one. Not the small one of a read: another app window has the same tabs with other numbers, and may
   * take the agent's call. There this one means nothing and is refused.
   */
  function numberOf(entry, handle) {
    if (!entry.chat || !CONTROLS.has(entry.tab.getPartialAXTree(handle).role) || !frameAllowed(entry, handle.frame)) return undefined;
    let known = handle.frame === entry.main; // where another frame is, only a read tells
    for (const [ref, item] of entry.refs) if (sameNode(item, handle)) { if (ref >= POINTED) return ref; known = true; }
    if (!known) return undefined;
    const ref = POINTED + crypto.getRandomValues(new Uint32Array(1))[0] % (9 * POINTED);
    entry.refs.set(ref, handle);
    return ref;
  }

  /** Notes a file a website offered to `entry`, or to the tab the agent acts in. */
  function offered({ name, size }, entry = acting) {
    if (entry?.driver === 'agent') entry.files.push({ name, size });
  }

  /** Whether a call runs in `entry` now, or waits for the person's answer. */
  const busy = (entry) => entry === acting || Date.now() - (entry.asked ?? 0) < ASKED_MS;

  return {
    run, began, byPerson, mayVisit, offered, busy, inUse: (entry) => inUse(entry, runs, host.control.works, host.control.knows), sitesOf: (entry) => (entry?.chat ? rulesOf(entry).sites : []),
    about, numberOf, isControl: (role) => CONTROLS.has(role), isEditor: (role) => EDITORS.has(role),
  };
}
