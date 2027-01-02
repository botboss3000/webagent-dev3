// How a notification that waits for an answer can be answered where it stands: an approval with
// Approve and Deny, a question with its choices or a written reply, somebody asking for a person
// by joining their chat with the first words; one that failed can be tried again. The chat is read when the card appears, so an
// answer given elsewhere meanwhile leaves nothing to press.
import { api } from '../api.js';
import { decisions } from '../../chat/core/decisions.js';

const { decide, answerComponent } = decisions(api);
// Choices a card has room for.
const CHOICES = 4;
// An approval that carries more than the tool's name and input is read in the chat before it is
// approved: a repeat, the critical tool guard's doubt, an automation's tools, a message to another chat.
const READ_FIRST = ['repeat_of', 'guard', 'guard_hold', 'new_intent_confirmation', 'messaging_binding', 'automation_tools', 'asked_by'];
const DETAIL = 220;

const path = (session) => '/sessions/' + encodeURIComponent(session);

/** The input of a tool call in one line, so nobody approves without seeing what. */
function summary(input) {
  const parts = Object.entries(input && typeof input === 'object' ? input : {})
    .map(([name, value]) => name + ': ' + (value === null || value === '' ? '(empty)' : typeof value === 'object' ? JSON.stringify(value) : String(value)));
  const text = parts.join(', ').replace(/\s+/g, ' ');
  return { text: text.length > DETAIL ? text.slice(0, DETAIL) + '…' : text, whole: text.length <= DETAIL };
}

function approval(pending) {
  // One id for every press: the server answers a repeated one with what it already decided.
  const ids = { approve: crypto.randomUUID(), deny: crypto.randomUUID() };
  const say = (decision, done) => async () => {
    await decide(encodeURIComponent(pending.id), { decision, client_request_id: ids[decision] });
    return done;
  };
  const deny = { label: 'Deny', run: say('deny', 'Denied') };
  const input = summary(pending.arguments);
  const inChat = pending.name === 'set_execution_mode' || pending.arguments == null || !input.whole || READ_FIRST.some((name) => pending[name]);
  return { detail: input.text, buttons: inChat ? [deny] : [{ label: 'Approve', main: true, run: say('approve', 'Approved') }, deny], inChat };
}

function reply(session, label, before = async () => {}) {
  const sent = new Map();
  return { label, send: async (text) => {
    await before();
    // The same words sent again after a lost answer arrive once.
    if (!sent.has(text)) sent.set(text, crypto.randomUUID());
    await api(path(session) + '/messages', 'POST', { text, attachment_ids: [], client_message_id: sent.get(text),
      time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone || undefined });
    return 'Sent: ' + text;
  } };
}

function choice(session, row) {
  const { component } = row;
  const options = (component.data?.options || []).filter((option) => option?.label);
  if (!options.length || options.length > CHOICES) return null;
  const id = crypto.randomUUID();
  return { detail: component.data.prompt || '', buttons: options.map((option, index) => ({ label: option.label, main: !index, run: async () => {
    await answerComponent(session, component.id, { answer: { option_id: option.id }, revision: Number(row.revision || 0),
      client_message_id: id, attachment_ids: [], time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone || undefined });
    return 'Sent: ' + option.label;
  } })) };
}

/** What failed can be told to try again, unless the chat went on since, waits or may not be written in. */
function again(session, entry, data) {
  const runs = data.runs || [];
  const over = runs.every((run) => ['completed', 'failed', 'stopped', 'cancelled'].includes(run.status) && !run.uncertain);
  if (!runs.length || !over || runs.some((run) => run.created_at > entry.created_at) || !maySend(data)) return null;
  const { label, send } = reply(session, 'Try again');
  return { buttons: [{ label, run: () => send(label) }] };
}

const maySend = (data) => data.can_send !== false && data.access?.can_send !== false;

/**
 * `{detail, buttons: [{label, main, run}], reply: {label, send}, inChat}` for an entry of GET
 * /notifications/fresh; null when it is only to be read. `run` and `send` resolve to what happened.
 */
export async function waysToAnswer(entry) {
  const session = entry.session_id;
  if (entry.type === 'help') return { buttons: [], reply: reply(session, 'Join and reply', () => api(path(session) + '/join', 'POST', {})) };
  if (!['needs', 'failed'].includes(entry.type)) return null;
  const data = await api(path(session));
  if (entry.type === 'failed') return again(session, entry, data);
  const waiting = (data.runs || []).find((run) => run.status === 'waiting_approval' && run.pending?.id);
  if (waiting) return (waiting.can_decide === false || waiting.pending.can_decide === false) ? null : approval(waiting.pending);
  const open = (data.components || []).filter((row) => row?.component?.authority === 'user_reply' && !row.component.lifecycle?.user_state && !row.component.lifecycle?.dismissed);
  if (open.length) return (open.length === 1 && open[0].component.type === 'choice' && open[0].can_answer !== false && choice(session, open[0])) || { buttons: [], inChat: true };
  // A run that stopped for another reason, or goes on, asks nothing that words alone answer.
  if ((data.runs || []).some((run) => ['uncertain', 'recovery', 'running', 'queued'].includes(run.status) || run.uncertain)) return { buttons: [], inChat: true };
  return !maySend(data) ? null : { buttons: [], reply: reply(session, 'Reply') };
}
