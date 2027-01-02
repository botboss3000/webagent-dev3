'use strict';

// The input for one chat setting (an option of designer-model.js): a slider with its number, a dropdown,
// a switch, a colour with its light and dark side, a corner or spacing list, or a text. The Chat designer
// and the Components page both draw their settings with it, so a new kind of setting shows in both.
// Every input is one of the shared controls (config-controls.js, colour-picker.js), for a setting row.

import {boxText, isNone, pickerHex} from '../../../components/appearance/appearance-model.js';
import {createColourField} from '../../../components/colour-picker/colour-picker.js';
import {createSelect, createSlider, createSwitch} from '../../../components/config-controls/config-controls.js';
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
  const select = (options, current, onChange) => createSelect({label: name, value: current, onChange,
    options: options.some(([key]) => key === current) ? options : [...options, [current, current]]}).element;
  const unset = [['', 'Not set']];
  const noneOption = option.noneAllowed ? [['$none', 'None']] : [];
  const fromWord = word => (word === '' ? undefined : word === '$none' ? {$none: true} : word);
  const wordOf = current => (current === undefined || current === null ? '' : isNone(current) ? '$none' : String(current));
  switch (spec.kind) {
    case 'number': {
      if (isNone(value)) return [select([...unset, ['$none', 'None'], ['set', 'Set a value']], '$none', next => commit(next === 'set' ? spec.min : fromWord(next)))];
      const slider = createSlider({label: name, value, min: spec.min, max: spec.max, step: spec.step, unit: spec.unit, onInput: live, onChange: commit});
      slider.input.classList.add('cd-number');
      return [slider.element];
    }
    case 'select': return [select([...unset, ...noneOption, ...spec.options], wordOf(value), next => commit(fromWord(next)))];
    case 'style': {
      const names = [...styles].sort();
      return [select([...unset, ...noneOption, ...names.map(item => [item, titleOf(item)])], wordOf(value), next => commit(fromWord(next)))];
    }
    case 'toggle': return [createSwitch({label: name, value: value === true, onChange: commit}).element];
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
          const pair = hex => ({light: choice.light, dark: choice.dark, [side]: hex});
          const swatch = createColourField({label: name + ': ' + side + ' theme colour', value: pickerHex(choice[side]) || (side === 'light' ? '#ffffff' : '#1f1f1f'),
            onInput: hex => live(pair(hex)), onChange: hex => commit(pair(hex))});
          out.push(swatch.element);
        }
      }
      return out;
    }
    case 'radius': {
      const field = named(node('input', 'ac-input ac-input-sm'));
      Object.assign(field, {value: Array.isArray(value) ? value.join(' ') : value ?? '', placeholder: '12, pill or 4 corners'});
      field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined) : guarded(parseRadius)(field.value)));
      return [field, problem];
    }
    case 'box': {
      const field = named(node('input', 'ac-input ac-input-sm'));
      Object.assign(field, {value: boxText(value), placeholder: spec.placeholder || '8 or 0 8 8 8'});
      field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined)
        : guarded(text => parseSpaces(text, spec))(field.value)));
      return [field, problem];
    }
    case 'json': case 'readonly': {
      if (Array.isArray(value) && value.every(item => typeof item === 'string') && spec.kind === 'readonly') {
        const field = named(node('input', 'ac-input ac-input-sm'));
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
      const field = named(node('input', 'ac-input ac-input-sm'));
      field.value = value === undefined || value === null || isNone(value) ? '' : String(value);
      field.placeholder = isNone(value) ? 'none' : spec.placeholder || 'Not set';
      field.addEventListener('change', () => commit(field.value.trim() === '' ? undefined : spec.free ? freeValue(field.value) : field.value));
      return [field];
    }
  }
}
