'use strict';
// MODEL-DETAIL-COLUMNS: what a column of the model table (model-table.js) shows and does. A model has no
// opened details where the table has these: each detail is a cell. A value that can change is underlined;
// pressing it changes it in place (a number, a switch) or opens a small popover (effort, backups, a choice).
//
//   const cells = createModelCells(api);     // `api` is the table's own (see mountModelTable)
//   cells.columns.effort                     // {key, label, title, width, paint(cell, p, info)}
//   cells.value(cell, p, {text, title, edit})  // paints a page's own column, see `edit` below
//
// edit: {kind: 'number', name, current: n | null, placeholder, save(n | undefined)}
//     | {kind: 'choice', name, options: [[value, text]], current, save(value)}; none for a read-only value.
import { openPopover } from '../popover/popover.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { advanceDeleteBtn, resetDeleteBtn } from './delete-control.js';
import { _flashSaveCheck, _markSaving } from './dom-utils.js';
import { createEffortSlider, effortLabel } from './effort-slider.js';

const EFFORT = { none: 'None', minimal: 'Min', low: 'Low', medium: 'Med', high: 'High', xhigh: 'X-Hi', max: 'Max' };
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });

/** "350,000", "350K" or "1.5m" as a number; undefined when empty, NaN when it is none of these. */
export function typedNumber(text) {
  const typed = String(text).trim().replace(/[,\s]/g, '');
  if (!typed) return undefined;
  const match = /^(\d+(?:\.\d+)?)([km]?)$/i.exec(typed);
  return match ? Math.round(Number(match[1]) * ({ k: 1e3, m: 1e6 }[match[2].toLowerCase()] || 1)) : NaN;
}

/** While `input` is open, a press outside it only ends the editing (`end()`): it opens, presses or drags
 * nothing under it, as with an open popover. A finger ends it with a tap, so a swipe still scrolls.
 * Returns the function that stops watching. */
function endOnPressOutside(input, end) {
  const press = event => {
    if (event.target === input || event.button > 0) return;
    const touch = event.pointerType === 'touch';
    const swallow = click => { stop(); click.preventDefault(); click.stopPropagation(); if (touch) end(); };
    const stop = () => {
      document.removeEventListener('click', swallow, true);
      document.removeEventListener('pointerup', lapse, true);
      document.removeEventListener('pointercancel', stop, true);
      document.removeEventListener('pointerdown', stop, true);
    };
    const lapse = () => setTimeout(stop, 400);   // a press that ends in no click
    event.preventDefault();
    event.stopPropagation();
    document.addEventListener('click', swallow, true);
    document.addEventListener('pointerup', lapse, true);
    document.addEventListener('pointercancel', stop, true);
    document.addEventListener('pointerdown', stop, true);
    if (!touch) end();
  };
  document.addEventListener('pointerdown', press, true);
  return () => document.removeEventListener('pointerdown', press, true);
}

