'use strict';
// What every Manage account section is built from. The rows, fields, buttons and forms are the shared
// config rows (components/config-rows); this file only arranges them, and holds the one "confirm it is
// you" step that adding, changing or removing a way to sign in asks for.
import { createActionRow, createConfigForm, createConfigList, createTextRow } from '../../components/config-rows/config-rows.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { passkeyReauth, passkeysSupported } from '../../components/passkey/passkey.js';

export function node(tag, text = '', cls = '') {
  const n = document.createElement(tag);
  if (text) n.textContent = text;
  if (cls) n.className = cls;
  return n;
}

export const help = (text) => node('p', text, 'account-help');
export const heading = (text) => node('h3', text, 'account-subtitle');
export const status = () => { const n = node('p', '', 'account-help'); n.setAttribute('role', 'status'); return n; };
/** Shows `text` in a status line; an error is red. */
export function say(line, text = '', error = false) { line.textContent = text; line.classList.toggle('is-error', error); }
/** Rows directly on the page, without a frame. */
export const rows = (label = '') => createConfigList(document.createElement('div'), { label, plain: true });

/** One shared button: kind is 'primary', 'danger', 'ghost' or ''. */
export function button(label, kind = '', onClick = null) {
  const b = node('button', label, 'ac-btn' + (kind ? ' ac-btn-' + kind : ''));
  b.type = 'button';
  b.addEventListener('click', requestTouchVibration);
  if (onClick) b.addEventListener('click', onClick);
  return b;
}
export const actions = (...buttons) => { const box = node('div', '', 'cfr-actions'); box.append(...buttons.filter(Boolean)); return box; };

/** One thing in `list`: its name, a line about it and its buttons as [label, onClick, kind]. A failed
 *  action says why under the row. */
export function item(list, title, hint, buttons = [], { tag = '', warning = '' } = {}) {
  const made = createActionRow(list, { title, hint: hint || ' ', hover: false, actions: buttons.map(([label, onClick, kind = '']) => ({ label, onClick, kind })) });
  if (tag) made.row.querySelector('.ac-ability-name').append(' ', node('span', tag, 'badge'));
  if (warning) made.row.querySelector('.ac-ability-desc').append(document.createElement('br'), node('span', warning, 'account-warning'));
  return made;
}

/** "Dec 23", with the year only when it is half a year away or more. */
export function day(seconds) {
  if (!seconds) return 'never';
  const date = new Date(seconds * 1000), year = Math.abs(Date.now() / 1000 - seconds) > 180 * 86400;
  return date.toLocaleDateString(undefined, { month: 'short', day: 'numeric', ...(year ? { year: 'numeric' } : {}) });
}

/** "just now", "today", "yesterday" or the date. */
export function lately(seconds) {
  if (!seconds) return 'never';
  if (Date.now() / 1000 - seconds < 600) return 'just now';
  const midnight = new Date().setHours(0, 0, 0, 0) / 1000;
  return seconds >= midnight ? 'today' : seconds >= midnight - 86400 ? 'yesterday' : day(seconds);
}

/**
 * The shared config form with its fields under their titles, as in the sidebar's sign-in form.
 * `fields` are {key, title, hint, value, type, autocomplete, placeholder, maxLength, inputMode}; `save` gets
 * their values; an error it throws with `quiet` set shows without red. `extra` buttons stand before the save button. Enter saves.
 */
