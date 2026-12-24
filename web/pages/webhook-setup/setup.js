// Webhook setup page (#462). Opening it changes nothing. "Show the token now (only once)" asks the
// server for the readable token, which it removes as it answers; "Make a new token" replaces the
// token after a confirmation, because the old one stops working at once.
import { confirmDialog } from '/web/components/confirm-dialog/confirm-dialog.js';

// The dialog's colours come from the app's tokens, whose theme this page takes from the device.
const dark = matchMedia('(prefers-color-scheme: dark)');
const paint = () => { document.body.dataset.themeMode = dark.matches ? 'dark' : 'light'; };
paint();
dark.addEventListener('change', paint);

const main = document.querySelector('main[data-webhook-id]');
const result = main?.querySelector('.new-token-result');
const buttons = [...(main?.querySelectorAll('[data-show-token], [data-new-token]') || [])];

async function csrf() {
  const response = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
  return response.ok ? ((await response.json()).csrf_token || '') : '';
}

async function ask(path, busy, note) {
  buttons.forEach((button) => { button.disabled = true; });
  result.textContent = busy;
  try {
    const response = await fetch('/api/v3/core/webhooks/' + encodeURIComponent(main.dataset.webhookId) + path, {
      method: 'POST', credentials: 'same-origin', cache: 'no-store',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': await csrf()}, body: '{}',
    });
    const answer = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(answer.error || 'That did not work (' + response.status + '). Reload the page and try again.');
    const pre = Object.assign(document.createElement('pre'), {textContent: answer.header});
    pre.dataset.secret = 'true';
    result.replaceChildren(Object.assign(document.createElement('strong'), {textContent: note}), pre);
  } catch (error) {
    result.textContent = error.message;
  } finally {
    buttons.forEach((button) => { button.disabled = false; });
  }
}

main?.querySelector('[data-show-token]')?.addEventListener('click', () =>
  ask('/token/show', 'Showing the token…', 'Copy this header now: it is shown only this once and cannot be shown again.'));
main?.querySelector('[data-new-token]')?.addEventListener('click', async () => {
  if (!await confirmDialog({title: 'Make a new token?', text: 'The current token stops working at once; senders using it get refused until you give them the new one.', approveLabel: 'Make a new token', danger: true})) return;
  ask('/token', 'Making a new token…', 'Copy this header now: it is shown only this once. The old token no longer works.');
});
