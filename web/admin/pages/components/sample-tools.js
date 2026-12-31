// What the samples of the Components page share: small element helpers, the row of choices over a sample
// and the stage it redraws. The samples are in samples.js, chat-parts.js and chat-panels.js.

import { createSelect, createSwitch } from '../../../components/config-controls/config-controls.js';
import { stampedModule } from '../../../shell/version.js';

export const COMPONENTS_BASE = new URL('../../../components/', import.meta.url);
export const CHAT_BASE = new URL('../../../chat/', import.meta.url);

export function node(tag, className = '', text = '') {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
}

export const paragraph = (className, text) => node('p', className, text);

/** A plain button that runs `press`. */
export function pressable(label, press) {
  const button = Object.assign(node('button', 'btn', label), { type: 'button' });
  button.addEventListener('click', () => press(button));
  return button;
}

/** Adds a part's own stylesheet once, so its sample paints as it does in the app. */
export function linkCss(href) {
  const { pathname } = new URL(href, document.baseURI);
  // The app's page links the same file with its version after it.
  if ([...document.querySelectorAll('link[rel="stylesheet"]')].some((link) => new URL(link.href).pathname === pathname)) return;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
}

/** Imports one of the app's modules by its place under web/chat/. */
export const chatModule = (path) => import(stampedModule(new URL(path, CHAT_BASE).href));

/** Draws a sample with the component's own module (a path from this folder); one that cannot draw says so. */
export async function live(body, path, draw) {
  try {
    await draw(await import(stampedModule(new URL(path, import.meta.url).href)));
  } catch (error) {
    failed(body, error);
  }
}

/** Says in a sample's place that it could not be drawn. The tests fail on `data-sample-failed`. */
export function failed(body, error) {
  console.warn('components: a sample was not drawn:', error);
  const text = paragraph('card-note', 'This sample could not be drawn.');
  text.dataset.sampleFailed = error?.message || 'unknown';
  body.replaceChildren(text);
}

/** Runs `draw` the first time `body` has a width: a part that measures itself needs to be on the page. */
export function whenShown(body, draw) {
  const watcher = new ResizeObserver(() => {
    if (!body.clientWidth) return;
    watcher.disconnect();
    draw();
  });
  watcher.observe(body);
}

/**
 * A stage that redraws without a flicker: `redraw(draw)` fills a new, unseen stage and then swaps it in.
 * Only the newest redraw is shown.
 */
export function createStage(body, className = '') {
  const box = node('div', 'g-stage-box');
  body.append(box);
  let newest = 0;
  return async (draw) => {
    const turn = ++newest;
    const next = node('div', ('g-stage is-drawing ' + className).trim());
    box.append(next);
    try {
      await draw(next);
    } catch (error) {
      failed(next, error);
    }
    if (turn !== newest) { next.remove(); return null; }
    next.classList.remove('is-drawing');
    for (const old of [...box.children]) if (old !== next && !old.classList.contains('is-drawing')) old.remove();
    return next;
  };
}

/**
 * The choices that show a part's different looks: a menu for each entry with `options`
 * ([value, label] pairs), a switch for the others. Returns the row; `onChange(values)` gets every value.
 */
export function choiceRow(choices, values, onChange) {
  const row = node('div', 'g-row g-choices');
  for (const { key, label, options } of choices) {
    const change = (value) => { values[key] = value; onChange(values); };
    const control = options
      ? createSelect({ label, options, value: String(values[key]), onChange: change })
      : createSwitch({ label, value: values[key], onChange: change });
    const holder = options ? node('label', 'g-choice', label) : control.element;
    if (options) holder.append(control.element);
    else { holder.classList.add('g-choice'); holder.append(node('span', '', label)); }
    holder.dataset.option = key;
    row.append(holder);
  }
  return row;
}

/** The first value of every choice: `value`, else a menu's first option, else off. */
export const firstValues = (choices) => Object.fromEntries(choices.map(({ key, options, value }) => [key, value ?? (options ? options[0][0] : false)]));

/** A sample with choices over it: `draw(stage, values)` runs once and again after each change. */
export function withChoices(body, choices, draw) {
  const values = firstValues(choices);
  const row = choiceRow(choices, values, () => void redraw((stage) => draw(stage, values)));
  body.append(row);
  const redraw = createStage(body);
  return redraw((stage) => draw(stage, values));
}
