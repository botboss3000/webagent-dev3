// The More menu under a message: facts about the run that wrote it (context, cost, model), the
// message's id (press to copy it) and, on agent messages, a refresh from the session snapshot.
// It opens in the shared Popover. Which rows show, and in what order, is the more_menu block of
// chat-messages.json.
import { openPopover } from '../../components/popover/popover.js';
import { icon } from '../../components/icon/icon.js';
import { copyWithLabel } from './actions/basic.js';
import { isAdministrator } from '../core/administrator.js';
import { appendDebugRows, bindReport } from './debug-rows.js';

const ROWS = {
  context: ['Context', 'gauge'],
  cost: ['Cost', 'coins'],
  model: ['Model', 'bot'],
  message_id: ['Message', 'hash'],
  refresh: ['Refresh message', 'refresh'],
  report: ['Report an issue', 'flag'],
};
const AGENT_ONLY = new Set(['refresh']);
const DEFAULT_ORDER = ['context', 'cost', 'model', 'message_id', 'refresh'];

/** The rows `settings` lists for this side, in order. */
export function moreRows(role, settings) {
  if (settings.enabled === false) return [];
  return (settings.order || DEFAULT_ORDER).filter((name) => {
    const control = settings.controls?.[name];
    return ROWS[name] && control !== false && control?.enabled !== false && !(AGENT_ONLY.has(name) && role !== 'agent');
  });
}

/** Tokens for a measured byte size, with the run's own bytes-per-token ratio when it has one. */
export function contextTokens(bytes, run) {
  const controls = run?.context_controls || {};
  return Math.round(bytes / (controls.bytes_per_token || controls.characters_per_token || 4));
}

/** The model's ceiling in tokens: the most one call may hold (it stands in for the model's
 * context window), else the measured request limit. */
export function contextCeiling(run) {
  return run?.context_controls?.context_tokens || contextTokens(run?.context_summary?.max_bytes || 0, run);
}

function valueFor(name, { run, message }) {
  const context = run?.context_summary;
  const usage = run?.usage;
  if (name === 'context') return context ? `${contextTokens(context.envelope_bytes, run).toLocaleString()} / ${contextCeiling(run).toLocaleString()} tokens` : 'Not measured';
  if (name === 'cost') return usage && !usage.unknown_cost_calls ? `$${Number(usage.known_cost_usd || 0).toFixed(4)}` : 'Not reported';
  if (name === 'model') return run?.model?.model || 'Not recorded';
  if (name === 'message_id') return `${String(message.id).slice(0, 12)}…`;
  return '';
}

/** Opens the menu for `message` under `anchor`. `ctx` is { getRun, refresh }. */
export function openMoreMenu(anchor, message, role, settings, ctx) {
  const list = document.createElement('div');
  list.className = 'bubble-more';
  list.append(Object.assign(document.createElement('div'), { className: 'bubble-more-title', textContent: 'More' }));
  const run = ctx.getRun?.(message.run_id || message.turn_id) || null;
  let popover;
  for (const name of moreRows(role, settings)) {
    const entry = ROWS[name];
    if (name === 'report' && !run) continue;
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'bubble-more-row';
    row.dataset.moreControl = name;
    row.setAttribute('role', 'menuitem');
    const label = document.createElement('span');
    label.className = 'bubble-more-label';
    label.innerHTML = icon(entry[1], 13);
    const text = Object.assign(document.createElement('span'), { textContent: entry[0] });
    label.append(text);
    const value = Object.assign(document.createElement('span'), { className: 'bubble-more-value', textContent: valueFor(name, { run, message }) });
    row.append(label, value);
    // Context, cost and model are read-only facts; only the id and refresh do something.
    if (name === 'message_id') { row.title = 'Copy message ID'; row.addEventListener('click', () => copyWithLabel(row, message.id)); }
    else if (name === 'refresh') {
      row.addEventListener('click', async () => {
        row.disabled = true;
        text.textContent = 'Refreshing…';
        try { await ctx.refresh(message); popover.close(); } catch (error) {
          row.disabled = false;
          text.textContent = 'Refresh failed — retry';
          row.title = error.message;
        }
      });
    } else if (name === 'report') bindReport(row, text, message, run, ctx);
    else row.disabled = true;
    list.append(row);
  }
  if (isAdministrator()) appendDebugRows(list, { message, run, ctx, listed: moreRows(role, settings) });
  popover = openPopover({ anchor, content: list, label: 'More', role: 'menu', placement: 'below', width: 260, align: 'end', className: 'bubble-more-popover' });
  return popover;
}
