'use strict';
// The agent settings look: the page frame the Models and Abilities pages share. A hero (a small
// "Agent settings" line, the page title in the display serif and a short lead, then summary
// chips), titled cards, and a two-column layout whose side column drops under the main one on a
// narrow screen. It only arranges and labels; every control inside keeps its own module, data
// and save path. Styles: settings-look.css, scoped to .agent-look.

const DISPLAY_CSS = '/web/vendor/fonts/display.css';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** Loads the display faces (Instrument Serif) once per document. */
export function loadDisplayFont(doc = document) {
  if (doc.querySelector('link[data-look-font]')) return;
  const link = doc.createElement('link');
  link.rel = 'stylesheet';
  link.href = DISPLAY_CSS;
  link.dataset.lookFont = '';
  doc.head.append(link);
}

/** Marks `host` as a look page and returns its hero: {element, stats, actions, setStats}.
 *  `setStats(list)` repaints the summary chips; each is a string or {text, tone, title}
 *  with tone 'accent', 'warning' or 'danger'. */
export function lookHero(host, {eyebrow = 'Agent settings', title, lead = ''} = {}) {
  host.classList.add('agent-look');
  loadDisplayFont(host.ownerDocument || document);
  const element = node('header', 'look-hero');
  const text = node('div', 'look-hero-text');
  text.append(node('p', 'look-eyebrow', eyebrow), node('h1', 'look-title', title));
  if (lead) text.append(node('p', 'look-lead', lead));
  const stats = node('ul', 'look-stats');
  stats.setAttribute('aria-label', title + ' summary');
  text.append(stats);
  const actions = node('div', 'look-hero-actions');
  element.append(text, actions);
  const setStats = (list = []) => {
    stats.replaceChildren(...list.filter(Boolean).map((item) => {
      const chip = typeof item === 'string' ? {text: item} : item;
      const li = node('li', 'look-stat' + (chip.tone ? ' is-' + chip.tone : ''), chip.text);
      if (chip.title) li.title = chip.title;
      return li;
    }));
    stats.hidden = !stats.childElementCount;
  };
  setStats([]);
  return {element, stats, actions, setStats};
}

/** A titled card: {element, head, body}. `hint` sits beside the title on a wide screen and
 *  under it on a phone. `level` is the heading level (2 by default). */
export function lookCard({title = '', hint = '', className = '', level = 2, id = ''} = {}) {
  const element = node('section', 'look-card' + (className ? ' ' + className : ''));
  const head = node('div', 'look-card-head');
  if (title) {
    const heading = node('h' + level, 'look-card-title', title);
    if (id) { heading.id = id; element.setAttribute('aria-labelledby', id); }
    head.append(heading);
  }
  if (hint) head.append(node('p', 'look-card-hint', hint));
  const body = node('div', 'look-card-body');
  if (title || hint) element.append(head);
  element.append(body);
  return {element, head, body};
}

/** The two-column layout: {element, main, side}. The side column follows the main one on a
 *  narrow screen; when the page is wide enough it sits to the right. */
export function lookColumns({sideLabel = ''} = {}) {
  const element = node('div', 'look-cols');
  const main = node('div', 'look-main');
  const side = node('aside', 'look-side');
  if (sideLabel) side.setAttribute('aria-label', sideLabel);
  element.append(main, side);
  return {element, main, side};
}

/** A plural count in words: count(3, 'model') is "3 models". */
export function count(n, word, plural = word + 's') {
  return n + ' ' + (n === 1 ? word : plural);
}
