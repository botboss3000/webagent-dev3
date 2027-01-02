// Manage account: who is signed in, then one row per setting with its state, in three groups. A row
// opens in place and only one is open at a time. A guest gets the sign-in form first. The page talks to the shell through window events:
//   v3-account-signed-out {message}  this browser was signed out (password change, own sign-in revoked)
//   v3-account-profile    {profile}  username or display name saved
//   v3-csrf-changed       {token}    a change of sign-in step rotated the CSRF token
// and listens for v3-identity-changed (the shell signed in or out) to redraw.

import { icon } from '../../components/icon/icon.js';
import { createSubpageLinks } from '../../components/subpage-list/subpage-list.js';
import { createAccountSignIn } from '../../components/account-sign-in/account-sign-in.js';
import { loadOwnPlan, mountOwnPlan, planState } from '../../components/plan-panel/plan-panel.js';
import { unfold } from '../../components/motion/motion.js';
import { takePlanReturn } from '../../components/plan-panel/payment.js';
import { actions, button, help, item, node, rows as list } from '../shared/account-parts.js';

const OFFLINE = 'The app is unreachable. Check your connection.';
// The server's answer when too many wrong passwords or codes ended this sign-in.
const SIGNED_OUT = 'Signed out after too many wrong tries. Sign in again.';
const count = (n, one, many = one + 's') => `${n} ${n === 1 ? one : many}`;
const HERE = Intl.DateTimeFormat().resolvedOptions().timeZone || '';
/** One line of words in an open row, for what a guest can see but not change. */
const note = async (host, title, text) => { const box = list(); item(box, title, text); host.append(box); };

/* One entry per row; `icon` is a Lucide name. `state(read, me)` gives the words at the row's right edge: text, or {text, warn}
   when something waits for the person, or null to leave the row out. `watch` matches the writes that
   can change it. `mount(host, page)` fills the open row and may return a function that stops it. */
