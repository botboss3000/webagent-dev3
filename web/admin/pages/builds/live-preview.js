'use strict';
// The Live preview lane and its panel (docs/live-preview.md): each administrator's own view of the unreleased page edits.
// The build broker keeps the choices; a press sends one change, and the panel shows the state the broker answers with.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {ICONS} from './release-state.js';

export const LANE = 'live-preview';
const URL_PATH = '/api/v3/admin/live-preview';
// While a change waits for its copy, the panel asks again this often, at most this many times.
const FOLLOW_MS = 1000, FOLLOW_TIMES = 20;

const plural = (count, word) => count + ' ' + word + (count === 1 ? '' : 's');
const ago = seconds => seconds < 60 ? Math.max(0, Math.round(seconds)) + ' s ago' : Math.round(seconds / 60) + ' min ago';

/** What a task's row says at its right end: `[words, tone]`. */
export function taskTag(task) {
  if (task.error) return ['cannot be read', 'danger'];
  if (task.left_out === 'back_end') return ['needs back-end not live: left out', 'warning'];
  if (task.state === 'failed') return ['failed, open for a fix', 'danger'];
  if (task.state === 'sent_back') return ['sent back by the audit', 'danger'];
  if (task.left_out === 'left_out') return ['left out by you', ''];
  if (task.state === 'releasing') return ['going live', ''];
  if (task.state === 'audit') return ['in its audit', ''];
  if (task.state === 'queued') return [task.queue_place ? 'queued #' + task.queue_place : 'queued', ''];
  return ['editing', ''];
}

/** Why the copy shows what it shows: `{text, tone}`. `own`: this browser shows one task's own view, whatever the switch says. */
export function copyLine(view, own = false) {
  const shown = view.tasks.filter(task => task.shown).length, all = view.tasks.length;
  const included = all ? shown + ' of ' + plural(all, 'task') + ' included' : 'No open task changes pages';
  if (!view.on) return {text: own ? 'Off.' : 'Off. You see the release, as everyone else does.', tone: ''};
  const made = view.built_at ? 'Updated ' + ago(view.now - view.built_at) + ' · ' : '';
  if (view.error) return {text: 'The preview could not be made' + (made ? ' again' : '') + ': ' + view.error + (made ? ' You see the last good copy. ' : ' You see the last good copy, or the release if there is none yet. ') + made + included, tone: 'danger'};
  if (view.behind_since) return {text: 'Behind since ' + ago(view.now - view.behind_since) + ': the newest edits are not in it yet. ' + made + included, tone: 'warning'};
  return {text: (made || 'Being made… ') + included, tone: ''};
}

/** The changes that show a task: one left out, by hand or for its back end, is let in first; then its group picks it. */
export function showing(task, group) {
  return [...(['left_out', 'back_end'].includes(task.left_out) ? [{action: 'leave_out', task: task.key, out: false}] : []),
    ...(group ? [{action: 'pick', group: group.id, task: task.key}] : [])];
}

/** The chips of the lane: `[{key, text, tone, about}]`, the state first, then what clashes, then each task shown. */
export function laneChips(view) {
  const shown = view.tasks.filter(task => task.shown);
  const chips = [{key: 'state', text: view.on ? 'On · ' + plural(shown.length, 'task') : 'Off', tone: !view.on ? 'idle' : view.error ? 'danger' : view.behind_since ? 'warning' : 'success', about: 'Live preview'}];
  if (!view.on) return chips;
  for (const group of view.groups) {
    if (group.kind !== 'conflict') continue;
    const out = group.members.filter(member => !member.shown);
    if (out.length) chips.push({key: 'group:' + group.id, text: 'Conflict: ' + out[0].task_id + (out.length > 1 ? ' +' + (out.length - 1) : ''), tone: 'danger', about: 'Conflict'});
  }
  return [...chips, ...shown.map(task => ({key: 'task:' + task.key, text: task.task_id, tone: 'success', about: 'Shown in the preview'}))];
}

const node = (tag, className, text) => Object.assign(document.createElement(tag), {className, ...(text === undefined ? {} : {textContent: text})});

/** The lane and panel. `redraw` draws the page again, `open(key)` opens the panel at a chip, null closes it. The page writes
 * the session after a task ID it knows (task-links.js); `named(id)` says so, and a row names it only where the page does not. */
