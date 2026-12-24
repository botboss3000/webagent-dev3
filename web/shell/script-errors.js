// Sends the script errors web/boot/boot.js kept, once the shell knows who is signed in
// (docs/issue-reporting.md, "System failures"): a signed-in person's go to the server, which
// files them only for an administrator or an account with Issue Reporting on; a signed-out
// page or a guest sends nothing. Never retried; a failure is ignored.
import { csrf } from './api.js';

export async function reportScriptErrors(me) {
  const errors = window.__scriptErrors;
  if (!errors) return;
  if (!me?.user_id || me.role === 'guest') {
    errors.drop();
    return;
  }
  const token = await csrf();
  errors.send((report) => {
    fetch('/api/v3/diagnostics/script-errors', {
      method: 'POST', credentials: 'same-origin', keepalive: true,
      headers: { 'Content-Type': 'application/json', 'x-csrf-token': token },
      body: JSON.stringify(report),
    }).catch(() => {});
  });
}
