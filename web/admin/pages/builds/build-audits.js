'use strict';
// One build's audits on its card (docs/build-audit/per-build.md): a line for the audit before release and one for the audit
// after it, each with its result and counts. Resting the pointer on a line, or pressing it, shows who judged, what the
// auditor said last with a link to its chat, and each fault with its issue. The switches for this build alone and "Hand
// over audit" are among the card's Controls (card-controls.js).
import {openPopover} from '../../../components/popover/popover.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {postAdmin} from './host-access.js';
import {ICONS} from './release-state.js';

/** How long the pointer rests on a line before its panel opens, and how long it may be away before it closes. */
const REST_MS = 250;
const AWAY_MS = 300;

const url = (jobId, what) => '/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/' + what;
export async function readAudits(jobId) {
  const response = await fetch(url(jobId, 'audits'), {credentials: 'same-origin', cache: 'no-store'});
  if (!response.ok) throw Error('The audits could not be read (' + response.status + ')');
  const answer = await response.json();
  if (!answer?.switches) throw Error('The audits could not be read');
  return answer;
}
export const switchAudit = (jobId, stage, on) => postAdmin(url(jobId, 'audit-switch'), {stage, on});

// A brief that is made but could not be copied is kept, so the next press copies it at once: a browser allows copying only
// right after a press, and making the brief takes a few seconds.
const briefs = new Map();
export async function handOver(jobId, copy = text => navigator.clipboard.writeText(text)) {
  const kept = briefs.get(jobId), brief = kept || (await postAdmin(url(jobId, 'audit-handover'), {})).brief;
  briefs.set(jobId, brief);
  try { await copy(brief); } catch { return 'The brief is ready. Press Hand over audit once more to copy it.'; }
  briefs.delete(jobId);
  return 'The brief is copied. Paste it to the agent that should do the audit; its result shows on this card.';
}

const RESULTS = {
  passed: ['success', 'passed'], allowed: ['success', 'allowed to go live'], faults: ['warning', 'found faults'], sent_back: ['warning', 'sent back'],
  stopped: ['danger', 'stopped the release'], asks: ['ready', 'asks you a question'], no_verdict: ['warning', 'no verdict'], skipped: ['idle', 'skipped'],
  waiting: ['idle', 'waits to start'], running: ['running', 'running'], handed: ['idle', 'handed over, no result yet'], never: ['idle', 'gave no answer'],
};
const count = (n, one, many = one + 's') => n + ' ' + (n === 1 ? one : many);
export const isGoing = answer => (answer?.audits || []).some(audit => ['waiting', 'running', 'handed'].includes(audit.result));

/** The two lines of a card: {stage, tone, text, audits}. A stage's newest audit gives the result, all of them the counts. */
export function auditLines(answer) {
  return [['pre', 'Audit before release'], ['post', 'Audit after release']].map(([stage, title]) => {
    const audits = (answer.audits || []).filter(audit => audit.stage === stage), newest = audits[audits.length - 1], state = answer.switches[stage];
    const sum = key => audits.reduce((total, audit) => total + (audit[key] || 0), 0), faults = audits.reduce((total, audit) => total + audit.faults.filter(fault => fault.status !== 'withdrawn').length, 0);
    const [tone, word] = newest ? RESULTS[newest.result] || ['idle', String(newest.result).replaceAll('_', ' ')] : ['idle', ''];
    const counts = newest ? [count(sum('runs'), 'run'), ...(stage === 'pre' ? [count(sum('send_backs'), 'send-back')] : []), count(faults, 'fault')] : [];
    return {stage, title, tone, audits, text: [state.on == null ? newest ? '' : 'not recorded' : state.on ? 'on' : 'off', word, newest?.by === 'outside' ? 'by an outside agent' : '', counts.join(', ')].filter(Boolean).join(' · ')};
  });
}

