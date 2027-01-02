// Typing /login or /signup in a chat opens a card in the panel above the message box, where approvals
// show (#chat-action-panel): the sidebar's own sign-in form in the app, and in the website widget the
// button that opens sign-in in a popup at the app's address. docs/guest-accounts.md, "In the chat".
import { agentChatPath, openRoute, readAgentPath } from '../../shell/agent-address.js';
import { createChatAction } from './chat-action-panel.js';

/** 'login', 'signup' or null. Whatever follows the command belongs to it and is dropped, so a password
 * typed on the same line never reaches the agent, a model or the chat's history. */
export function signInCommand(text) {
  return /^\/(login|signup)(?:\s|$)/i.exec(String(text || '').trim())?.[1].toLowerCase() || null;
}

// Links the sheets a page lacks, whatever version its own links carry.
function styles(paths) {
  for (const path of paths) {
    const { href, pathname } = new URL(path, import.meta.url);
    if ([...document.styleSheets].some((sheet) => sheet.href && new URL(sheet.href).pathname === pathname)) continue;
    if (document.querySelector(`link[href="${href}"]`)) continue;
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
}

// The panel of the open session, or one of its own before the chat has a session.
function panelHost(surface) {
  const open = surface.querySelector('#chat-action-panel');
  if (open) return open;
  styles(['../panels/panels.css']);
  const band = Object.assign(document.createElement('div'), { className: 'chat-footer-notices' });
  band.dataset.composerKeep = '';
  band.dataset.signInBand = '';
  const host = Object.assign(document.createElement('div'), { id: 'chat-action-panel' });
  band.append(host);
  surface.querySelector('#composer').prepend(band);
  // An opened session brings its own panel, and only one may carry the id.
  surface.addEventListener('chat:session', () => band.remove(), { once: true });
  return host;
}

/** Shows one card on `surface`, replacing an earlier one. An action closes the card before it runs, so
 * a popup it opens keeps the press; `keep` leaves it open. Returns { node, close, title(text) }. */
function showCard(surface, { title, message, body = null, actions = [] }) {
  surface.querySelector('[data-sign-in-card]')?.remove();
  surface.querySelector('[data-sign-in-band]')?.remove();
  const host = panelHost(surface);
  const close = () => {
    node.remove();
    surface.querySelector('[data-sign-in-band]')?.remove();
  };
  const node = createChatAction({ title, message, body, actions: [{ label: 'Dismiss', run: close },
    ...actions.map(({ run, keep, ...item }) => ({ ...item, run: () => { if (!keep) close(); return run(); } }))] });
  node.classList.add('chat-action-sign-in');
  node.dataset.signInCard = '';
  // The message box changes height with the focus around it (a phone hides it while a field here is typed
  // in), so a press on a button moves no focus, or the button would leave from under the finger.
  node.addEventListener('mousedown', (event) => { if (event.target.closest('button')) event.preventDefault(); });
  host.append(node);
  return {
    node,
    close,
    title(text) {
      node.querySelector('.chat-action-heading strong').textContent = text;
      node.setAttribute('aria-label', text);
    },
  };
}

/** The website widget's card. It holds no password field: `signIn` opens the popup at the app's address. */
export function openWidgetSignIn(surface, { agent, message, identity = '', register = false, signIn, guest = null,
  label = register ? 'Create account' : 'Sign in', title = register ? `Create an account for ${agent}` : `Sign in to ${agent}` }) {
  const card = showCard(surface, {
    title,
    message: identity ? `Signed in as ${identity}. ${message}` : message,
    actions: [{ label, kind: 'approve', run: signIn }, ...(guest ? [{ label: 'Continue as guest', run: guest }] : [])],
  });
  card.node.querySelector('.chat-action-approve').focus({ preventScroll: true });
}

// A guest who signs in leaves the guest account's chat behind, so the page comes back without it, on
// the same agent; every other sign-in and a new account keep the open chat.
function signedIn({ register, guest, agentId }) {
  if (guest && !register) {
    const url = new URL(window.location.href);
    url.searchParams.delete('session_id');
    const path = readAgentPath(url.pathname);
    if (openRoute().startsWith('/chat') || (path && !path.page)) {
      url.pathname = agentChatPath(agentId);
      url.hash = '';
    }
    window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash);
  }
  window.location.reload();
}

/** The app's card: the sidebar's form for a signed-out visitor or a guest, and who is signed in for
 * anyone else. `say` is a line under the form, such as why the chat asks. */
export async function openChatSignIn(surface, { agentId, register = false, say = '' }) {
  const { api } = await import('../../shell/api.js');
  const me = await api('/auth/me?agent=' + encodeURIComponent(agentId)).catch((error) => { if (error.status === 401) return null; throw error; });
  // Signed in, but not with the accounts this agent has: the form, which says what it ends.
  const elsewhere = me?.other_accounts ? { name: me.display_name || me.user, guest: me.role === 'guest' } : null;
  if (me && me.role !== 'guest' && !elsewhere) {
    // In a frame (the extension's side panel) the browser may keep this page's storage apart from the app's, so the app
    // could not be told that this was the person's own Sign Out (shell/sign-in-again.js).
    if (window.parent !== window) {
      showCard(surface, {
        title: `Signed in as ${me.display_name || me.user}`,
        message: 'To use another account, sign out in the app first. This signs you out here too.',
        actions: [{ label: 'Open the app', kind: 'approve', run: async () => { window.open('/app#/account', '_blank', 'noopener'); } }],
      });
      return;
    }
    showCard(surface, {
      title: `Signed in as ${me.display_name || me.user}`,
      message: 'To use another account, sign out first. This signs you out of the whole app in this browser.',
      actions: [{ label: 'Sign out', kind: 'approve', keep: true, run: async () => {
        // The shell clears saved conversations and reloads, as after Sign Out in the sidebar.
        // Their own Sign Out, so no tab says they were signed out; a chat outside the shell has no one else to record it.
        try { (await import('../../shell/sign-in-again.js')).forgetSignIn(); } catch { /* signing out goes on */ }
        window.dispatchEvent(new Event('v3-signing-out'));
        try { await api('/auth/logout', 'POST', {}); } finally { window.dispatchEvent(new Event('v3-account-signed-out')); }
        // A chat outside the shell (the extension's side panel, a handed-over chat) has nobody to do that.
        setTimeout(() => window.location.reload(), 3000);
      } }],
    });
    return;
  }
  styles(['button/button.css', 'list/list.css', 'config-controls/config-controls.css', 'config-rows/config-rows.css', 'account-sign-in/account-sign-in.css', 'confirm-dialog/confirm-dialog.css']
    .map((file) => '../../components/' + file));
  const { createAccountSignIn } = await import('../../components/account-sign-in/account-sign-in.js');
  const agent = surface.chatAgentMeta?.name || 'this agent';
  const titleFor = (on) => (on ? `Create an account to chat with ${agent}` : `Sign in to chat with ${agent}`);
  let card = null;
  const form = createAccountSignIn({
    register, forgot: true, agent: agentId, elsewhere, onMode: (on) => card?.title(titleFor(on)),
    onSignedIn: (registered) => signedIn({ register: registered && !elsewhere, guest: Boolean(me), agentId }),
  });
  card = showCard(surface, { title: titleFor(register), body: form.element });
  form.say(say);
  form.element.querySelector('input').focus({ preventScroll: true });
}
