'use strict';
// The agent settings look: the page frame the agent pages share, a title in the display serif over
// the page's own cards. It only arranges; every control inside keeps its own module, data and save
// path. Styles: settings-look.css, scoped to .agent-look; record cards in records.js/records.css.

const DISPLAY_CSS = '/web/vendor/fonts/display.css';

/** Loads the display faces (Instrument Serif) once per document. */
export function loadDisplayFont(doc = document) {
  if (doc.querySelector('link[data-look-font]')) return;
  const link = doc.createElement('link');
  link.rel = 'stylesheet';
  link.href = DISPLAY_CSS;
  link.dataset.lookFont = '';
  doc.head.append(link);
}

/** Marks `host` as a look page and returns its title element. */
export function lookHero(host, title) {
  host.classList.add('agent-look');
  loadDisplayFont(host.ownerDocument || document);
  const element = document.createElement('header');
  element.className = 'look-hero';
  const heading = document.createElement('h1');
  heading.className = 'look-title';
  heading.textContent = title;
  element.append(heading);
  return element;
}

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });

/**
 * A figure in `list`: a title and hint, its value at the row's end and, given `share` (0..1 and
 * over), a meter under them that turns amber from 80 % and red when full. Returns the row.
 */
export function figureRow(list, title, hint, value, share = null) {
  const item = node('div', 'list-row cfr-row cfr-no-hover figure-row');
  const label = node('div', 'list-text');
  label.append(node('div', 'list-title', title));
  if (hint) label.append(node('div', 'list-hint', hint));
  item.append(label, node('span', 'figure-value', value));
  if (share != null) {
    const meter = node('span', 'figure-meter');
    const fill = node('span', 'figure-meter-fill');
    const percent = Math.round(share * 100);
    fill.style.width = Math.min(100, percent) + '%';
    meter.dataset.level = share >= 1 ? 'full' : share >= 0.8 ? 'high' : 'ok';
    for (const [name, value] of [['role', 'meter'], ['aria-valuenow', percent], ['aria-valuemin', 0], ['aria-valuemax', 100], ['aria-label', title]]) meter.setAttribute(name, String(value));
    meter.append(fill);
    item.append(meter);
  }
  list.append(item);
  return item;
}