export function createModelCells(api) {
  const editable = api.editable;

  // Plain text; a blank value shows a dash.
  function plain(cell, text, title) {
    cell.textContent = text || '—';
    cell.title = title;
  }
  // Text that is pressed. The button outlives a repaint, so a popover it opened keeps its anchor.
  function press(cell, text, title, onPress, { view = false, name = title } = {}) {
    let button = cell.querySelector(':scope > .mt-cell-button');
    if (!button) {
      button = node('button', 'mt-cell-button');
      button.type = 'button';
      if (view) button.dataset.viewOnly = '';   // it changes nothing, so someone who can't edit may press it
      button.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); button._press(button); });
      cell.replaceChildren(button);
    }
    cell.title = '';
    button._press = onPress;
    button.textContent = text;
    button.title = title;
    button.setAttribute('aria-label', name + ': ' + text);
    return button;
  }

  /** A popover from a cell's button; pressed again, the button closes it. */
  function open(button, content, label, width = 280) {
    if (button._popover) { button._popover.close(); return null; }
    const shown = button._popover = openPopover({ anchor: button, content, label, placement: 'auto', align: 'end', width, closeOnScroll: true,
      onClose: () => { button._popover = null; api.opened(null); } });
    api.opened(() => shown.close());
    return shown;
  }
  async function saveIn(cell, task) {   // resolves to whether it was saved
    _markSaving(cell);
    try { await task(); api.refresh(); _flashSaveCheck(cell, api.saved); return true; }
    catch (error) {
      _flashSaveCheck(cell, api.saved);
      // The cell is too small to say why, so a popover does.
      const button = cell.querySelector(':scope > .mt-cell-button');
      if (button && !button._popover) open(button, node('p', 'popover-text', error?.message || 'That could not be saved.'), 'Not saved');
      return false;
    }
  }

  /** Swaps `shown` for a field in `host`: Enter or leaving it commits, Escape puts `shown` back. A press
   * outside only leaves it; the next one does what it says. */
  function field(host, shown, { value, placeholder = '', name, numeric = false, commit }) {
    const input = node('input', 'ac-input mt-cell-field' + (numeric ? ' is-number' : ''));
    Object.assign(input, { type: 'text', autocomplete: 'off', placeholder, value, maxLength: 120 });
    if (numeric) input.inputMode = 'numeric';
    input.setAttribute('aria-label', name);
    host.classList.add('is-editing');
    shown.replaceWith(input);
    input.focus();
    input.select();
    let done = false;
    const finish = keep => {
      if (done) return;       // Escape, then the blur that follows it
      done = true;
      unwatch();
      const text = input.value.trim();
      input.replaceWith(shown);
      host.classList.remove('is-editing');
      if (keep && text !== value) commit(text);
    };
    input.addEventListener('keydown', event => {
      event.stopPropagation();
      if (event.key === 'Enter') { event.preventDefault(); finish(true); shown.focus?.(); }
      else if (event.key === 'Escape') { event.preventDefault(); finish(false); shown.focus?.(); }
    });
    input.addEventListener('blur', () => finish(true));
    const unwatch = endOnPressOutside(input, () => finish(true));
    for (const type of ['click', 'pointerdown']) input.addEventListener(type, event => event.stopPropagation());
  }

  function choose(cell, button, edit) {
    const menu = node('div', 'popover-menu');
    menu.setAttribute('role', 'menu');
    menu.append(node('div', 'popover-title', edit.name));
    for (const [value, text] of edit.options) {
      const item = node('button', 'popover-item' + (value === edit.current ? ' is-checked' : ''));
      item.type = 'button';
      item.setAttribute('role', 'menuitemradio');
      item.setAttribute('aria-checked', String(value === edit.current));
      item.append(node('span', '', text), node('span', 'popover-check', '✓'));
      item.addEventListener('click', event => {
        requestTouchVibration(event);
        button._popover?.close();
        if (value !== edit.current) saveIn(cell, () => edit.save(value));
      });
      menu.append(item);
    }
    open(button, menu, edit.name, 220);
  }

  /** Paints a page's own column. */
  function value(cell, p, { text, title, edit = null }) {
    if (cell.classList.contains('is-editing')) return;
    if (!edit || !editable) { plain(cell, text, title); return; }
    press(cell, text || '—', title, button => {
      if (edit.kind === 'choice') { choose(cell, button, edit); return; }
      field(cell, button, { numeric: true, name: `${edit.name} of ${api.nameOf(p)}`, placeholder: edit.placeholder,
        value: edit.current == null ? '' : Number(edit.current).toLocaleString('en-US'),
        commit: typed => saveIn(cell, () => edit.save(typedNumber(typed))) });
    }, { name: edit.name });
  }

  const columns = {};
  const column = (key, label, width, title, paint) => { columns[key] = { key, label, width, title, paint: (cell, p, info) => paint(cell, p, info || {}, title) }; };

  // ── Changed from the table ──
  column('effort', 'Effort', 72, 'Default reasoning effort for new chats', (cell, p, info, title) => {
    const { levels, providerDefault } = api.efforts(p);
    if (!levels.length) { plain(cell, '', 'This model has no reasoning effort to set'); return; }
    const usual = p.catalog_effort || providerDefault;
    const text = p.default_effort ? EFFORT[p.default_effort] || p.default_effort : 'Def';
    const says = title + ': ' + (p.default_effort ? effortLabel(p.default_effort) : (p.catalog_effort ? 'the catalog’s' : 'the provider’s') + (usual ? ', ' + effortLabel(usual) : ''));
    if (!editable) { plain(cell, text, says); return; }
    press(cell, text, says, button => {
      const content = node('div', 'ac-pm-section mt-cell-pop');
      const wrap = node('div', 'chat-model-list-panel ac-model-effort ac-pm-effort');
      const control = createEffortSlider({ defaultName: p.catalog_effort ? 'Catalog default' : 'Provider default', onCommit: level => api.saveEffort(p, level, wrap) });
      wrap.append(control.element);
      content.append(node('span', 'ac-pm-section-title', 'Effort'), wrap);
      api.trackEffort(p, control);
      open(button, content, 'Effort of ' + api.nameOf(p));
    }, { name: 'Effort' });
  });
  column('backup', 'Backup', 72, 'How many models take over, in order, when a call on this one fails', (cell, p, info, title) => {
    const count = String(api.backupsOf(p).length);
    if (!editable) { plain(cell, count, title); return; }
    press(cell, count, title, button => {
      const content = node('div', 'ac-pm-section mt-cell-pop');
      let shown = null;
      const draw = () => {
        content.replaceChildren(node('span', 'ac-pm-section-title', 'Backups'), api.backupEditor(p, () => { api.refresh(); draw(); }));
        shown?.place();
      };
      draw();
      shown = open(button, content, 'Backups of ' + api.nameOf(p), 320);
    }, { name: 'Backups' });
  });
  column('new_agents', 'New Agents', 100, 'Your new agents start on this model', (cell, p, info, title) => {
    if (cell.childElementCount) return;    // the box follows every change by itself
    if (!editable) { plain(cell, api.startsNewAgents(p) ? 'Yes' : '', title); return; }
    cell.replaceChildren(api.newAgentsBox(p, cell));
    cell.title = title;
  });
  column('resume', 'Auto Resume', 110, 'At its usage limit with no backup left, the run waits and resumes 60 s after the limit resets. For every agent using this model', (cell, p, info, title) => {
    if (cell.childElementCount) return;
    if (!api.canResume(p)) { plain(cell, '', 'Only for your own models that run on a paired computer'); return; }
    if (!editable) { plain(cell, p.auto_resume_on_usage_reset ? 'On' : 'Off', title); return; }
    cell.replaceChildren(api.resumeSwitch(p).element);
    cell.title = title;
  });
  column('leave', 'Leave', 58, 'Take the model off this agent', (cell, p) => {
    if (cell.childElementCount) return;
    if (!editable) { plain(cell, '', ''); return; }
    const button = node('button', 'mt-cell-icon');
    const idle = () => resetDeleteBtn(button, { iconName: 'log-out', size: '15px', title: 'Take it off this agent', label: `Take ${api.nameOf(p)} off this agent` });
    button.type = 'button';
    idle();
    button.addEventListener('click', event => {
      event.stopPropagation();
      requestTouchVibration(event);
      advanceDeleteBtn(button, { iconName: 'log-out', size: '15px', armTitle: 'Press again to take it off this agent', armLabel: 'Confirm: take it off this agent', busyTitle: 'Taking it off…',
        onArm: () => { button._armTimer = setTimeout(idle, 4000); },
        onConfirm: () => { clearTimeout(button._armTimer); void api.leave(p, idle); } });
    });
    cell.replaceChildren(button);
    cell.title = '';
  });
  column('delete', 'Delete', 62, 'Delete your own model from My Models and every agent', (cell, p) => {
    if (cell.childElementCount) return;
    if (!editable || !api.canDelete(p)) { plain(cell, '', editable ? 'Only a model that you added yourself can be deleted' : ''); return; }
    const button = node('button', 'mt-cell-icon is-danger');
    button.type = 'button';
    resetDeleteBtn(button, { size: '15px', title: 'Delete it from My Models and every agent', label: `Delete ${api.nameOf(p)} from My Models` });
    button.addEventListener('click', async event => {
      event.stopPropagation();
      requestTouchVibration(event);
      button.disabled = true;
      await api.remove(p);
      button.disabled = false;
    });
    cell.replaceChildren(button);
    cell.title = '';
  });

  // ── To read ──
  column('provider', 'Provider', 128, 'Where the model runs', (cell, p) => {
    const name = api.providerOf(p), account = api.accountOf(p);
    if (!api.showsProvider(p)) { plain(cell, name, 'Provider: ' + name); return; }
    press(cell, name, 'Provider: ' + name + '. Press for its accounts and limits', async button => {
      const content = node('div', 'mt-cell-pop');
      content.innerHTML = api.providerHtml(p);
      if (account) content.append(node('div', 'ac-provider-tip-muted', 'Signed in as ' + account));
      open(button, content, 'Provider of ' + api.nameOf(p));
    }, { view: true, name: 'Provider' });
  });
  column('model', 'Model Name', 170, 'The model’s own name', (cell, p) => {
    const name = api.modelOf(p);
    plain(cell, name, name + (p.routing_mode === 'openrouter_free' ? '. OpenRouter picks a free model for each request' : ''));
  });
  column('runs_on', 'Runs On', 150, 'The paired computer and route that answer', (cell, p, info, title) => {
    const where = api.runsOn(p);
    plain(cell, where, where ? title + ': ' + where : 'Not on a paired computer');
    const warning = api.runsOnWarning(p);
    if (warning) cell.append(' ', warning);
  });
  column('abilities', 'Can Do', 130, 'What the model takes and makes', (cell, p, info, title) => {
    const can = api.abilitiesOf(p).join(', ');
    plain(cell, can, title + ': ' + can);
  });
  column('price', 'Price', 150, 'Price per 1M tokens, in and out', (cell, p, info, title) => {
    const show = ([text, more] = []) => plain(cell, text, title + (text ? ': ' + [text, more].filter(Boolean).join('. ') : ''));
    const price = api.priceOf(p, info);
    if (typeof price?.then === 'function') price.then(show, () => show()); else show(price);
  });
  column('token_size', 'Token Size', 94, 'How many bytes of text the app counts as one token', (cell, p, info, title) => {
    const bytes = info.characters_per_token;
    plain(cell, typeof bytes === 'number' ? bytes + ' B' : '', title);
  });

  /** Pressing a model's name renames it here: `label` holds the name, `save(text)` refuses by throwing. */
  function renames(label, p, { current, placeholder, save }) {
    label.title = 'Press to rename';
    label.setAttribute('role', 'button');
    label.tabIndex = 0;
    const start = () => {
      const shown = label.querySelector('.ac-saved-model-text');
      if (!shown || label.classList.contains('is-editing')) return;
      field(label, shown, { value: current(), placeholder, name: 'Display name of ' + api.nameOf(p), commit: save });
    };
    label.addEventListener('click', event => { if (event.target.closest('a')) return; requestTouchVibration(event); start(); });
    label.addEventListener('keydown', event => { if (event.target === label && ['Enter', ' '].includes(event.key)) { event.preventDefault(); start(); } });
  }

  return { columns, value, renames };
}
