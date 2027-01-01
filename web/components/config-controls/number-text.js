'use strict';
// How the number stepper (createStepper) writes a number: with a comma at every thousand, "4,000".
// The value it reports and saves stays the plain number.

/** A number, or its text, with commas; '' for nothing. */
export function numberText(value) {
  if (value === '' || value == null) return '';
  const number = Number(value);
  return Number.isFinite(number) ? number.toLocaleString('en-US', {maximumFractionDigits: 10}) : '';
}

/** The number a field's text says: 0 when empty, NaN when it is none. A lone "0,5" is a decimal comma. */
export function textNumber(text) {
  const typed = String(text).trim();
  return Number(/^-?0,\d+$/.test(typed) ? typed.replace(',', '.') : typed.replace(/[,\s]/g, ''));
}

/** Text being typed with its commas put right, and where the caret at `caret` goes. Anything that is not
 *  only digits and commas is left as it is. */
export function groupTyped(text, caret = text.length) {
  const [, minus, digits] = /^\s*(-?)([\d,\s]*)$/.exec(text) || [];
  if (digits === undefined) return {text, caret};
  const grouped = minus + digits.replace(/[,\s]/g, '').replace(/\B(?=(\d{3})+$)/g, ',');
  let left = text.slice(0, caret).replace(/[,\s]/g, '').length, at = 0;
  while (left > 0 && at < grouped.length) if (grouped[at++] !== ',') left--;
  return {text: grouped, caret: at};
}
