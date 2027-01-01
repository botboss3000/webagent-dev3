'use strict';

// The input for one chat setting (an option of designer-model.js): a slider with its number, a dropdown,
// a switch, a colour with its light and dark side, a corner or spacing list, or a text. The Chat designer
// and the Components page both draw their settings with it, so a new kind of setting shows in both.
// Styles: the `.cd-` input rules in designer.css.

import {boxText, isNone, pickerHex} from '../../../components/appearance/appearance-model.js';
import {COLOUR_TONES, colourChoice, freeValue, parseList, parseRadius, parseSpaces, titleOf} from './designer-model.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** The kinds the Chat designer draws itself, as they need the agent's layout or its pictures. */
export const DESIGNER_ONLY = new Set(['slots', 'image', 'art']);

/**
 * The elements of one setting's input. `option` is {spec, noneAllowed}, `value` what it shows, `name` what it is
 * called aloud and `styles` the names a surface style can take. `commit(value)` gets a finished change
 * (undefined takes the setting's own value away), `live(value)` each step while a slider or colour moves.
 */
export function settingInput({option, value, name, styles = [], commit, live = commit}) {
  const {spec} = option;
  const named = element => { element.setAttribute('aria-label', name); return element; };
  const problem = node('span', 'cd-problem');
  problem.setAttribute('role', 'alert');
  const guarded = parse => text => {
    problem.textContent = '';
    try { commit(parse(text)); } catch (failure) { problem.textContent = failure.message; }
  };
  const select = (options, current, onChange) => {
    const element = named(node('select', 'ac-input ac-input-sm cd-select'));
    for (const [key, label] of options) element.append(Object.assign(node('option', '', label), {value: key}));
    if (![...element.options].some(item => item.value === current)) element.append(Object.assign(node('option', '', current), {value: current}));
    element.value = current;
    element.addEventListener('change', () => onChange(element.value));
    return element;
  };
  const unset = [['', 'Not set']];
  const noneOption = option.noneAllowed ? [['$none', 'None']] : [];
  const fromWord = word => (word === '' ? undefined : word === '$none' ? {$none: true} : word);
  const wordOf = current => (current === undefined || current === null ? '' : isNone(current) ? '$none' : String(current));
  switch (spec.kind) {
    case 'number': {
      if (isNone(value)) return [select([...unset, ['$none', 'None'], ['set', 'Set a value']], '$none', next => commit(next === 'set' ? spec.min : fromWord(next)))];
      const range = named(node('input', 'cd-range'));
      Object.assign(range, {type: 'range', min: spec.min, max: spec.max, step: spec.step});
      range.value = typeof value === 'number' ? value : spec.min;
      if (typeof value !== 'number') range.classList.add('is-unset');
      const field = node('input', 'ac-input ac-input-sm cd-number');
      Object.assign(field, {type: 'number', min: spec.min, max: spec.max, step: spec.step, value: typeof value === 'number' ? value : '', placeholder: '–'});
      field.setAttribute('aria-label', name + ' value');
      range.addEventListener('input', () => { field.value = range.value; range.classList.remove('is-unset'); live(Number(range.value)); });
      range.addEventListener('change', () => commit(Number(range.value)));
      field.addEventListener('change', () => commit(field.value === '' ? undefined : Math.min(spec.max, Math.max(spec.min, Number(field.value)))));
      const out = [range, field];
      if (spec.unit) out.push(node('span', 'cd-unit', spec.unit));
      return out;
    }
    case 'select': return [select([...unset, ...noneOption, ...spec.options], wordOf(value), next => commit(fromWord(next)))];
    case 'style': {
      const names = [...styles].sort();
      return [select([...unset, ...noneOption, ...names.map(item => [item, titleOf(item)])], wordOf(value), next => commit(fromWord(next)))];
    }
    case 'toggle': {
      const label = node('label', 'conn-toggle-wrap');
      const input = named(node('input', 'conn-toggle'));
      input.type = 'checkbox';
      input.checked = value === true;
      input.addEventListener('change', () => commit(input.checked));
      label.append(input, Object.assign(node('span', 'conn-toggle-track'), {ariaHidden: 'true'}));
      return [label];
    }
    case 'colour': {
      const choice = colourChoice(value);
      const words = [...COLOUR_TONES.map(tone => [tone, titleOf(tone)]), ...(spec.words || []).map(word => [word, titleOf(word)])];
      const current = choice.mode === 'pair' ? 'custom' : choice.mode === 'none' ? '$none' : choice.mode === 'word' ? choice.word : '';
      const out = [select([...unset, ...noneOption, ...words, ['custom', 'Custom colour…']], current, next => {
        if (next !== 'custom') { commit(fromWord(next)); return; }
        commit({light: '#ffffff', dark: '#1f1f1f'});
      })];
      if (choice.mode === 'pair') {
        for (const side of ['light', 'dark']) {
          const swatch = node('input', 'cd-swatch');
          swatch.type = 'color';
          swatch.value = pickerHex(choice[side]) || (side === 'light' ? '#ffffff' : '#1f1f1f');
          swatch.title = (side === 'light' ? 'Light' : 'Dark') + ' theme colour';
          swatch.setAttribute('aria-label', name + ': ' + side + ' theme colour');
          swatch.addEventListener('input', () => live({...{light: choice.light, dark: choice.dark}, [side]: swatch.value}));
          swatch.addEventListener('change', () => commit({light: choice.light, dark: choice.dark, [side]: swatch.value}));
          out.push(swatch);
        }
      }
      return out;
    }
    case 'radius': {
      const field = named(node('input', 'ac-input ac-input-sm cd-text'));
      Object.assign(field, {value: Array.isArray(value) ? value.join(' ') : value ?? '', placeholder: '12, pill or 4 corners'});
      field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined) : guarded(parseRadius)(field.value)));
      return [field, problem];
    }
    case 'box': {
      const field = named(node('input', 'ac-input ac-input-sm cd-text'));
      Object.assign(field, {value: boxText(value), placeholder: spec.placeholder || '8 or 0 8 8 8'});
      field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined)
        : guarded(text => parseSpaces(text, spec))(field.value)));
      return [field, problem];
    }
    case 'json': case 'readonly': {
      if (Array.isArray(value) && value.every(item => typeof item === 'string') && spec.kind === 'readonly') {
        const field = named(node('input', 'ac-input ac-input-sm cd-text'));
        Object.assign(field, {value: value.join(', '), placeholder: 'a, b, c'});
        field.addEventListener('change', () => commit(parseList(field.value)));
        return [field];
      }
      const area = named(node('textarea', 'ac-input ac-input-sm cd-json'));
      area.rows = 3;
      area.value = value === undefined || value === null ? '' : JSON.stringify(value);
      if (spec.hint) area.placeholder = spec.hint;
      area.addEventListener('change', () => (area.value.trim() === '' ? commit(undefined) : guarded(JSON.parse)(area.value)));
      return [area, problem];
    }
    default: {
      const field = named(node('input', 'ac-input ac-input-sm cd-text'));
      field.value = value === undefined || value === null || isNone(value) ? '' : String(value);
      field.placeholder = isNone(value) ? 'none' : 'Not set';
      field.addEventListener('change', () => commit(field.value.trim() === '' ? undefined : spec.free ? freeValue(field.value) : field.value));
      return [field];
    }
  }
}
