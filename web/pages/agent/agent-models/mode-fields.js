'use strict';
// One field of a chat mode as a config row (mode-rules.js holds the fields themselves).
import {createLongTextRow, createTextRow} from '../../../components/config-rows/config-rows.js';

export {MODE_FIELDS, modeChange, modeTitle, modesOf} from './mode-rules.js';

/**
 * One field of a mode in `list`. Every edit goes to `change(text)` at once (the page's save pill
 * keeps it until Save); `saved()` is the saved text. Returns the text input or text area.
 */
export function addModeField(list, {key, word, long, told, ...options}, {value = '', saved, disabled = false, change}) {
  const settings = {...options, key, value, disabled, hover: false, form: {register() {}, set: (_, next, first) => {
    if (first) return;
    const was = saved() ?? '';
    // The text editor may end its text with a line break of its own.
    change(next === was + '\n' ? was : next);
  }}};
  return long ? createLongTextRow(list, settings).editor.area : createTextRow(list, settings).control;
}