const ROWS = {
  profile: { icon: 'user', title: 'Profile', watch: /^\/auth\/(profile|email)/,
    state: async (read, me) => {
      const data = await read('/auth/email');
      if (!data.mail_set_up) return me.display_name || me.user;
      if (data.pending) return { text: 'Email not confirmed', warn: true };
      if (data.ended) return { text: 'Send the email link again', warn: true };
      return data.email || { text: 'No email yet', warn: true };
    },
    mount: (host, page) => import('./profile.js').then((m) => m.mountProfile(host, page)) },
  zone: { icon: 'clock', title: 'Time Zone', watch: /^\/auth\/time-zone/,
    state: async (read, me) => {
      const zone = me.role === 'guest' ? HERE : me.time_zone;
      if (!zone) return { text: 'Not set', warn: true };
      const city = zone.split('/').pop().replaceAll('_', ' ');
      try { return `${city}, ${new Date().toLocaleTimeString([], { timeZone: zone, hour: 'numeric', minute: '2-digit' })}`; } catch { return city; }
    },
    // The server keeps no zone for a guest: this browser's goes with each message.
    mount: (host, page) => (page.me().role === 'guest' ? note(host, HERE || 'Not known', 'Taken from this browser. With an account you can choose another.')
      : import('./time-zone.js').then((m) => m.mountTimeZone(host, page))) },
  plan: { icon: 'gauge', title: 'Plan', watch: /^\/billing/,
    state: async (read, me) => {
      if (me.role === 'guest') return 'Guest';
      return planState(await loadOwnPlan(read));
    },
    mount: async (host, page) => {
      // The server gives a guest no plan to read.
      if (page.me().role === 'guest') return note(host, 'Guest', 'Guests have no plan of their own. Create an account to get one.');
      return mountOwnPlan(host, { request: page.request, user: page.me().user_id, changed: () => page.reread('plan') });
    } },
  security: { icon: 'lock', title: 'Password and Authentication', watch: /^\/auth\/(totp|recovery-codes|passkeys)/,
    state: async (read) => {
      const [factors, { passkeys }] = await Promise.all([read('/auth/second-factors'), read('/auth/passkeys')]);
      if (passkeys.some((p) => p.possibly_copied)) return { text: 'Check a passkey', warn: true };
      if (factors.totp && factors.recovery_codes_left <= 2) return { text: count(factors.recovery_codes_left, 'code') + ' left', warn: true };
      return factors.totp ? 'Authenticator on' : passkeys.length ? count(passkeys.length, 'passkey') : 'Authenticator off';
    },
    mount: (host, page) => import('./security.js').then((m) => m.mountSecurity(host, page)) },
  browsers: { icon: 'monitor', title: 'Signed-in Browsers', watch: /^\/auth\/(sessions|session-policy|totp|recovery-codes|passkeys)/,
    state: async (read) => count((await read('/auth/sessions')).sessions.length, 'browser'),
    mount: (host, page) => import('./sign-ins.js').then((m) => m.mountSignIns(host, page)) },
  push: { icon: 'bell', title: 'Notifications', watch: /^\/push/,
    state: async (read, me) => {
      const data = await read('/push').catch((error) => { if (error.status === 403) return {}; throw error; });
      if (!data.available) return data.account ? 'Needs an account' : null;
      const { here } = await import('../../push/device.js').then(async (push) => ({ here: (await push.subscribed()) && push.remembered(me)?.device }));
      const others = data.devices.filter((d) => d.on && d.id !== here).length;
      return (here && data.devices.some((d) => d.id === here && d.on) ? 'On here' : 'Off here') + (others ? `, on for ${others} other${others === 1 ? '' : 's'}` : '');
    },
    mount: (host, page) => import('./push-devices.js').then((m) => m.mountPushDevices(host, page.request, page.me())) },
  linked: { icon: 'puzzle', title: 'Linked Browsers', watch: /^\/browser/,
    state: async (read) => {
      const [{ devices = [] }, { consents = [] }] = await Promise.all([read('/browser/devices'), read('/browser/consents')]);
      const asked = consents.filter((c) => c.state === 'asked').length;
      if (asked) return { text: count(asked, 'site') + ' to approve', warn: true };
      if (devices.some((d) => d.outdated)) return { text: 'Update the extension', warn: true };
      return devices.length ? count(devices.length, 'browser') : 'None';
    },
    mount: (host, page) => import('./linked-browsers.js').then((m) => m.mountLinkedBrowsers(host, page.request)) },
  connected: { icon: 'plug', title: 'Connected Agents', watch: /^\/outside-/,
    state: async (read) => {
      const { available, more, connections } = await read('/outside-connections');
      // Nothing to say while nobody can connect one and none is left from before.
      if (!available && !connections.length) return null;
      const held = connections.filter((c) => c.held).length;
      if (held) return { text: `${held} stopped`, warn: true };
      return connections.length ? connections.length + (more ? '+' : '') + (connections.length === 1 ? ' connection' : ' connections') : 'None';
    },
    mount: (host, page) => import('../../components/connected-agents/connected-agents.js').then((m) => m.mountConnectedAgents(host, page.request)) },
  sites: { icon: 'globe', title: 'Signed-in Sites', watch: /^\/browser\/sites/,
    state: async (read) => { const n = (await read('/browser/sites')).sites.length; return n ? count(n, 'site') : 'None'; },
    mount: (host, page) => import('./saved-sites.js').then((m) => m.mountSavedSites(host, page.request)) },
  own: { icon: 'server', title: 'My Models', watch: /^\/models\/(me|bridge)/,
    state: async (read) => { const n = Object.keys((await read('/models/me/models')).entries).length; return n ? count(n, 'model') : 'None'; },
    mount: (host, page) => import('./my-models.js').then((m) => m.mountMyModels(host, page.request)) },
};

const GROUPS = [
  ['You', ['profile', 'security', 'zone']],
  ['Account', ['plan', 'own', 'connected', 'sites']],
  ['Devices', ['browsers', 'push', 'linked']],
];
// A guest gets the sign-in form on top of Account; what needs an account is left out.
const GUEST_GROUPS = [['Account', ['zone', 'plan']], ['Devices', ['browsers', 'push', 'linked']]];

