// Pointing at something on the website and writing about it (docs/browser-page.md, "Pointing at
// something"): the Point button, the outline, and beside the chosen element the agent's own message
// box. That box is the ordinary chat with its messages hidden, so it looks and works as this agent's
// chat does; it sends into the tab's chat, else the one that is open, else a new one.
import { readDraft } from '../../../chat/core/composer-draft.js';
import { carried, tagText } from '../../../chat/core/pointed.js';
import { icon } from '../../../components/icon/icon.js';
import { door } from './door.js';
import { chatOf } from './page-link.js';

const CROSSHAIR = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="8"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/></svg>';
const ROOM = 8;
const MOVE_MS = 60;
const FOLLOW_MS = 400;
/** How long an element found again stays outlined. */
const FOUND_MS = 6000;
const node = (className, tag = 'div', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });
const plain = (label, className = 'btn btn-sm') => Object.assign(node(className, 'button', label), { type: 'button' });

/** The chat a comment goes to: its row, or null for a new one. */
async function chatFor(id, agent) {
  // A website's chat makes its own new one: it has none to hand the first message to.
  const none = () => (door().website ? door().request('/sessions', 'POST', { agent_id: agent, client_request_id: crypto.randomUUID(), reuse_draft: true }) : null);
  if (!id) return none();
  const data = await door().request(`/sessions/${encodeURIComponent(id)}?view=summary`).catch((error) => { if ([403, 404].includes(error.status)) return null; throw error; });
  return data?.session ? { ...data.session, id } : none();
}

/** Puts `words` into a message box. */
function write({ host }, words) {
  const field = host.querySelector('.composer-input');
  if (!field) return;
  field.value = words;
  field.dispatchEvent(new Event('input', { bubbles: true }));
}

/** The agent's message box for the chat `id` ('' for a new one), hidden until it is `shown`. Its messages do not
 *  show, so `say` tells why a chat could not start or open. */
async function mountBox(agent, id, onSent, say, phone) {
  const row = await chatFor(id, agent);
  const its = door().chat;
  const host = node('agent-browser-comment');
  host.inert = true; // the chat takes the keyboard when it opens; not while nobody sees it
  host.dataset.chatSecondary = host.dataset.chatLockAgent = 'true';
  // The chat itself is the one that is open; this box is no second one for the agent's calls (agent-link.js). It may stand
  // inside that chat, which would take what is meant for this box as well: a file attached here, a new chat.
  for (const name of ['chat:session', 'chat:runs', 'chat:attach-files', 'chat:note', 'chat:new-session', 'chat:session-shelf', 'paste', 'dragover', 'dragleave', 'drop']) host.addEventListener(name, (event) => event.stopPropagation());
  host.addEventListener('chat:sent', ({ detail }) => onSent(detail.sessionId));
  /** The chat writes why it did not open among its messages, and its box then sends nothing. */
  function opened() {
    if (host.chatControl) return;
    box.dead = true;
    throw new Error(host.querySelector('.chat-transcript-status')?.textContent || 'The chat could not be opened. Try again.');
  }
  const box = {
    host, id, chat: row?.id ?? '', title: row?.title ?? '',
    async fill(parent) {
      parent.append(host);
      const { mountChat } = await import('../../../chat/chat.js');
      // An existing chat keeps its own half-written message; a new one hands the words over as its draft.
      await mountChat(host, its?.mount ?? (phone() ? 'mobile' : 'desktop'), agent, row ? { ...its?.transport, keepCopy: false } : null, row, its?.meta ?? null, true);
      const card = host.querySelector('.chat-surface');
      // A see-through message box would show the website through it.
      const fill = getComputedStyle(card).backgroundColor;
      host.style.setProperty('--comment-ground', /^(transparent|rgba\(.*, 0\))$/.test(fill) ? 'var(--bg-0)' : fill);
      if (!row) await host.attachChat(null);
      else { await host.chatAttaching; opened(); }
      const messages = host.querySelector('#chat-messages');
      const { showNotice } = messages;
      messages.showNotice = (text) => { showNotice(text); say(text, true); };
      const { attachChat } = host;
      // The first message made a new chat that then does not open: the chat took the words as its draft and says nothing.
      host.attachChat = async (item) => {
        await attachChat(item);
        if (!item) return;
        try { opened(); } catch (error) {
          write(box, readDraft(item.id));
          say(error.message, true);
          throw error;
        }
      };
    },
    remove() {
      host.disconnectChat?.();
      host.disconnectChat = null;
      host.chatEvents?.abort();
      host._chatThemeObserver?.disconnect();
      host.remove();
    },
  };
  return box;
}

