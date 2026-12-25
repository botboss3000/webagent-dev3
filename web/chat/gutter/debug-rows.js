// What a message's More menu adds for finding faults: "Report an issue" (one press files the run,
// docs/issue-reporting.md) and, for app administrators, the ids, the run's facts, its diagnostics
// and one press that copies them all. Message text is never included.
import { copyWithLabel } from './actions/basic.js';

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className, textContent: text });

function row(label, value = '', onPress = null) {
  const button = make('button', 'bubble-more-row', '');
  button.type = 'button';
  button.setAttribute('role', 'menuitem');
  const name = make('span', 'bubble-more-label', label);
  button.append(name, make('span', 'bubble-more-value', value));
  if (onPress) button.addEventListener('click', () => onPress(button, name));
  else button.disabled = true;
  return button;
}

const runUrl = (message, run, tail) => `/sessions/${encodeURIComponent(message.session_id || run.session_id)}/runs/${encodeURIComponent(run.id)}/${tail}`;

// The optional note on a report just filed: the person's own words, sent only on Add note.
function noteForm(message, run, ctx) {
  const form = make('form', 'bubble-more-note', '');
  const field = make('textarea', 'bubble-more-note-field', '');
  Object.assign(field, { rows: 2, maxLength: 1000, placeholder: 'Add a note (optional)' });
  field.setAttribute('aria-label', 'Note for this report');
  // The panel keeps presses from moving focus; this field needs it.
  field.addEventListener('mousedown', (event) => event.stopPropagation());
  const send = make('button', 'bubble-more-note-send', 'Add note');
  send.type = 'submit';
  send.disabled = true;
  const status = make('span', 'bubble-more-value', '');
  status.setAttribute('role', 'status');
  field.addEventListener('input', () => { send.disabled = !field.value.trim(); });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    send.disabled = field.disabled = true;
    status.textContent = '';
    try {
      await ctx.request(runUrl(message, run, 'report'), 'POST', { note: field.value.trim() });
      form.replaceChildren(status);
      status.textContent = 'Note added';
    } catch (error) {
      send.disabled = field.disabled = false;
      status.textContent = error.message || 'The note was not added. Try again.';
    }
  });
  form.append(field, send, status);
  return form;
}

async function report(button, label, message, run, ctx) {
  button.disabled = true;
  label.textContent = 'Reporting…';
  try {
    const filed = await ctx.request(runUrl(message, run, 'report'), 'POST', {});
    // Only administrators are told the entry number (docs/issue-reporting.md).
    label.textContent = filed.already_sent
      ? 'Already reported'
      : Number.isInteger(filed.entry) ? `Reported as #${filed.entry}` : 'Reported';
    button.after(noteForm(message, run, ctx));
  } catch (error) {
    button.disabled = false;
    label.textContent = 'Report failed: press to retry';
    button.title = error.message;
  }
}

/** Makes a configured More row file the message's run. */
export function bindReport(button, label, message, run, ctx) {
  button.addEventListener('click', () => void report(button, label, message, run, ctx));
}

/** The administrator's rows. `listed` names the configured rows already above. */
export function appendDebugRows(list, { message, run, ctx, listed }) {
  const session = message.session_id || run?.session_id || ctx.sessionId?.() || '';
  const facts = [
    ['Session', session], ['Agent', run?.agent_id || ctx.agentId?.() || ''], ['Message ID', message.id], ['Run', run?.id],
    ['Status', run?.status], ['Model', run?.model?.model], ['Cost', run?.usage?.known_cost_usd == null ? '' : '$' + Number(run.usage.known_cost_usd).toFixed(4)],
    ['Error', run?.error], ['Sent', message.created_at ? new Date(message.created_at * 1000).toISOString() : ''],
  ].filter(([, value]) => value);
  list.append(make('div', 'bubble-more-title', 'Debugging'));
  for (const [label, value] of facts) list.append(row(label, String(value).length > 24 ? String(value).slice(0, 23) + '…' : String(value), (button) => copyWithLabel(button, String(value))));
  list.append(row('Copy debug details', '', (button, label) => {
    copyWithLabel(button, facts.map(([name, value]) => `${name}: ${value}`).join('\n'));
    label.textContent = 'Debug details copied';
  }));
  if (!run) return;
  list.append(row('Run diagnostics', '', async (button, label) => {
    button.disabled = true;
    try {
      const found = await ctx.request(runUrl({ session_id: session }, run, 'diagnostics'));
      const shown = make('pre', 'bubble-more-diagnostics', JSON.stringify(found, null, 2));
      shown.tabIndex = 0;
      button.replaceWith(shown);
    } catch (error) {
      button.disabled = false;
      label.textContent = 'Diagnostics failed: press to retry';
      button.title = error.message;
    }
  }));
  if (!listed.includes('report')) list.append(row('Report an issue', '', (button, label) => void report(button, label, { session_id: session }, run, ctx)));
}