export function mountAccount(mount) {
  const root = mount.querySelector('.account-page'), groups = root.querySelector('.account-groups');
  let me = null, csrf = '', generation = 0;
  let open = null; // {id, stop}
  let guestForm = null;
  const rows = new Map();
  const signal = (name, detail) => window.dispatchEvent(new CustomEvent(name, { detail }));

  async function request(path, method = 'GET', body) {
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
      Object.assign(error, { status: response.status, data });
      // The tenth wrong password or code ended this sign-in: leave the page signed out.
      if (response.status === 401 && data.error === SIGNED_OUT) signal('v3-account-signed-out', { message: data.error });
      throw error;
    }
    // A saved change shows at once in the rows it concerns.
    if (method !== 'GET') void states([...rows.keys()].filter((id) => ROWS[id].watch?.test(path)));
    return data;
  }

  const page = {
    request, signal, me: () => me,
    update(profile) { me = { ...me, ...profile }; who(); void states(['profile', 'zone']); },
    reread: (id) => void states([id]),
    signedInAgain(token) { csrf = token; signal('v3-csrf-changed', { token }); },
  };

  function who() {
    const name = me.role === 'guest' ? 'Guest' : me.display_name || me.user || '';
    root.querySelector('.account-who-avatar').textContent = name.slice(0, 1).toUpperCase();
    root.querySelector('.account-who-name').textContent = name;
    root.querySelector('.account-who-user').textContent = me.role === 'guest' ? 'Guest account' : me.user || '';
  }

  /** Reads the states of `ids` again; two rows that need the same answer ask once. */
  async function states(ids) {
    const current = generation, answers = new Map();
    const read = (path) => { if (!answers.has(path)) answers.set(path, request(path)); return answers.get(path); };
    await Promise.all(ids.map(async (id) => {
      const row = rows.get(id);
      if (!row) return;
      let state;
      try { state = await ROWS[id].state(read, me); } catch { state = { text: 'Could not load', warn: true }; }
      if (current !== generation) return;
      row.box.hidden = state === null;
      row.state.classList.remove('sk-shimmer');
      row.state.textContent = state?.text ?? state ?? '';
      row.state.classList.toggle('is-warn', Boolean(state?.warn));
      row.box.closest('.account-group').hidden = [...row.box.parentElement.children].every((child) => child.hidden);
    }));
  }

  function close() {
    if (!open) return;
    const { id, stop } = open, row = rows.get(id);
    open = null;
    stop();
    row.box.classList.remove('expanded');
    row.head.setAttribute('aria-expanded', 'false');
    // What it held goes once it has shrunk.
    const held = [...row.body.childNodes];
    void unfold(row.body, false).then(() => { for (const part of held) part.remove(); });
  }

  function toggle(id) {
    const row = rows.get(id), was = open?.id === id;
    // The row pressed stays under the finger while a longer one above it closes.
    const scroller = root.closest('.content-body') || document.scrollingElement, top = row.head.getBoundingClientRect().top;
    const stay = () => { scroller.scrollTop += row.head.getBoundingClientRect().top - top; };
    close();
    if (!was) {
      let stopped = false, end = null;
      open = { id, stop: () => { stopped = true; end?.(); } };
      row.box.classList.add('expanded');
      row.head.setAttribute('aria-expanded', 'true');
      const host = node('div', '', 'account-section');
      const bar = node('div', '', 'account-loading sk-shimmer');
      row.body.replaceChildren(bar, host);
      let moving = true;
      const follow = () => { if (moving && open?.id === id) { stay(); requestAnimationFrame(follow); } };
      const rests = unfold(row.body, true).then(() => { if (open?.id === id) stay(); moving = false; });
      follow();
      Promise.resolve(ROWS[id].mount(host, page)).then((stop) => { bar.remove(); if (stopped) { stop?.(); return; } end = stop; void rests.then(() => { if (!stopped) reveal(row.box, scroller); }); }, (error) => {
        bar.remove();
        host.replaceChildren(help(error.message), actions(button('Try again', '', () => { toggle(id); toggle(id); void states([id]); })));
      });
    }
    stay();
  }

  /** Scrolls an opened row up until its end shows clear of the view's edge fade, but never past its own heading. */
  function reveal(box, scroller) {
    const view = scroller.getBoundingClientRect(), r = box.getBoundingClientRect(), hidden = r.bottom + 36 - Math.min(view.bottom, innerHeight);
    if (hidden > 0) scroller.scrollBy({ top: Math.min(hidden, r.top - Math.max(view.top, 0) - 36), behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  }

  // The sidebar's own form, kept while the page redraws so typed words stay.
  function signInForm() {
    const box = node('div', '', 'account-section account-guest');
    box.append(help('Create an account to keep your guest chats, or log in to one you have.'), createAccountSignIn({ register: true, agent: me.home_agent || '' }).element);
    return box;
  }

  function build() {
    rows.clear();
    const guest = me.role === 'guest';
    groups.replaceChildren(...(guest ? GUEST_GROUPS : GROUPS).map(([title, shown]) => {
      const section = node('section', '', 'account-group');
      section.setAttribute('aria-label', title);
      section.append(node('h2', title, 'account-group-title'));
      if (guest && title === 'Account') section.append(guestForm ||= signInForm());
      // The app's settings rows (Identity, Settings): the state and a chevron are each row's figure.
      const figures = new Map(shown.map((id) => {
        const figure = node('span', '', 'spl-figure account-figure'), state = node('span', '', 'account-state sk-shimmer'), chevron = node('span', '', 'account-chevron');
        chevron.innerHTML = icon('chevron', 14);
        figure.append(state, chevron);
        return [id, { figure, state }];
      }));
      const { menu } = createSubpageLinks(section, { label: title, items: shown.map((id) => ({ id, title: ROWS[id].title, icon: ROWS[id].icon, figure: figures.get(id).figure, onSelect: toggle })) });
      for (const line of [...menu.children]) {
        const head = line.querySelector('.spl-row'), id = head.dataset.registerLink, box = node('div', '', 'account-row'), body = node('div', '', 'account-body');
        // It opens in place here: its own words and state name it, not "Open …".
        head.removeAttribute('aria-label');
        head.querySelector('.spl-hint').remove();
        head.setAttribute('aria-expanded', 'false'); head.setAttribute('aria-controls', 'account-body-' + id);
        body.id = 'account-body-' + id;
        box.dataset.row = id;
        // Hidden until its state is known, for a row that may not apply.
        box.hidden = id === 'push' || id === 'connected';
        line.replaceWith(box); box.append(line, body);
        rows.set(id, { box, head, body, state: figures.get(id).state });
      }
      return section;
    }));
  }

  // Reads the signed-in account again and redraws the rows.
  async function refresh() {
    const current = ++generation, keep = open?.id;
    const response = await fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' });
    if (current !== generation) return;
    close();
    if (!response.ok) { groups.replaceChildren(help('Signed out.')); return; }
    me = await response.json();
    csrf = me.csrf_token || '';
    who();
    build();
    // Back from a payment page, or sent here to buy: the Plan row opens by itself.
    const plan = me.role !== 'guest' && takePlanReturn(me.user_id) ? 'plan' : null;
    if (rows.has(plan || keep)) toggle(plan || keep);
    await states([...rows.keys()]);
  }

  const redraw = () => void refresh().catch(() => {});
  const newToken = (event) => { csrf = event.detail.token; };
  window.addEventListener('v3-identity-changed', redraw);
  window.addEventListener('v3-csrf-changed', newToken);
  return { refresh, dispose() { generation += 1; close(); window.removeEventListener('v3-csrf-changed', newToken); window.removeEventListener('v3-identity-changed', redraw); }, home: close };
}
