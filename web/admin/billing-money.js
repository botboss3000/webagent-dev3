'use strict';
// Amounts of the private billing service as an administrator types and reads them. Prices are whole
// millionths of a dollar per million tokens and balances whole cents, so nothing here rounds what
// somebody typed: an amount with more digits than that is refused.

const MOST_PRICE = 10_000_000_000;

/** `text` as millionths of a dollar, or null when it is not a price. */
export function priceOf(text) {
  const value = String(text).trim().replaceAll(',', '');
  if (!/^\d{1,5}(\.\d{1,6})?$/.test(value)) return null;
  const [whole, part = ''] = value.split('.');
  const micros = Number(whole) * 1_000_000 + Number(part.padEnd(6, '0'));
  return micros <= MOST_PRICE ? micros : null;
}

/** `text` as cents, or null when it is not an amount. `minus` allows one below zero. */
export function centsOf(text, {minus = false} = {}) {
  const value = String(text).trim().replaceAll(',', '');
  const match = /^(-?)(\d{1,6})(?:\.(\d{1,2}))?$/.exec(value);
  if (!match || (match[1] && !minus)) return null;
  const cents = Number(match[2]) * 100 + Number((match[3] || '').padEnd(2, '0'));
  return match[1] && cents ? -cents : cents;
}

/** `text`, a percentage, as hundredths of a percent, or null. */
export function markupOf(text) {
  const value = String(text).trim();
  if (!/^\d{1,4}(\.\d{1,2})?$/.test(value)) return null;
  const [whole, part = ''] = value.split('.');
  const markup = Number(whole) * 100 + Number(part.padEnd(2, '0'));
  return markup <= 100_000 ? markup : null;
}

/** Millionths of a dollar as a number to type: at least two decimals and no needless ones. */
export const priceText = (micros) => (micros / 1_000_000).toFixed(6).replace(/(\.\d\d\d*?)0+$/, '$1');
export const markupText = (markup) => String(markup / 100);
export const dollars = (cents) => (cents < 0 ? '-$' : '$') + (Math.abs(cents) / 100).toLocaleString('en-US', {minimumFractionDigits: 2});

/** What owners pay for a price with `markup` on it: rounded up to a whole millionth, as billing does. */
export const withMarkup = (micros, markup) => Math.ceil((micros * (10_000 + markup)) / 10_000);
