'use strict';
// Signed-in browsers (Manage account): every browser signed in to the account, how long a new sign-in
// lasts, and signing out one browser or all the others.
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { createSelectRow } from '../../components/config-rows/config-rows.js';
import { actions, button, day, item, lately, rows, say, status } from '../shared/account-parts.js';

const BROWSERS = [[/Edg(e|A|iOS)?\//, 'Edge'], [/OPR\//, 'Opera'], [/SamsungBrowser\//, 'Samsung Internet'], [/Firefox\/|FxiOS\//, 'Firefox'], [/Chrome\/|CriOS\//, 'Chrome'], [/Safari\//, 'Safari']];
const SYSTEMS = [[/iPhone/, 'iPhone'], [/iPad/, 'iPad'], [/Android/, 'Android'], [/Windows/, 'Windows'], [/CrOS/, 'ChromeOS'], [/Mac OS X|Macintosh/, 'Mac'], [/Linux|X11/, 'Linux']];

/** "Safari on iPhone" from what the browser called itself; its own text when nothing fits. */
export function browserName(agent) {
  const name = BROWSERS.find(([test]) => test.test(agent || ''))?.[1], system = SYSTEMS.find(([test]) => test.test(agent || ''))?.[1];
  return name && system ? name + ' on ' + system : agent || 'Unknown browser';
}

const DAYS = [['1', '1 day'], ['7', '7 days'], ['30', '30 days'], ['90', '90 days']];

export async function mountSignIns(host, page) {
  let disposed = false;
  const line = status();
  const end = (session) => page.request('/auth/sessions/' + encodeURIComponent(session.id), 'DELETE');

  async function load(note = '') {
    const [policy, { sessions }] = await Promise.all([page.request('/auth/session-policy'), page.request('/auth/sessions')]);
    if (disposed) return;
    const others = sessions.filter((s) => !s.current);
    const list = rows('Signed-in browsers');
    for (const session of [...sessions.filter((s) => s.current), ...others]) {
      const row = item(list, browserName(session.user_agent), (session.created_at ? 'Signed in ' + lately(session.created_at) : 'Earlier sign-in') + ' · ends ' + day(session.expires_at), [['Sign out', async () => {
        if (session.current) page.signal('v3-signing-out');
        await end(session);
        if (session.current) page.signal('v3-account-signed-out', { message: 'Signed out.' });
        else await load(browserName(session.user_agent) + ' is signed out.');
      }]], { tag: session.current ? 'This browser' : '' });
      row.row.title = session.user_agent || '';
    }
    // The server fixes how long a guest's sign-in lasts.
    if (page.me().role !== 'guest') createSelectRow(list, { title: 'Keep new sign-ins for', hover: false, options: DAYS, value: String(policy.days), onSave: (value) => page.request('/auth/session-policy', 'PUT', { days: Number(value) }) });
    const all = others.length ? button('Sign out everywhere else', 'danger', async () => {
      if (!await confirmDialog({ title: 'Sign out everywhere else?', text: 'You stay signed in here.', approveLabel: 'Sign out', danger: true })) return;
      all.disabled = true;
      try { for (const session of others) await end(session); await load('Every other browser is signed out.'); }
      catch (error) { await load().catch(() => {}); say(line, error.message, true); }
    }) : null;
    host.replaceChildren(list, ...(all ? [actions(all)] : []), line);
    say(line, note);
  }
  await load();
  return () => { disposed = true; };
}
