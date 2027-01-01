'use strict';
// Completes web addresses a person types: "google.com" becomes "https://www.google.com", and
// "dev.webagent.live", which already names one of a site's own hosts, becomes
// "https://dev.webagent.live". An address typed with https:// (or http://) keeps its host as typed.
// The rows of addresses (config-rows.js createAddressRow) use this.

// Endings of two parts under which a site's own name is the third: example.co.uk is a whole site.
const SECOND = new Set(['ac', 'co', 'com', 'edu', 'gob', 'gov', 'ltd', 'me', 'ne', 'net', 'or', 'org', 'plc', 'sch']);
const HOST = /^(?=.{1,253}$)([a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?\.)+[a-z0-9]([a-z0-9-]*[a-z0-9])?$/;
const NUMBERS = /^\d{1,3}(\.\d{1,3}){3}$/;

/** Whether `host` is a whole site (example.com, example.co.uk), not one of its subdomains. */
function wholeSite(host) {
  const parts = host.split('.');
  if (NUMBERS.test(host) || parts[0] === 'www') return false;
  return parts.length === 2 || (parts.length === 3 && parts[2].length === 2 && SECOND.has(parts[1]));
}

/** The whole address for what was typed, or '' when that is no web address. `page` keeps the path and
 *  what follows it; without it only the website is left. */
export function completeAddress(text, { page = false } = {}) {
  const typed = String(text).trim();
  // "https:/x" and "https:x" are slips for "https://x".
  const [, scheme = '', rest] = /^(?:(https?):\/*)?(.*)$/i.exec(typed) || [];
  if (!rest || /\s/.test(rest)) return '';
  let url;
  try { url = new URL((scheme || 'https').toLowerCase() + '://' + rest.replace(/^\/+/, '')); } catch { return ''; }
  if (url.username || url.password) return '';
  const local = url.hostname === 'localhost';
  if (!local && !HOST.test(url.hostname)) return '';
  if (!scheme) {
    if (local) url.protocol = 'http:';
    else if (wholeSite(url.hostname)) url.hostname = 'www.' + url.hostname;
  }
  return page ? url.href.replace(/^(https?:\/\/[^/?#]+)\/$/, '$1') : url.origin;
}

/** What a row of addresses holds: how a saved one is shown, what is saved for a shown one ('' when it is no
 *  address), and what stands between two in a saved list. */
export const ADDRESSES = {
  /** Websites, exactly: https://www.example.com is not https://example.com. */
  website: { show: (saved) => saved, complete: (text) => completeAddress(text), save: (shown) => shown, between: /[\s,]+/ },
  page: { show: (saved) => saved, complete: (text) => completeAddress(text, { page: true }), save: (shown) => shown, between: /\s+/ },
  /** Sites with their subdomains, saved as hosts: "www." stands for the whole site, so it is not saved. */
  site: {
    show: (saved) => completeAddress(saved.replace(/^\*\./, '')) || saved,
    complete: (text) => completeAddress(text.trim().replace(/^\*\./, '')).replace(/:\d+$/, ''),
    save: (shown) => new URL(shown).hostname.replace(/^www\.(?=[^.]+\.)/, ''),
    between: /[\s,;\uff0c\u3001]+/,
  },
};
