// The control popover panel: the shell a control's popover view is built in, and the surface
// levers several of them share. A panel is a pinned head, a scrolling body and a pinned footer
// (the Context view of Chat options was the first; the chat configurator and the Components
// page playground use it too). The levers turn one surface spec by hand: a starting recipe, the
// fill, its alpha, blur, saturate, border, elevation and highlight.
//
//   createControlPanel({ className })  -> { element, head, body, foot }
//   createSurfaceLevers({ styles, onChange, state })  -> { element, spec(), set(state), reset(), recipe(name) }
//   panelActions({ onReset, onSave, option })  -> { element, setBusy(busy), checked() }

import { createButton } from '../button/button.js';
import { createSelect } from '../config-controls/config-controls.js';

const CSS = new URL('./control-popover-panel.css', import.meta.url).href;
if (typeof document !== 'undefined' && !document.querySelector(`link[href="${CSS}"]`)) {
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

export const TONES = ['page', 'elev', 'tint', 'tint_2', 'tint_strong', 'accent', 'accent_soft', 'danger'];
export const BORDERS = ['line', 'hairline', 'strong'];
export const ELEVATIONS = [0, 1, 2, 3, 4];

/** The lever values the playground opens on. */
export const LEVER_DEFAULTS = Object.freeze({
  style: 'glass',
  fill: 'elev',
  fill_alpha: '50',
  blur: '8',
  saturate: '1.4',
  border: 'hairline',
  elevation: '2',
  highlight: 'top',
});

/** A panel: `head`, `body` and `foot` are filled by the caller; an empty head or foot hides. */
export function createControlPanel({ className = '' } = {}) {
  const element = document.createElement('div');
  element.className = `control-popover-panel ${className}`.trim();
  const head = document.createElement('div');
  head.className = 'cpp-head';
  const body = document.createElement('div');
  body.className = 'cpp-body';
  const foot = document.createElement('footer');
  foot.className = 'cpp-foot';
  element.append(head, body, foot);
  return { element, head, body, foot };
}

/** The surface spec the lever values describe; `null` keys are left out by JSON stringifying. */
export function leverSpec(state) {
  return {
    style: state.style,
    fill: state.fill === 'none' ? null : state.fill,
    fill_alpha: Number(state.fill_alpha) / 100,
    backdrop: { blur_px: Number(state.blur), saturate: Number(state.saturate) },
    elevation: Number(state.elevation),
    border: state.border === 'none' ? null : state.border,
    highlight: state.highlight === 'none' ? null : state.highlight,
  };
}

/** The lever values one shared recipe starts from. */
export function recipeLevers(name, styles) {
  const base = styles?.[name] || {};
  return {
    style: name,
    ...(base.fill && typeof base.fill === 'string' ? { fill: base.fill } : {}),
    fill_alpha: String(Math.round((base.fill_alpha ?? 1) * 100)),
    blur: String(base.backdrop?.blur_px ?? 0),
    saturate: String(base.backdrop?.saturate ?? 1),
    border: base.border || 'none',
    elevation: String(base.elevation ?? 0),
    highlight: base.highlight || 'none',
  };
}

/** The lever values a saved surface spec reads as (unknown or literal colours keep the lever's value). */
export function specLevers(spec, fallback = LEVER_DEFAULTS) {
  if (!spec || typeof spec !== 'object') return { ...fallback };
  const tone = typeof spec.fill === 'string' && TONES.includes(spec.fill) ? spec.fill : null;
  return {
    style: typeof spec.style === 'string' ? spec.style : fallback.style,
    fill: tone || (spec.fill === null ? 'none' : fallback.fill),
    fill_alpha: String(Math.round((typeof spec.fill_alpha === 'number' ? spec.fill_alpha : 1) * 100)),
    blur: String(spec.backdrop?.blur_px ?? 0),
    saturate: String(spec.backdrop?.saturate ?? 1),
    border: typeof spec.border === 'string' ? spec.border : 'none',
    elevation: String(typeof spec.elevation === 'number' ? spec.elevation : 0),
    highlight: typeof spec.highlight === 'string' ? spec.highlight : 'none',
  };
}

/* The surface levers. `onChange(spec, state)` runs after every move; a recipe pick snaps every
   lever to that recipe first. */
export function createSurfaceLevers({ styles = {}, onChange = () => {}, state: start = LEVER_DEFAULTS } = {}) {
  const state = { ...LEVER_DEFAULTS, ...start };
  let initial = { ...state };
  const element = document.createElement('div');
  element.className = 'cpp-levers';
  const fields = {};

  // Applies one lever value and refreshes its slider reading, without reporting a change.
  const setValue = (name, value) => {
    state[name] = String(value);
    const field = fields[name];
    if (!field) return;
    field.input.value = state[name];
    if (field.reading) field.reading.textContent = field.format(state[name]);
  };
  const changed = () => onChange(leverSpec(state), { ...state });

  // One labelled control; a slider also shows its current value beside the name.
  const addControl = (name, text, input, format = null) => {
    const label = document.createElement('label');
    label.className = 'cpp-control';
    const head = document.createElement('span');
    head.className = 'cpp-control-head';
    const title = document.createElement('span');
    title.className = 'cpp-control-name';
    title.textContent = text;
    head.append(title);
    let reading = null;
    if (format) {
      reading = document.createElement('span');
      reading.className = 'cpp-reading';
      reading.textContent = format(state[name]);
      head.append(reading);
    }
    input.dataset.lever = name;
    label.append(head, input);
    element.append(label);
    fields[name] = { input, reading, format };
  };

  // A choice lever: the app's own dropdown (config-controls createSelect, the one setting rows
  // use), whose list floats over the page, so a popover's scroll never clips it.
  const choose = (name, text, options) => {
    const select = createSelect({
      label: text,
      options: options.map((option) => [option, option]),
      value: state[name],
      onChange(value) {
        if (name === 'style') return recipe(value);
        setValue(name, value);
        changed();
      },
    });
    addControl(name, text, select.input);
  };

  const slide = (name, text, min, max, step, format) => {
    const input = document.createElement('input');
    input.type = 'range';
    input.className = 'cpp-field cpp-range';
    Object.assign(input, { min, max, step });
    input.value = state[name];
    input.addEventListener('input', () => {
      setValue(name, input.value);
      changed();
    });
    addControl(name, text, input, format);
  };

  const recipeNames = Object.keys(styles);
  if (!recipeNames.includes(state.style)) recipeNames.unshift(state.style);
  choose('style', 'Recipe', ['custom', ...recipeNames.filter((name) => name !== 'custom')]);
  choose('fill', 'Fill', ['none', ...TONES]);
  slide('fill_alpha', 'Fill alpha', '0', '100', '5', (value) => `${value}%`);
  slide('blur', 'Blur', '0', '24', '1', (value) => `${value}px`);
  slide('saturate', 'Saturate', '1', '2', '0.1', (value) => Number(value).toFixed(1));
  choose('border', 'Border', ['none', ...BORDERS]);
  choose('elevation', 'Elevation', ELEVATIONS.map(String));
  choose('highlight', 'Highlight', ['none', 'top', 'inner']);

  // Snaps every lever to a shared recipe, so a known look can be a starting point.
  function recipe(name) {
    for (const [key, value] of Object.entries(recipeLevers(name, styles))) setValue(key, value);
    changed();
  }

  return {
    element,
    spec: () => leverSpec(state),
    values: () => ({ ...state }),
    // Sets the levers (and what reset returns to) without reporting a change.
    set(next) {
      for (const [key, value] of Object.entries({ ...LEVER_DEFAULTS, ...next })) setValue(key, value);
      initial = { ...state };
    },
    reset() {
      for (const [key, value] of Object.entries(initial)) setValue(key, value);
    },
    recipe,
  };
}

/* The footer's actions: an optional checkbox line above Reset and Save. `option` is
   `{ label, hint, disabled }`; Save is the primary button. */
export function panelActions({ onReset, onSave, option = null }) {
  const element = document.createElement('div');
  element.className = 'cpp-actions';
  let box = null;
  if (option) {
    const line = document.createElement('label');
    line.className = 'cpp-option';
    box = document.createElement('input');
    box.type = 'checkbox';
    box.disabled = option.disabled === true;
    const text = document.createElement('span');
    text.textContent = option.label;
    line.append(box, text);
    if (option.hint) {
      const hint = document.createElement('span');
      hint.className = 'cpp-option-hint';
      hint.textContent = option.hint;
      line.append(hint);
    }
    element.append(line);
  }
  const row = document.createElement('div');
  row.className = 'cpp-buttons';
  const reset = createButton({ size: 'lg', label: 'Reset', className: 'cpp-reset', onPress: () => onReset?.() });
  const save = createButton({ kind: 'primary', size: 'lg', label: 'Save', className: 'cpp-save', onPress: () => onSave?.() });
  row.append(reset.element, save.element);
  element.append(row);
  return {
    element,
    checked: () => box?.checked === true,
    setBusy(busy) {
      reset.element.disabled = busy;
      save.element.disabled = busy;
      save.setLabel(busy ? 'Saving…' : 'Save');
    },
  };
}