const make = (tag, className, text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const link = (text, href) => Object.assign(make('a', 'tp-session-link', text), {href, target: '_blank', rel: 'noopener'});
/** The broker's word for a switch that a finished release has locked. */
const LIVE = 'This release is live.';
const MODES = {off: 'off', report: 'Report only', blocking: 'on'};

/** Who set a switch, or that it follows the page. */
export function switchWords(state, setting, clock) {
  return state.set ? 'Turned ' + (state.set.on ? 'on' : 'off') + ' for this build by ' + (state.set.by || 'an administrator') + ', ' + clock(state.set.at) + '.'
    : setting == null ? 'Whether auditing was on for this release was not recorded.'
      : (state.locked === LIVE ? 'Followed this page’s Auditors setting at its release (' : 'Follows this page’s Auditors setting (') + (MODES[setting] || setting) + ').';
}

/** What a line's panel shows. */
export function auditPanel(line, answer, clock) {
  const root = make('div', 'bq-menu bc-audit-panel');
  root.append(make('h4', 'bq-menu-title', line.title), make('p', '', switchWords(answer.switches[line.stage], answer.switches.setting, clock)));
  if (!line.audits.length) root.append(make('p', '', 'No audit has read this ' + (answer.commit ? 'release' : 'build') + ' at this point.'));
  for (const audit of [...line.audits].reverse()) {
    const [tone, word] = RESULTS[audit.result] || ['idle', audit.result];
    root.append(make('h5', 'bq-menu-heading', ICONS[tone] + ' ' + word[0].toUpperCase() + word.slice(1) + (audit.at ? ', ' + clock(audit.at) : '')));
    if (audit.by === 'outside') root.append(make('p', '', audit.who ? 'Done outside the app by ' + audit.who + '.' : 'An agent outside the app does this one.'));
    if (audit.said) root.append(make('blockquote', 'bc-audit-said', audit.said));
    // The newest run speaks; the earlier ones are links.
    const sessions = [...audit.sessions].reverse(), last = sessions[0];
    if (last?.said) root.append(make('blockquote', 'bc-audit-said', last.said));
    if (sessions.length) {
      const chats = make('p', '');
      sessions.forEach((session, index) => chats.append(index ? ' · ' : '', link(index ? 'Earlier: ' + clock(session.at) : 'Open the auditor’s chat', '/app?session_id=' + encodeURIComponent(session.session_id))));
      root.append(chats);
    }
    if (audit.faults.length) {
      const list = make('ul', 'bc-audit-faults');
      for (const fault of audit.faults) {
        const row = make('li', '', fault.text + ' ');
        if (fault.issue) row.append(link('Issue #' + fault.issue, '/app?tab=app&appView=issues'), fault.issue_status ? ' (' + String(fault.issue_status).replaceAll('_', ' ') + ')' : '');
        else row.append(make('span', 'bc-audit-state', '(' + String(fault.status).replaceAll('_', ' ') + ')'));
        list.append(row);
      }
      root.append(list);
    }
  }
  return root;
}

/** The lines as the card shows them. */
export function auditsPart(answer, clock) {
  const root = make('div', 'bc-audits');
  for (const line of auditLines(answer)) {
    const node = make('button', 'bc-audit');
    node.type = 'button';
    node.dataset.stage = line.stage;
    node.dataset.tone = line.tone;
    node.setAttribute('aria-haspopup', 'dialog');
    node.append(make('span', 'bc-audit-icon', ICONS[line.tone]), make('span', 'bc-audit-title', line.title), make('span', 'bc-audit-words', line.text));
    node.firstChild.setAttribute('aria-hidden', 'true');
    const show = () => openPopover({anchor: node, content: auditPanel(line, answer, clock), label: line.title, placement: 'auto', width: 380, data: {source: 'build-audit'}});
    let pressed = false;
    node.addEventListener('click', event => { pressed = true; requestTouchVibration(event); show(); });
    node.addEventListener('pointerenter', event => {
      if (event.pointerType !== 'mouse') return;
      pressed = false;
      const timer = setTimeout(() => {
        // Another panel, such as a chip's or a typed reason, is never pushed away by a resting pointer.
        if (!pressed && node.isConnected && !document.querySelector('.popover, dialog[open]')) leaving(show(), line.stage, () => pressed);
      }, REST_MS);
      node.addEventListener('pointerleave', () => clearTimeout(timer), {once: true});
    });
    root.append(node);
  }
  return root;
}
// Closes a panel the pointer opened once it has left both the panel and its line. The page draws its cards anew all the
// time, so the line is found by its stage and not by the element.
function leaving(popover, stage, kept) {
  let timer = 0;
  const watch = event => {
    if (kept() || !popover.element.isConnected) { stop(); return; }
    if (popover.element.contains(event.target) || event.target.closest?.('.bc-audit[data-stage="' + stage + '"]')) { clearTimeout(timer); timer = 0; return; }
    timer ||= setTimeout(() => { stop(); popover.close(); }, AWAY_MS);
  };
  const stop = () => { clearTimeout(timer); document.removeEventListener('pointermove', watch, true); };
  document.addEventListener('pointermove', watch, true);
}

/** The switches and the handover among a card's Controls. `answer` is null until it is read. */
export function auditActions(answer, clock, release) {
  if (!answer) return [];
  const {switches} = answer, live = Boolean(answer.commit);
  const words = {
    pre: state => state.on ? switches.setting === 'report' && !state.set ? 'The auditor reads this build, but it goes live without waiting.' : 'This build goes live once the auditor allows it.' : 'This build goes live without an audit.',
    post: state => state.on ? state.set ? 'The auditor reads the release once it is live.' : 'The auditor reads the release only if it went live without a verdict.' : 'The auditor does not read the release once it is live.',
  };
  // Once live, both switches are history: the card's lines tell it.
  const list = live ? [] : [['pre', 'Audit before release'], ['post', 'Audit after release']].map(([stage, label]) => {
    const state = switches[stage];
    return {id: 'audit-' + stage, label, on: state.on, stage, jobId: answer.job_id, ask: null, why: state.locked || '',
      about: words[stage](state) + ' ' + switchWords(state, switches.setting, clock)};
  });
  if (live) list.push({id: 'hand', label: 'Hand over audit', jobId: release?.job_id || answer.release, ask: null, why: '',
    about: 'Copies the auditor’s guidance and its starting message, for an agent outside the app that does the audit.'});
  return list;
}
