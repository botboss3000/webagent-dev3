// What lies over the website while an agent works in its tab (docs/browser-page.md, "Who has control"): the agent's
// pointer, a ring where it presses, an outline around the control, and the bar that says what it does and who has control.
// It is the app's own and never part of the website. Look, wording and movement are those of the browser extension
// (web/browser-extension/overlay.js), whose package stays as it is.
import { overlayLook } from './look.js';

const PAD = 8;
const RING_MS = 600;
const node = (tag, className, text = '') => Object.assign(document.createElement(tag), { className, textContent: text });
const POINTER = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 2l7 19 2.5-7.5L20 11z" stroke="#fff" stroke-width="1.5"/></svg>';

/** What the bar and the chat's card say while the person has control. */
export const controlText = (name, line) => (line ? `Your turn: ${line}` : `You have control. ${name} waits.`);

/** `element`, `stage`, `client` and `run` are view.js's. Returns { lay(), ready(), draw(state), done(), close() }. */
export function createOverlay({ element, stage, client, run }) {
  const layer = node('div', 'agent-browser-overlay');
  const outline = node('div', 'agent-browser-target');
  const pointer = Object.assign(node('div', 'agent-browser-pointer'), { innerHTML: POINTER });
  const bar = node('div', 'agent-browser-control');
  const dot = node('span', 'agent-browser-control-dot');
  const text = node('span', 'agent-browser-control-text');
  const take = Object.assign(node('button', 'agent-browser-control-button', 'Take over'), { type: 'button', title: 'Stop the agent here and use this page yourself' });
  const back = Object.assign(node('button', 'agent-browser-control-button', 'Hand back'), { type: 'button', title: 'Let the agent go on in this tab' });
  for (const button of [take, back]) button.dataset.press = 'wide';
  dot.setAttribute('aria-hidden', 'true');
  bar.setAttribute('role', 'group');
  bar.setAttribute('aria-label', 'Who has control');
  bar.append(dot, text, take, back);
  // Said aloud when the person gets control; what the agent does meanwhile would be too much.
  const aloud = node('span', 'agent-browser-aloud');
  aloud.setAttribute('role', 'status');
  layer.append(outline, pointer, bar, aloud);
  outline.hidden = pointer.hidden = bar.hidden = true;

  /** What the worker says of the tab that shows: { who, line, look }, or null. */
  let now = null;
  let tab = 0;
  let caption = '';
  let target = null;
  let drawn = '';

  // A press on a button leaves the keyboard with the website.
  bar.addEventListener('mousedown', (event) => event.preventDefault());
  take.addEventListener('click', () => { void run('takeOver'); });
  back.addEventListener('click', () => { void run('handBack'); });

  /** The bar goes to the other edge when it would lie over what the agent is about to press. */
  function makeWay() {
    if (!target || bar.hidden) return;
    const under = () => {
      const box = bar.getBoundingClientRect();
      const page = stage.getBoundingClientRect();
      const x = box.left - page.left;
      const y = box.top - page.top;
      return target.x < x + box.width + PAD && target.x + target.width > x - PAD && target.y < y + box.height + PAD && target.y + target.height > y - PAD;
    };
    if (!under()) return;
    bar.classList.toggle('is-top');
    if (under()) bar.classList.toggle('is-top');
  }

  function paint() {
    const who = now?.who ?? '';
    const working = who === 'agent';
    bar.hidden = !who || who === 'point';
    layer.toggleAttribute('data-working', working);
    const news = who === 'person' ? controlText(overlayLook(now.look).name, now.line) : '';
    if (aloud.textContent !== news) aloud.textContent = news;
    if (!who) return;
    const look = overlayLook(now.look);
    for (const [name, value] of [['accent', look.accent], ['on-accent', look.onAccent], ['bar', look.background], ['ink', look.ink]]) element.style.setProperty('--agent-' + name, value);
    dot.textContent = look.initial;
    bar.classList.toggle('is-person', who === 'person');
    text.textContent = who === 'person' ? controlText(look.name, now.line)
      : who === 'scroll' ? `You are scrolling. ${look.name} goes on in a moment.`
        : caption || `${look.name} is working here`;
    const held = document.activeElement === take || document.activeElement === back;
    take.hidden = who === 'person';
    back.hidden = who !== 'person';
    if (held) (take.hidden ? back : take).focus({ preventScroll: true });
    makeWay();
  }

  function point(at) {
    const first = pointer.hidden;
    pointer.hidden = false;
    // From nowhere it comes from the middle, so the eye can follow it.
    if (first) {
      pointer.style.transform = `translate(${stage.clientWidth / 2}px, ${stage.clientHeight / 2}px)`;
      pointer.getBoundingClientRect();
    }
    pointer.style.transform = `translate(${at.x - 3}px, ${at.y - 2}px)`;
  }
  function ring({ x, y }) {
    const made = node('div', 'agent-browser-ring');
    Object.assign(made.style, { left: `${x}px`, top: `${y}px` });
    layer.append(made);
    setTimeout(() => made.remove(), RING_MS);
  }
  function frame(box) {
    target = box;
    outline.hidden = !box;
    if (box) Object.assign(outline.style, { left: `${box.x - 3}px`, top: `${box.y - 3}px`, width: `${box.width + 6}px`, height: `${box.height + 6}px` });
  }

  client.addEventListener('act', ({ detail: { what } }) => {
    if (what.box) frame(what.box);
    if (what.spot) point(what.spot);
    if (what.ripple) { point(what.ripple); ring(what.ripple); }
    if (what.caption) caption = what.caption;
    paint();
  });

  // Whether the person can see the browser: then the agent's pointer takes its time (worker.js `pace`).
  let seen = false;
  const tell = () => { if (element.dataset.ready) void run('screen', { on: seen && !document.hidden }); };
  const watcher = new IntersectionObserver((entries) => { seen = entries.at(-1).isIntersecting; tell(); });
  watcher.observe(stage);
  document.addEventListener('visibilitychange', tell);

  return {
    /** The canvas was replaced: the browser starts (again). */
    lay() { stage.append(layer); now = null; frame(null); pointer.hidden = true; paint(); },
    ready: tell,
    draw({ control, tabs }) {
      const shown = tabs.find(({ active }) => active)?.id ?? 0;
      const next = JSON.stringify([control, shown]);
      if (next === drawn) return;
      drawn = next;
      if (shown !== tab) { tab = shown; frame(null); pointer.hidden = true; caption = ''; }
      now = control;
      paint();
    },
    /** A call ended, or the question about a control was answered. */
    done() { frame(null); caption = ''; paint(); },
    close() { watcher.disconnect(); document.removeEventListener('visibilitychange', tell); },
  };
}
