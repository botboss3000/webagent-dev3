'use strict';

import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

// The App Settings page's Mail section: whether mail is set up, the password file's state,
// content-free counts and a test mail. The server, sender and caps are edited under
// All Settings (search "mail"); the SMTP password is only ever in the server file.
export function mountMail(section) {
  section.innerHTML = '<h3 class="members-policy-title">Mail</h3>'
    + '<p class="mail-note" data-mail="state" role="status">Loading mail status…</p>'
    + '<p class="mail-note" data-mail="counts"></p>'
    + '<form class="mail-test" hidden><label for="mail-test-to">Send a test mail to</label>'
    + '<input class="ac-input ac-input-lg" id="mail-test-to" type="email" autocomplete="email" inputmode="email" maxlength="254" required>'
    + '<button class="mail-btn" type="submit">Send test mail</button>'
    + '<p class="mail-note" data-mail="result" role="status"></p></form>';
  const state = section.querySelector('[data-mail=state]');
  const counts = section.querySelector('[data-mail=counts]');
  const form = section.querySelector('form');
  const result = section.querySelector('[data-mail=result]');
  async function call(method, body) {
    const me = await fetch('/api/v3/auth/me', {credentials:'same-origin', cache:'no-store'}).then(r=>r.ok?r.json():Promise.reject(Error('Sign in required')));
    const response = await fetch(method==='GET'?'/api/v3/admin/mail':'/api/v3/admin/mail/test', {
      method, credentials:'same-origin', cache:'no-store',
      headers:{'Content-Type':'application/json', ...(method==='GET'?{}:{'x-csrf-token':me.csrf_token})},
      ...(body===undefined?{}:{body:JSON.stringify(body)})
    });
    const data = await response.json().catch(()=>({}));
    if (!response.ok) throw Error(data.error||'Request failed ('+response.status+')');
    return data;
  }
  function describe(data) {
    const settings = data.settings || {};
    if (!settings.configured) {
      state.textContent = 'Mail is not set up on this server. Fill in the mail server, user name, sender address and app address under All Settings (search "mail").';
      form.hidden = true;
    } else {
      const file = {ready:'The password file is in place.', missing:'The password file is missing, so mail waits in the queue and is not sent.', refused:'The password file can be read by others, so the sender refuses it.'}[data.password_file] || '';
      state.textContent = 'Sends through ' + settings.host + ':' + settings.port + ' (' + settings.tls + ') from ' + settings.from_address + '. ' + file;
      form.hidden = false;
    }
    const c = data.counts || {}; const day = c.last_day || {};
    let text = 'Waiting: ' + (c.waiting||0) + '. Last 24 hours: ' + (day.sent||0) + ' sent, ' + (day.failed||0) + ' failed, ' + (day.held||0) + ' held back by limits, ' + (day.dropped||0) + ' expired unsent.';
    if (c.last_error) text += ' Last error: ' + c.last_error + (c.last_error_at ? ' at ' + new Date(c.last_error_at*1000).toLocaleString() : '') + '.';
    counts.textContent = text;
  }
  function load() {
    return call('GET').then(data=>{ if (section.isConnected) describe(data); })
      .catch(error=>{ if (section.isConnected) state.textContent = error.message; });
  }
  form.onsubmit = async event => {
    event.preventDefault();
    const button = form.querySelector('button');
    button.disabled = true;
    result.textContent = 'Queueing…';
    try {
      const data = await call('POST', {to: form.querySelector('input').value.trim()});
      result.textContent = data.queued ? 'Queued. It is sent within a minute when the mail service answers.' : 'Held back: a mail limit was reached.';
      await load();
    } catch (error) {
      result.textContent = error.message;
    } finally {
      button.disabled = false;
    }
  };
  // A tap on the button (not Enter in the field) asks for one short touch pulse.
  form.querySelector('button').addEventListener('click', requestTouchVibration);
  load();
}
