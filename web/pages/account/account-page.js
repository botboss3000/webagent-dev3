// Manage account, moved out of legacy shell/app.js so the old and the new shell run one copy.
// The page talks to whichever shell holds it through window events:
//   v3-account-signed-out {message}  this browser was signed out (password change, own sign-in revoked)
//   v3-account-profile    {profile}  username or display name saved
//   v3-csrf-changed       {token}    the authenticator setup rotated the CSRF token
// and listens for v3-identity-changed (the shell signed in or out) to redraw.

import { mountAvailableModels } from './available-models.js';
import { passkeyReauth, passkeysSupported } from '../../components/passkey/passkey.js';
import { loadOwnPlan, renderPlanPanel } from '../../components/plan-panel/plan-panel.js';

const OFFLINE = 'The app is unreachable. Check your connection.';
// The server's answer when too many wrong passwords or codes ended this sign-in.
const SIGNED_OUT = 'Signed out after too many wrong tries. Sign in again.';

export function mountAccount(mount) {
  const $ = (id) => mount.querySelector('#' + id);
  let me = null;
  let csrf = '';
  let generation = 0;
  let disposers = [];

  const signal = (name, detail) => window.dispatchEvent(new CustomEvent(name, { detail }));

  async function api(path, method = 'GET', body) {
    let response;
    try {
      response = await fetch('/api/v3' + path, {
        method, credentials: 'same-origin', cache: 'no-store',
        headers: { 'Content-Type': 'application/json', ...(method === 'GET' ? {} : { 'x-csrf-token': csrf }) },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    } catch { throw Error(OFFLINE); }
    const data = await response.json().catch(() => ({}));
    if (!response.ok) {
      const error = Error(data.error || data.message || 'Request failed (' + response.status + ')');
      error.status = response.status;
      // The tenth wrong password or code ended this sign-in: leave the page signed out.
      if (response.status === 401 && data.error === SIGNED_OUT) signal('v3-account-signed-out', { message: data.error });
      throw error;
    }
    return data;
  }

  /** Set an inline password error and its accessible invalid/description state. */
  function passwordError(fieldId, errorId, message = '') {
    const field = $(fieldId);
    const error = $(errorId);
    const descriptions = new Set((field.getAttribute('aria-describedby') || '').split(/\s+/).filter(Boolean));
    descriptions.add(errorId); field.setAttribute('aria-describedby', [...descriptions].join(' '));
    error.textContent = message; error.hidden = !message;
    if (message) field.setAttribute('aria-invalid', 'true'); else field.removeAttribute('aria-invalid');
  }

  function render() {
    const guest = me.role === 'guest';
    for (const id of ['account-profile-form', 'account-password-form', 'account-session-policy-form', 'account-time-zone-form']) $(id).hidden = guest;
    renderTimeZone();
    $('account-identity').textContent = me.user || '';
    $('account-login-name').value = me.user || '';
    $('account-display-name').value = me.display_name || me.user || '';
  }

  function dispose() {
    for (const stop of disposers) stop?.();
    disposers = [];
  }

  async function loadPlan() {
    const section = $('account-plan-section');
    section.hidden = me.role === 'guest';
    if (section.hidden) return;
    try {
      const { plan, billing } = await loadOwnPlan(api);
      renderPlanPanel($('account-plan'), { plan, billing, request: api, actions: true });
    } catch (error) { $('account-plan').textContent = 'Plan unavailable: ' + error.message; }
  }

  async function loadSessions() {
    try {
      const [policy, listing] = await Promise.all([api('/auth/session-policy'), api('/auth/sessions')]);
      $('account-session-days').value = String(policy.days);
      const list = $('account-sessions');
      list.replaceChildren();
      for (const entry of listing.sessions) {
        const row = document.createElement('div'); row.className = 'account-signin-row';
        const details = document.createElement('div'); details.className = 'account-signin-details';
        const name = document.createElement('strong'); name.textContent = entry.current ? 'This browser' : (entry.user_agent || 'Unknown browser');
        const dates = document.createElement('span');
        const when = entry.created_at ? new Date(entry.created_at * 1000).toLocaleString() : 'Earlier sign-in';
        dates.textContent = when + ' · expires ' + new Date(entry.expires_at * 1000).toLocaleString();
        details.append(name, dates);
        const revoke = document.createElement('button'); revoke.type = 'button';
        revoke.textContent = entry.current ? 'Sign out' : 'Revoke';
        revoke.onclick = async () => {
          await api('/auth/sessions/' + encodeURIComponent(entry.id), 'DELETE');
          if (entry.current) signal('v3-account-signed-out', { message: 'Signed out.' });
          else await refresh();
        };
        revoke.className = 'account-btn'; row.append(details, revoke); list.append(row);
      }
      if (!listing.sessions.length) list.textContent = 'No active sign-ins.';
      $('account-sessions-status').textContent = '';
    } catch (error) { $('account-sessions-status').textContent = error.message; }
  }

  // Reads the signed-in account again and redraws every section.
  async function refresh() {
    const current = ++generation;
    dispose();
    const response = await fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' });
    if (current !== generation) return;
    if (!response.ok) { $('account-identity').textContent = 'Signed out'; return; }
    me = await response.json();
    csrf = me.csrf_token || '';
    render();
    disposers.push(mountAvailableModels($('account-available-models'), api));
    void import('./my-models.js').then(({ mountMyModels }) => {
      if (current === generation) disposers.push(mountMyModels($('account-my-models'), api));
    }).catch(() => {});
    // Loaded when the page opens, so they stay out of the start-up module graph.
    void import('./push-devices.js').then(({ mountPushDevices }) => {
      if (current === generation) disposers.push(mountPushDevices($('account-push'), api, me));
    }).catch(() => {});
    void import('./linked-browsers.js').then(({ mountLinkedBrowsers }) => {
      if (current === generation) disposers.push(mountLinkedBrowsers($('account-linked-browsers'), api));
    }).catch(() => {});
    // People only: guests have no address or authenticator (the server refuses them too).
    const guest = me.role === 'guest';
    $('account-email').hidden = guest;
    $('account-second-factor').hidden = guest;
    $('account-passkeys').hidden = guest;
    if (!guest) {
      void import('./email.js').then(({ mountEmail }) => {
        if (current === generation) disposers.push(mountEmail($('account-email'), api));
      }).catch(() => {});
      void import('./second-factor.js').then(({ mountSecondFactor }) => {
        if (current === generation) disposers.push(mountSecondFactor($('account-second-factor'), api, (token) => {
          csrf = token;
          signal('v3-csrf-changed', { token });
        }));
      }).catch(() => {});
      void import('./passkeys.js').then(({ mountPasskeys }) => {
        if (current === generation) disposers.push(mountPasskeys($('account-passkeys'), api, (token) => {
          csrf = token;
          signal('v3-csrf-changed', { token });
        }));
      }).catch(() => {});
    }
    void loadPlan();
    await loadSessions();
  }

  $('account-current-password').addEventListener('input', () => passwordError('account-current-password', 'account-current-password-error'));
  // A new username needs the current password, or a passkey (a fresh proof for this sign-in);
  // the display name alone needs neither.
  const renamed = () => $('account-login-name').value.trim() !== (me.user || '');
  // "Use a passkey" only for an account that has one (asked once per page).
  let hasPasskey = null;
  $('account-login-name').addEventListener('input', async () => {
    $('account-profile-proof').hidden = !renamed();
    if (hasPasskey === null && passkeysSupported()) {
      hasPasskey = false;
      hasPasskey = await api('/auth/second-factors').then(data => data.passkeys > 0).catch(() => false);
    }
    $('account-profile-passkey').hidden = !renamed() || !hasPasskey;
  });
  async function saveProfile(proof) {
    const status = $('account-profile-status');
    const display_name = $('account-display-name').value.trim();
    const username = $('account-login-name').value.trim();
    if (!display_name || !username) { status.textContent = 'Enter a username and display name.'; return; }
    try {
      if (proof === 'passkey') await passkeyReauth(api);
      const password = $('account-profile-password').value;
      const body = { username, display_name, ...(renamed() && proof !== 'passkey' && password ? { current_password: password } : {}) };
      const profile = await api('/auth/profile', 'PUT', body);
      $('account-profile-password').value = '';
      $('account-profile-proof').hidden = true;
      $('account-profile-passkey').hidden = true;
      me = { ...me, ...profile };
      render();
      signal('v3-account-profile', { profile });
      status.textContent = 'Saved';
    } catch (error) { status.textContent = error.message; }
  }
  $('account-profile-form').onsubmit = (event) => { event.preventDefault(); saveProfile('password'); };
  $('account-profile-passkey').onclick = () => saveProfile('passkey');
  $('account-password-form').onsubmit = async (event) => {
    event.preventDefault();
    const status = $('account-password-status');
    passwordError('account-current-password', 'account-current-password-error');
    status.classList.remove('is-error'); status.textContent = '';
    const current_password = $('account-current-password').value;
    const new_password = $('account-new-password').value;
    if (new_password !== $('account-confirm-password').value) {
      status.classList.add('is-error');
      status.textContent = 'New passwords do not match.';
      return;
    }
    try {
      await api('/auth/change-password', 'POST', { current_password, new_password });
      $('account-password-form').reset();
      signal('v3-account-signed-out', { message: 'Password changed. Sign in again.' });
    } catch (error) {
      if (error.status === 403 && error.message === 'Current password is incorrect') {
        passwordError('account-current-password', 'account-current-password-error', 'Current password is incorrect. Please try again.');
      } else { status.classList.add('is-error'); status.textContent = error.message; }
    }
  };
  // The saved zone and where it came from; the browser fills it in until one is chosen here.
  function renderTimeZone() {
    const list = $('account-time-zone-list');
    if (!list.childElementCount && Intl.supportedValuesOf) {
      for (const zone of Intl.supportedValuesOf('timeZone')) { const option = document.createElement('option'); option.value = zone; list.append(option); }
    }
    $('account-time-zone').value = me?.time_zone || '';
    $('account-time-zone-status').textContent = !me?.time_zone ? 'Not set yet.'
      : me.time_zone_source === 'manual' ? 'Chosen by you.' : 'Taken from your browser.';
  }
  async function saveTimeZone(zone) {
    const status = $('account-time-zone-status');
    try {
      const saved = await api('/auth/time-zone', 'PUT', { time_zone: zone, source: 'manual' });
      me = { ...me, ...saved };
      renderTimeZone();
      status.textContent = 'Saved. Chosen by you.';
    } catch (error) { status.textContent = error.message; }
  }
  $('account-time-zone-form').onsubmit = (event) => { event.preventDefault(); void saveTimeZone($('account-time-zone').value.trim()); };
  $('account-time-zone-browser').onclick = () => void saveTimeZone(Intl.DateTimeFormat().resolvedOptions().timeZone || '');
  $('account-sessions-refresh').onclick = () => void refresh();
  $('account-session-policy-form').onsubmit = async (event) => {
    event.preventDefault();
    const status = $('account-session-policy-status');
    try {
      await api('/auth/session-policy', 'PUT', { days: Number($('account-session-days').value) });
      status.textContent = 'Saved. Applies to new sign-ins.';
    } catch (error) { status.textContent = error.message; }
  };
  window.addEventListener('v3-identity-changed', () => void refresh().catch(() => {}));
  return { refresh, dispose };
}