/**
 * `element`, `stage`, `client` and `say` are view.js's. Returns { button, again(element), close() }; `again`
 * outlines what a message was about.
 */
export function createPoint({ agent, element, stage, client, say }) {
  const button = Object.assign(plain('', 'btn btn-icon btn-quiet'), { title: 'Point at something', innerHTML: CROSSHAIR, disabled: true });
  button.setAttribute('aria-label', 'Point at something');
  button.setAttribute('aria-pressed', 'false');
  const cover = node('agent-browser-pointing');
  const outline = node('agent-browser-outline');
  outline.append(node('agent-browser-outline-name', 'span'));
  const open = plain('See the chat', 'btn btn-sm agent-browser-see');
  open.hidden = true;
  element.querySelector('.agent-browser-status').after(open);

  let on = false;
  /** What is chosen: { chat, box, element }. */
  let chosen = null;
  /** The message box, and the promise of the one being made. */
  let box = null;
  let making = null;
  let follow = 0;
  let tabChat = '';

  /** Too narrow for a box beside the element: a phone, or a chat of that width (chat/browser/stage.js). */
  const phone = () => element.closest('.chat-browser-stage')?.hasAttribute('data-narrow') ?? window.matchMedia('(max-width: 800px)').matches;

  const ask = (name, args) => client.call(name, args).catch(() => null);

  // ── The outline ──
  function draw(at, about) {
    outline.hidden = !at;
    if (!at) return;
    Object.assign(outline.style, { left: `${at.x}px`, top: `${at.y}px`, width: `${at.width}px`, height: `${at.height}px` });
    if (about) outline.firstChild.textContent = tagText(about);
    outline.classList.toggle('is-low', at.y < 28);
  }
  const lay = () => { stage.append(outline); if (on) stage.append(cover); };
  client.addEventListener('canvas', () => { chosen = null; stopFollowing(); lay(); });

  /** Keeps the outline on the chosen element while its page moves, for `ms`. */
  function keepUp(ms = Infinity) {
    clearInterval(follow);
    const until = Date.now() + ms;
    const mine = follow = setInterval(async () => {
      if (Date.now() > until || !element.isConnected) { stopFollowing(); return; }
      const at = await ask('picked');
      if (mine !== follow) return;
      draw(at);
      if (chosen && at) { chosen.box = at; place(); }
    }, FOLLOW_MS);
  }
  function stopFollowing() {
    clearInterval(follow);
    follow = 0;
    draw(null);
  }

  // ── The message box ──
  function place() {
    if (!box?.shown || !chosen) return;
    const { host } = box;
    if (phone()) { host.removeAttribute('style'); host.style.setProperty('--comment-ground', box.ground); return; }
    const all = element.getBoundingClientRect();
    const page = stage.getBoundingClientRect();
    const height = host.querySelector('#composer')?.offsetHeight || 80;
    const width = Math.min(460, page.width - 2 * ROOM);
    const { x, y, height: tall } = chosen.box;
    const top = y + tall + ROOM;
    const least = ROOM;
    const most = page.height - height - ROOM;
    const at = top <= most ? top : y - height - ROOM >= least ? y - height - ROOM : most;
    Object.assign(host.style, {
      width: `${width}px`,
      left: `${page.left - all.left + Math.min(Math.max(x, ROOM), page.width - width - ROOM)}px`,
      top: `${page.top - all.top + Math.max(at, least)}px`,
      height: `${height}px`,
    });
  }

  /** On a phone the box covers the lower part of the website: what it covers moves up. */
  function clear() {
    if (!phone() || !box?.shown || !chosen) return;
    const covered = stage.getBoundingClientRect().top + chosen.box.y + chosen.box.height + ROOM - box.host.querySelector('#composer').getBoundingClientRect().top;
    const by = Math.min(covered, chosen.box.y - 32);
    if (by > 0) client.input('wheel', { x: stage.clientWidth / 2, y: stage.clientHeight / 2, deltaX: 0, deltaY: by });
  }

  function throwAway() {
    making = null;
    const old = box;
    box = null;
    old?.remove();
  }

  /** The box for the chat `id`, made ahead when Point is switched on. Words already written move along. */
  function boxFor(id) {
    if (making?.id === id && !box?.dead) return making.done;
    const words = box?.host.querySelector('.composer-input')?.value ?? making?.words ?? '';
    throwAway();
    const mine = making = { id, words };
    mine.done = (async () => {
      const made = await mountBox(agent, id, (chat) => sent(chat), say, phone);
      if (making !== mine) return null;
      box = made;
      // Given up meanwhile, it is only complete now, and its chat connected: it goes for good.
      try { await made.fill(element); } finally { if (making !== mine) made.remove(); }
      if (making !== mine) return null;
      made.ground = made.host.style.getPropertyValue('--comment-ground');
      if (words) write(made, words);
      return made;
    })();
    mine.done.catch(() => { if (making === mine) throwAway(); });
    return mine.done;
  }

  /** The line above the box: what was chosen, where it goes, and a way out. */
  function label(made) {
    made.host.querySelector('.agent-browser-comment-about')?.remove();
    const line = node('agent-browser-comment-about');
    line.dataset.composerKeep = '';
    const now = chatOf(agent);
    const where = !made.chat ? 'Starts a new chat' : made.chat !== now ? `To “${made.title || 'another chat'}”` : '';
    const what = node('agent-browser-comment-what', 'span', tagText(chosen.element));
    what.title = chosen.element.text || what.textContent;
    const out = Object.assign(plain('', 'btn btn-icon btn-quiet btn-sm'), { title: 'Stop pointing', innerHTML: icon('close', 16) });
    out.setAttribute('aria-label', 'Stop pointing');
    out.addEventListener('click', off);
    line.append(what, ...(where ? [node('agent-browser-comment-where', 'span', where)] : []), out);
    made.host.querySelector('#composer')?.prepend(line);
  }

  async function choose(at) {
    const got = await ask('pick', at);
    if (!on) return;
    if (!got) { say('There is nothing to point at here.'); return; }
    chosen = got;
    draw(got.box, got.element);
    keepUp();
    if (!box?.shown) say('Opening the message box…');
    let made;
    try { made = await boxFor(got.chat || chatOf(agent)); } catch (error) { say(error.message, true); return; }
    if (!made || chosen !== got) return;
    // A control's number and the tab are the agent's only in the chat they belong to.
    const { ref, ...rest } = got.element;
    const its = got.chat && got.chat === made.chat;
    made.host.elementContext = carried({ ...rest, ...(its ? (ref ? { ref } : {}) : { persons_tab: true }) });
    label(made);
    made.shown = true;
    made.host.inert = false;
    made.host.classList.add('is-shown');
    place();
    clear();
    say('');
    // A phone's keyboard would cover the website before the person has seen the outline.
    if (!phone()) made.host.querySelector('.composer-input')?.focus({ preventScroll: true });
  }

  function sent(chat) {
    // The chat still finishes its own work of sending.
    setTimeout(() => {
      off();
      const panel = document.getElementById('chat-panel');
      // The browser may stand in that chat itself (chat/browser/stage.js).
      if (element.closest('[data-session]')?.dataset.session === chat || (panel?.offsetWidth && panel.dataset.session === chat)) { say('Sent. The answer comes in the chat.'); return; }
      say('Sent. The answer comes in its chat.');
      open.hidden = false;
      open.onclick = () => {
        open.hidden = true;
        void door().openChat(chat).catch((error) => say(error.message, true));
      };
    });
  }

  // ── Switching it on and off ──
  function off() {
    if (!on) return;
    on = false;
    chosen = null;
    button.setAttribute('aria-pressed', 'false');
    delete element.dataset.pointing;
    stopFollowing();
    void ask('unpick');
    void ask('pointing', { on: false });
    cover.remove();
    throwAway();
    say('');
  }
  function start() {
    on = true;
    chosen = null;
    open.hidden = true;
    stopFollowing();
    button.setAttribute('aria-pressed', 'true');
    element.dataset.pointing = '';
    void ask('pointing', { on: true });
    lay();
    say('Press something on the website to write about it.');
    boxFor(tabChat || chatOf(agent)).catch(() => { /* said when something is chosen */ });
  }
  button.addEventListener('click', () => (on ? off() : start()));
  // Out of the page it is closed: the agent does not wait for somebody who left. It counts again when they come back.
  const holds = () => { if (on) void ask('pointing', { on: element.isConnected }); };
  const gone = new IntersectionObserver(holds);
  gone.observe(stage);
  const keys = (event) => {
    if (!on || event.key !== 'Escape' || event.defaultPrevented || !element.isConnected || document.querySelector('.popover, dialog[open], [aria-modal="true"]')) return;
    event.preventDefault();
    off();
  };
  document.addEventListener('keydown', keys);
  const sizes = new ResizeObserver(() => { place(); setTimeout(clear, FOLLOW_MS); });
  sizes.observe(stage);

  client.addEventListener('state', ({ detail: { state } }) => {
    tabChat = state.tabs.find((tab) => tab.active)?.chat ?? '';
    const nothing = !/^https?:/.test(state.url) || state.unopened;
    button.disabled = nothing && !on;
  });

  // ── Mouse and touch: nothing but scrolling reaches the website ──
  const spot = (event) => { const at = cover.getBoundingClientRect(); return { x: event.clientX - at.left, y: event.clientY - at.top }; };
  let finger = null;
  let looking = false;
  let looked = 0;
  async function look(at) {
    if (looking || chosen || performance.now() - looked < MOVE_MS) return;
    looking = true;
    looked = performance.now();
    const got = await ask('point', at);
    looking = false;
    if (on && !chosen) draw(got?.box, got?.element);
  }
  cover.addEventListener('pointerdown', (event) => {
    event.preventDefault();
    cover.setPointerCapture(event.pointerId);
    finger = { ...spot(event), from: spot(event), far: 0 };
  });
  cover.addEventListener('pointermove', (event) => {
    const at = spot(event);
    if (!finger) { void look(at); return; }
    const deltaX = finger.x - at.x;
    const deltaY = finger.y - at.y;
    finger.far += Math.abs(deltaX) + Math.abs(deltaY);
    if (event.pointerType !== 'mouse' && finger.far > 8) client.input('wheel', { ...finger.from, deltaX, deltaY });
    Object.assign(finger, at);
  });
  cover.addEventListener('pointerup', (event) => {
    const tap = finger && finger.far <= 8 && !event.button;
    finger = null;
    if (tap) void choose(spot(event));
  });
  cover.addEventListener('pointercancel', () => { finger = null; });
  cover.addEventListener('pointerleave', () => { if (!chosen) draw(null); });
  cover.addEventListener('mousedown', (event) => event.preventDefault());
  cover.addEventListener('wheel', (event) => {
    event.preventDefault();
    const unit = [1, 32, cover.clientHeight][event.deltaMode] || 1;
    client.input('wheel', { ...spot(event), deltaX: event.deltaX * unit, deltaY: event.deltaY * unit });
  }, { passive: false });

  return {
    button,
    async again(about) {
      off();
      stopFollowing();
      const at = await ask('find', about);
      if (!at) { say('What this message was about is no longer on the page.'); return; }
      draw(at, about);
      keepUp(FOUND_MS);
    },
    /** The browser started again and knows nothing of it. */
    ready: holds,
    close() {
      off();
      gone.disconnect();
      stopFollowing();
      document.removeEventListener('keydown', keys);
      sizes.disconnect();
    },
  };
}
