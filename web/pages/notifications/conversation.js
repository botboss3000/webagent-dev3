// One conversation between an app user and the team, as both sides see it: its messages and the
// form that writes the next one. Used by the Notifications page (messages.js) and the
// administrators' Messages page (web/admin/pages/messages/). Text is always shown as text.
import { createConfigList, createToggleRow } from '../../components/config-rows/config-rows.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';

// As the server checks them (crates/modules/notifications/messages/src/store.rs).
const MAX_TEXT = 4000;
const MAX_SUBJECT = 120;

export function el(tag, className = '', text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function button(label, className, action) {
  const node = el('button', className, label);
  node.type = 'button';
  node.addEventListener('click', (event) => { requestTouchVibration(event); action(node); });
  return node;
}

export const when = (seconds) => new Date(seconds * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });

/** The list (web/components/list) around conversation rows. */
export function conversationList(rows) {
  const list = el('div', 'list');
  list.append(...rows);
  return list;
}

/** One row of a conversationList: a link to it. `about` is the small line under the subject. */
export function conversationRow(conversation, href, about) {
  const row = el('a', 'list-row msg-row');
  row.href = href;
  row.dataset.unread = String(conversation.unread);
  row.append(el('span', 'list-title', conversation.subject));
  if (conversation.unread) row.append(el('span', 'badge', 'New'));
  row.append(el('span', 'list-hint', about));
  return row;
}

/** The messages, oldest first. `mine(message)` puts it on the reader's side; `name(message)` says who wrote. */
export function messageList(messages, { mine, name }) {
  const list = el('ol', 'msg-list');
  for (const message of messages) {
    const item = el('li', 'msg-item');
    item.dataset.mine = String(mine(message));
    item.append(el('p', 'msg-text', message.text),
      el('span', 'msg-about', name(message) + ' · ' + when(message.created_at) + (message.answer_needed ? ' · asks for an answer' : '')));
    list.append(item);
  }
  return list;
}

/** The form for the next message, starting with `start` ({subject, text}). `send({text, reference, subject?,
 *  answer_needed?})` writes it; the form empties once that succeeds and keeps the text, with the reason, when it
 *  does not. */
export function messageForm({ start = {}, subject = false, answerNeeded = false, label = 'Your message', send }) {
  const form = el('form', 'msg-form');
  const field = (title, input) => {
    const row = el('label', 'msg-field', title);
    row.append(input);
    form.append(row);
    return input;
  };
  const subjectInput = subject ? field('Subject', el('input', 'ac-input ac-input-lg')) : null;
  if (subjectInput) { subjectInput.maxLength = MAX_SUBJECT; subjectInput.value = start.subject || ''; subjectInput.required = true; }
  const text = field(label, el('textarea', 'ac-input ac-input-lg'));
  text.maxLength = MAX_TEXT;
  text.value = start.text || '';
  text.rows = 4;
  text.required = true;
  let needed = null;
  if (answerNeeded) {
    needed = createToggleRow(createConfigList(form), { title: 'Ask for an answer' }).control;
  }
  const submit = el('button', 'btn btn-primary', 'Send');
  submit.type = 'submit';
  const status = el('p', 'msg-status');
  status.setAttribute('role', 'status');
  form.append(submit, status);
  // Sending again after a lost answer names the same message, so it is stored once. Changed
  // content is another message.
  let reference = crypto.randomUUID();
  form.addEventListener('input', () => { reference = crypto.randomUUID(); });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (submit.disabled) return;
    requestTouchVibration(event);
    submit.disabled = true;
    status.textContent = 'Sending…';
    try {
      await send({
        text: text.value, reference,
        ...(subjectInput ? { subject: subjectInput.value } : {}),
        ...(needed ? { answer_needed: needed.checked } : {}),
      });
      form.reset();
      reference = crypto.randomUUID();
      status.textContent = '';
    } catch (error) {
      status.textContent = error.message;
    }
    submit.disabled = false;
  });
  return form;
}
