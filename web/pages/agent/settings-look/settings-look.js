'use strict';
// The agent settings look: the page frame the Models and Abilities pages share, a title in the
// display serif over the page's own cards. It only arranges; every control inside keeps its own
// module, data and save path. Styles: settings-look.css, scoped to .agent-look.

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