export function form(host, { fields, label = 'Save', danger = false, save, saved = true, extra = [] }) {
  const list = createConfigList(host, { plain: true });
  const made = createConfigForm(host, { saveLabel: label, showDirty: false, showSaved: saved, onSave: async (values) => {
    try { await save(values); } catch (error) { if (error.quiet) setTimeout(() => { line.dataset.state = ''; }); throw error; }
  } });
  const row = {};
  for (const { key, title, hint, value = '', type = 'text', autocomplete = 'off', placeholder = '', maxLength = 1024, inputMode = '' } of fields) {
    row[key] = createTextRow(list, { title, hint, value, placeholder, maxLength, stacked: true, hover: false, key, form: made });
    Object.assign(row[key].control, { type, autocomplete, id: 'account-' + key });
    if (inputMode) row[key].control.inputMode = inputMode;
  }
  made.attach();
  const go = made.element.querySelector('.ac-btn-primary');
  if (danger) go.classList.replace('ac-btn-primary', 'ac-btn-danger');
  go.before(...extra);
  host.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.defaultPrevented && !event.isComposing && event.target.matches('input') && list.contains(event.target)) { event.preventDefault(); if (!go.disabled) go.click(); }
  });
  const line = made.element.querySelector('.cfr-form-state');
  return { row, go, list, bar: made.element, value: (key) => row[key].getValue(),
    set: (key, value, initial = false) => { row[key].setValue(value); made.set(key, value, initial); },
    say: (text, error = false) => { line.textContent = text; line.dataset.state = error ? 'error' : ''; } };
}

/**
 * Asks for a fresh proof, then runs `next(password, values)`. `factors` is GET /auth/second-factors.
 * One of the account's passkeys is a proof on its own; the password needs a code too once the
 * authenticator is on, and is no proof at all when a passkey is the only second factor.
 * both: the password and a passkey or code together (changing a confirmed email address).
 * plain: the password goes to `next` without a proof request (the first email address).
 */
export function confirmStep({ request, factors, text, label = 'Continue', danger = false, both = false, plain = false, fields = [], check = () => {}, next, cancel }) {
  const box = node('div', '', 'account-section');
  if (text) box.append(help(text));
  const passkey = factors.passkeys > 0 && passkeysSupported();
  const byPassword = both || plain || factors.passkeys === 0 || factors.totp;
  const withCode = factors.totp && byPassword;
  const go = byPassword && (!both || factors.totp || !passkey);
  const asked = [...fields,
    ...(byPassword ? [{ key: 'confirm-password', title: 'Current password', type: 'password', autocomplete: 'current-password' }] : []),
    ...(withCode ? [{ key: 'confirm-code', title: 'Code from your authenticator app', hint: passkey ? 'Or a recovery code, or use a passkey instead.' : 'Or a recovery code.', autocomplete: 'one-time-code', inputMode: 'numeric', maxLength: 13 }] : [])];
  const values = () => Object.fromEntries(fields.map(({ key }) => [key, made.value(key)]));
  const password = () => (byPassword ? made.value('confirm-password') : '');
  const quit = button('Cancel', 'ghost', cancel);
  const use = passkey ? button(go ? 'Use a passkey' : label + ' with a passkey', go ? '' : danger ? 'danger' : 'primary', async () => {
    use.disabled = true;
    made?.say('');
    try { check(values()); await passkeyReauth(request); await next(both ? password() : '', values()); }
    catch (error) { if (made) made.say(error.message, true); else say(line, error.message, true); }
    finally { use.disabled = false; }
  }) : null;
  const line = status();
  const made = asked.length ? form(box, { fields: asked, label, danger, saved: false, extra: [quit, ...(use ? [use] : [])], save: async () => {
    check(values());
    if (!plain) {
      // Nothing typed sends no code (not counted as a wrong try); spaces inside a code go.
      const typed = withCode ? made.value('confirm-code').trim() : '', digits = typed.replace(/\s+/g, '');
      await request('/auth/reauth', 'POST', { password: password(), ...(!typed ? {} : /^\d{6}$/.test(digits) ? { code: digits } : { recovery_code: typed }) });
      // The proof lasts 10 minutes; a used code sent again would count as a wrong try.
      if (withCode) made.set('confirm-code', '');
    }
    await next(password(), values());
  } }) : null;
  if (made && !go) made.go.hidden = true;
  if (!made) box.append(...(use ? [] : [help('Use a browser that can use your passkey to confirm it is you.')]), actions(quit, use), line);
  return box;
}
