'use strict';
// One field of a chat mode as a config row (mode-rules.js holds the fields themselves).
import {createLongTextRow, createTextRow} from '../../../components/config-rows/config-rows.js';

export {MODE_FIELDS, modeChange, modeTitle, modesOf} from './mode-rules.js';

/**
 * One field of a mode in `list`. Every edit goes to `change(text)` at once (the page's save pill
 * keeps it until Save). Returns the text input or text area.
 */
export function addModeField(list, {key, word, long, told, ...options}, {value = '', disabled = false, change}) {
  const settings = {...options, key, value, disabled, hover: false, form: {register() {}, set: (_, next, first) => {
    if (!first) change(next);
  }}};
  return (long ? createLongTextRow : createTextRow)(list, settings).control;
}