export function livePreview({redraw, open, named = () => false}) {
  const root = node('section', 'lp-panel');
  root.setAttribute('aria-label', 'Live preview');
  let view = null, failed = '', unread = '', held = null, own = false, busy = false, drawn = '', stopped = false, read = 0;

  async function send(body, path = URL_PATH) {
    const headers = {};
    if (body) {
      const me = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'}).then(answer => answer.json());
      Object.assign(headers, {'content-type': 'application/json', 'x-csrf-token': me.csrf_token || ''});
    }
    const answer = await fetch(path, {method: body ? 'POST' : 'GET', credentials: 'same-origin', cache: 'no-store', headers, body: body && JSON.stringify(body)});
    const data = await answer.json().catch(() => ({}));
    if (!answer.ok) throw Error(data.error || 'The live preview did not answer (' + answer.status + ').');
    return data;
  }
  async function load() {
    const turn = ++read;
    try {
      const [next, bar] = await Promise.all([send(), send(null, URL_PATH + '/bar').catch(() => null)]);
      if (stopped || busy || turn !== read) return;
      view = Array.isArray(next.tasks) && Array.isArray(next.groups) ? next : null;
      if (bar) own = Boolean(bar.own);
      unread = '';
    } catch (error) {
      if (stopped || busy || turn !== read) return;
      if (view) unread = error.message;
    }
    redraw();
  }
  // Sends the changes of one press, then follows the copy until it holds it. Switching on or off changes the page's own files: it loads again.
  async function change(...bodies) {
    if (busy) return;
    busy = true;
    failed = '';
    read += 1;
    redraw();
    try {
      const before = view?.built_at;
      for (const body of bodies) await send(body);
      for (let turn = 0; turn < FOLLOW_TIMES && !stopped; turn++) {
        // The change is made; a read that fails now is only a read, and the next one tells.
        try {
          view = await send();
          unread = '';
          if (!view.on || view.error || view.built_at && view.built_at !== before && !view.behind_since) break;
        } catch (error) { unread = error.message; }
        await new Promise(resolve => setTimeout(resolve, FOLLOW_MS));
      }
      if (bodies[0].action === 'switch' && !stopped) { location.reload(); return; }
    } catch (error) { failed = error.message; }
    busy = false;
    if (!stopped) redraw();
  }

  const sessionLink = task => {
    if (named(task.task_id)) return null;
    if (!/^https:\/\//.test(task.session_link || '')) return task.session ? node('span', '', task.session) : null;
    return Object.assign(node('a', '', task.session || 'session'), {href: task.session_link, target: '_blank', rel: 'noopener'});
  };
  function choice(type, name, key, checked, press) {
    const row = node('label', 'lp-row'), input = Object.assign(document.createElement('input'), {type, name, checked, disabled: busy});
    input.dataset.choice = name + key;
    input.addEventListener('change', event => { requestTouchVibration(event); press(input.checked); });
    const words = node('span', 'lp-words');
    row.append(input, words);
    return {row, words};
  }
  const facts = parts => {
    const line = node('span', 'lp-sub');
    for (const part of parts.filter(Boolean)) line.append(...(line.childNodes.length ? [' · '] : []), part);
    return line;
  };
  function groupBox(group) {
    const box = node('fieldset', 'lp-group');
    box.dataset.at = 'group:' + group.id;
    box.append(node('legend', '', group.kind === 'versions' ? 'Versions of ' + group.name + ': pick one' : 'Conflict in ' + (group.files || []).join(', ')));
    for (const member of group.members) {
      const task = view.tasks.find(item => item.key === member.key) || member;
      const {row, words} = choice('radio', 'lp-' + group.id, member.key, member.shown, () => void change(...showing(task, group)));
      words.append(node('b', '', group.kind === 'versions' && member.version ? 'Version ' + member.version : member.task_id),
        facts([group.kind === 'versions' && member.version ? member.task_id : '', taskTag(task)[0], sessionLink(task)]));
      box.append(row);
    }
    return box;
  }
  function taskRow(task) {
    // A version that is not shown is unchecked too, whatever keeps it out; checking it also picks it.
    const versions = view.groups.find(group => group.kind === 'versions' && group.members.some(member => member.key === task.key));
    const {row, words} = choice('checkbox', 'lp-task', task.key, !task.left_out, on => void change(...on ? showing(task, versions) : [{action: 'leave_out', task: task.key, out: true}]));
    row.dataset.at = 'task:' + task.key;
    words.append(node('b', '', task.task_id), facts([task.files?.length ? plural(task.files.length, 'page file') : '', task.alternative?.version ? 'version ' + task.alternative.version : '',
      task.misfits?.length ? 'part of it does not fit: ' + task.misfits.join(', ') : '', sessionLink(task)]));
    const [text, tone] = taskTag(task), tag = node('span', 'lp-tag', text);
    if (tone) tag.dataset.tone = tone;
    row.append(tag);
    return row;
  }
  function draw() {
    const line = copyLine(view, own), key = JSON.stringify([view.on, view.tasks, view.groups, view.error, busy, failed, unread, own, view.tasks.map(task => named(task.task_id))]);
    // Only the time moves between most reads: the controls stay, with the keyboard's place.
    if (key === drawn) { const at = root.querySelector('.lp-line'); at.textContent = line.text; at.dataset.tone = line.tone; return; }
    drawn = key;
    const head = node('div', 'lp-head'), title = node('div', '');
    title.append(node('h3', '', 'Live preview'), node('p', 'lp-sub', "Shows every open task's page edits to you only. Everyone else sees the release."));
    const toggle = node('button', 'conn-toggle-wrap tp-switch lp-switch');
    toggle.type = 'button';
    toggle.disabled = busy;
    toggle.dataset.choice = 'switch';
    toggle.setAttribute('role', 'switch');
    toggle.setAttribute('aria-checked', String(view.on));
    toggle.setAttribute('aria-label', 'Live preview');
    const track = node('span', 'conn-toggle-track');
    track.setAttribute('aria-hidden', 'true');
    toggle.append(track);
    toggle.addEventListener('click', event => { requestTouchVibration(event); void change({action: 'switch', on: !view.on}); });
    head.append(title, toggle);
    const state = node('p', 'lp-line', line.text);
    state.dataset.tone = line.tone;
    state.setAttribute('role', 'status');
    root.replaceChildren(head, state);
    if (own) root.append(node('p', 'lp-line', 'This browser shows one task on its own, whatever is chosen here, until that view is closed or ends.'));
    if (view.on) {
      const off = node('button', 'lp-off', 'Turn preview off');
      off.type = 'button';
      off.disabled = busy;
      off.dataset.choice = 'off';
      off.addEventListener('click', event => { requestTouchVibration(event); void change({action: 'switch', on: false}); });
      const escape = node('p', 'lp-escape');
      escape.append(off);
      root.append(escape);
    }
    for (const said of new Set([failed, unread].filter(Boolean))) {
      const alert = Object.assign(node('p', 'lp-line', said), {role: 'alert'});
      alert.dataset.tone = 'danger';
      root.append(alert);
    }
    if (view.on) root.append(...view.groups.map(groupBox));
    if (view.on && view.tasks.length) {
      const tasks = node('div', 'lp-tasks');
      tasks.append(...view.tasks.map(taskRow));
      root.append(tasks);
    }
  }
  function chip({key, text, tone, about}, at) {
    const button = node('button', 'qchip');
    button.type = 'button';
    button.dataset.job = LANE + ':' + key;
    button.dataset.tone = tone;
    const face = node('span', 'qchip-face');
    face.append(node('span', 'tone-icon', ICONS[tone] || ''), node('span', 'qchip-name', text));
    button.append(face);
    button.setAttribute('aria-label', about + ': ' + text);
    button.setAttribute('aria-expanded', String(at === key));
    button.addEventListener('click', event => { requestTouchVibration(event); open(at === key ? null : key); });
    return button;
  }

  // The page takes the panel off and puts it back at each redraw, and a disabled control cannot hold the keyboard: the last
  // control used is remembered until something else on the page is used.
  const place = event => { held = root.contains(event.target) ? event.target.closest('[data-choice]')?.dataset.choice ?? null : null; };
  document.addEventListener('focusin', place);
  document.addEventListener('pointerdown', place);

  return {
    root, load,
    ready: () => Boolean(view),
    count: () => view.tasks.filter(task => task.shown).length,
    chips: at => laneChips(view).map(item => chip(item, at)),
    panel: () => { draw(); return root; },
    /** Gives the keyboard back its place, once the panel and its links are on the page. */
    refocus: before => {
      // A link has no name of its own; it is still there when only the time moved, else the same row has one to the same address.
      if (!held && before && root.contains(before)) { before.focus({preventScroll: true}); return; }
      if (document.activeElement !== document.body) return;
      if (!held) {
        const href = before?.getAttribute('href'), row = href && before.closest('.lp-row[data-at], .lp-group[data-at]');
        if (row) root.querySelector('[data-at="' + CSS.escape(row.dataset.at) + '"] a[href="' + CSS.escape(href) + '"]')?.focus({preventScroll: true});
        return;
      }
      const at = root.querySelector('[data-choice="' + CSS.escape(held) + '"]');
      if (at && !at.disabled) at.focus({preventScroll: true});
    },
    /** Brings the row or group a chip stands for into view. */
    reveal: key => root.querySelector('[data-at="' + CSS.escape(key || '') + '"]')?.scrollIntoView({block: 'nearest'}),
    busy: () => busy,
    destroy: () => {
      stopped = true;
      document.removeEventListener('focusin', place);
      document.removeEventListener('pointerdown', place);
    }
  };
}
