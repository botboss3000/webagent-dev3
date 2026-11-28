'use strict';
// Email address (Manage account): the confirmed address, the address a link is waiting on
// (masked), and the controls to change, resend or remove it. A confirmed address changes
// only with the current password. On a server without mail settings the section says so
// and offers nothing.
import { requestTouchVibration } from '../../ui-components/shared/vibrate/vibrate.js';

export function mountEmail(host, request) {
  let disposed = false;
  const node = (tag, text, cls) => { const n = document.createElement(tag); if (text) n.textContent = text; if (cls) n.className = cls; return n; };
  const field = (id, label, input) => { const box = node('div', null, 'account-field'); const l = node('label', label); l.htmlFor = id; input.id = id; box.append(l, input); return box; };
  const input = (type, autocomplete) => { const i = document.createElement('input'); i.type = type; i.autocomplete = autocomplete; i.maxLength = type === 'email' ? 254 : 1024; return i; };
  const button = (label, primary) => { const b = node('button', label, 'account-btn' + (primary ? ' account-btn-primary' : '')); b.type = 'button'; b.addEventListener('click', requestTouchVibration); return b; };
  const status = node('span', '', 'account-status'); status.setAttribute('role', 'status');

  async function act(b, work) {
    b.disabled = true;
    try { const data = await work(); if (!disposed) { await load(); status.textContent = data?.message || 'Done.'; } }
    catch (error) { if (!disposed) status.textContent = error.message; }
    finally { b.disabled = false; }
  }

  async function load() {
    let data;
    try { data = await request('/auth/email'); }
    catch (error) { if (!disposed) { host.replaceChildren(node('h2', 'Email address', 'account-section-title'), node('p', error.message, 'account-session-help')); } return; }
    if (disposed) return;
    const parts = [node('h2', 'Email address', 'account-section-title')];
    if (!data.mail_set_up) {
      parts.push(node('p', 'Mail is not set up on this server, so an email address cannot be added yet.', 'account-session-help'));
      host.replaceChildren(...parts);
      return;
    }
    const line = node('p', null, 'account-session-help');
    if (data.email) {
      line.append(node('strong', data.email), ' ', node('span', 'Confirmed', 'account-email-tag account-email-confirmed'));
    } else {
      line.append(node('span', 'No confirmed address', 'account-email-tag'));
    }
    parts.push(line);
    if (data.pending) parts.push(node('p', 'A link is waiting to be opened at ' + data.pending + '.', 'account-session-help'));
    const address = input('email', 'email'); address.inputMode = 'email';
    parts.push(field('account-email-address', data.email ? 'New email address' : 'Email address', address));
    const password = input('password', 'current-password');
    if (data.email) parts.push(field('account-email-password', 'Current password', password));
    const row = node('div', null, 'account-row account-email-actions');
    const send = button(data.email ? 'Change address' : 'Send link', true);
    send.onclick = () => act(send, () => request('/auth/email', 'PUT', { email: address.value.trim(), ...(data.email ? { current_password: password.value } : {}) }));
    row.append(send);
    if (data.pending) {
      const resend = button('Send the link again');
      resend.onclick = () => act(resend, () => request('/auth/email/resend', 'POST', {}));
      row.append(resend);
    }
    if (data.email) {
      const remove = button('Remove address');
      remove.onclick = () => act(remove, () => request('/auth/email', 'DELETE', { current_password: password.value }));
      row.append(remove);
    }
    row.append(status);
    parts.push(row);
    host.replaceChildren(...parts);
  }

  load();
  return () => { disposed = true; };
}
