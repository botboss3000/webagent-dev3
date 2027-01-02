// The join page: what an invitation link opens, signed in or not, instead of the app
// (docs/shared-conversations.md). It shows who invites and what the person will see, signs them in
// or makes them a guest, and joins. Everything from people is set as text. The shell draws it before
// it starts (shell.js boot), so nothing of the app loads for somebody who only looks at a link.

import { brand } from '../../shared-assets/brand/brand.js';
import { api } from '../../shell/api.js';
import { forgetInvitation } from '../../shell/join-link.js';
import { MARK, keepReturn } from '../../shell/website-return.js';
import { agentAvatarElement } from '../../components/agent-avatar/agent-avatar.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';

const SHEET = new URL('./join.css', import.meta.url).href;
const NAME_MAX = 40;

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });

function styles() {
  if (document.querySelector(`link[href="${SHEET}"]`)) return Promise.resolve();
  return new Promise((resolve) => {
    const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href: SHEET });
    link.onload = link.onerror = () => resolve();
    document.head.append(link);
  });
}

/** What a failed step tells the person; a dead link has its own page. */
function reason(error) {
  if (error.status === 'name') return 'Type a name, up to 40 characters.';
  if (error.status === 403) return 'You can\'t use this agent.';
  if (error.status === 429) return 'Too many tries. Wait a minute and try again.';
  if (error.status === 503) return 'This agent is busy. Try again later.';
  return 'Couldn\'t join. Try again.';
}

/** The name as the server takes it, or '' when it would refuse it. */
export function validName(value) {
  const name = value.trim();
  return name && [...name].length <= NAME_MAX && !/\p{Cc}/u.test(name) ? name : '';
}

/**
 * Draws the page for `token`; `onDrawn` runs once it shows something. Resolves with `{joined}`: the
 * chat, `{id, agent_id}`, or null when the person goes to the app without joining. After a join the
 * page stays over the app until `finish()`, which the shell calls once the chat is drawn. The Components
 * page draws it `into` a sample and answers what it asks with `request`.
 */
export async function showJoin(token, { onDrawn = () => {}, into = document.body, request = api } = {}) {
  await styles();
  const page = node('main', 'join-page');
  const card = node('div', 'join-card');
  page.append(card);
  into.append(page);
  const app = into === document.body && document.querySelector('.app');
  if (app) app.inert = true;
  const finish = () => { if (app) app.inert = false; page.remove(); };

  return new Promise((resolve) => {
    // One id for every try: the server answers a repeated request with the first result.
    const requestId = crypto.randomUUID();
    const press = (label, act, className) => {
      const button = node('button', className, label);
      button.type = 'button';
      button.addEventListener('click', (event) => { requestTouchVibration(event); act(button); });
      return button;
    };
    const leave = () => { forgetInvitation(); finish(); resolve({ joined: null }); };
    const dead = () => {
      forgetInvitation();
      card.replaceChildren(node('h1', 'join-title', 'This link doesn\'t work any more'),
        node('p', 'join-text', 'Ask the person who sent it for a new one.'),
        press(`Go to ${brand.name}`, leave, 'btn btn-primary'));
    };
    const signIn = (note) => { void import('../../shell/sign-in/sign-in.js').then(({ showSignIn }) => showSignIn({ guest: false })).catch(() => { note.textContent = 'Couldn\'t join. Try again.'; }); };
    async function redeem() {
      const chat = await api('/chat-invitations/redeem', 'POST', { token, client_request_id: requestId });
      const open = () => { forgetInvitation(); resolve({ joined: { id: chat.session_id, agent_id: chat.agent_id }, finish }); };
      // Without an answer about who they are, the website could not open this chat for them.
      const me = chat.website ? await api('/auth/me').catch(() => null) : null;
      if (me?.user_id) onWebsite(chat, me.user_id, open);
      else open();
    }

    /** Joined by a link made on a website: they go on there or here. The link stays kept until they
     *  choose the app, so a reload, or Back from the website, shows this again. */
    function onWebsite(chat, user, open) {
      const { origin, page } = chat.website;
      const site = new URL(origin).host;
      const back = node('a', 'btn btn-primary', 'Continue on the website');
      back.href = page + MARK;
      back.rel = 'noreferrer';
      back.addEventListener('click', (event) => {
        requestTouchVibration(event);
        keepReturn({ user, agent: chat.agent_id, origin, session: chat.session_id });
      });
      const title = node('h1', 'join-title', 'You\'re in the chat');
      title.tabIndex = -1;
      card.replaceChildren(title, node('p', 'join-text', `It started on ${site}. Go on there: press Connect in the chat on that page.`),
        back, press(`Stay in ${brand.name}`, open, 'btn'));
      title.focus({ preventScroll: true });
    }

    function draw(link) {
      const agent = { name: link.agent_name, ...link.agent_avatar };
      const note = node('p', 'join-error');
      note.setAttribute('role', 'alert');
      const known = Boolean(link.inviter_name);
      const parts = [agentAvatarElement(agent, 64),
        node('h1', 'join-title', known ? `${link.inviter_name} invites you to a chat with ${link.agent_name}` : `You're invited to a chat with ${link.agent_name}`),
        node('p', 'join-text', link.whole_history ? 'You\'ll see everything written so far.' : 'You\'ll see the chat from the moment you join.'),
        node('p', 'join-text', `The people in the chat see your name. ${known ? link.inviter_name : 'The person who invited you'} decides what the agent may do.`)];
      // One step at a time; a refusal shows, and the button works again.
      const run = async (button, work) => {
        note.textContent = '';
        button.disabled = true;
        const label = button.textContent;
        button.textContent = 'Joining…';
        try { await work(); }
        catch (error) {
          if (error.status === 404) { dead(); return; }
          if (error.status === 401) { askSignIn(); return; }
          note.textContent = reason(error);
          button.textContent = label;
          button.disabled = false;
        }
      };
      if (link.signed_in_as !== null) {
        parts.push(node('p', 'join-text', `You're signed in as ${link.signed_in_as}.`),
          press('Join chat', (button) => run(button, redeem), 'btn btn-primary'), note, press('Not now', leave, 'btn btn-quiet'));
      } else if (link.guest_allowed) {
        const label = node('label', 'join-label', 'Your name');
        const field = Object.assign(node('input', 'ac-input ac-input-lg'), { type: 'text', autocomplete: 'name', maxLength: NAME_MAX * 2 });
        label.append(field);
        let guest = false;
        const form = node('form', 'join-form');
        form.noValidate = true;
        const go = Object.assign(node('button', 'btn btn-primary', 'Continue as guest'), { type: 'submit' });
        form.append(label, note, go);
        form.addEventListener('submit', (event) => {
          event.preventDefault();
          if (go.disabled) return;
          requestTouchVibration(event);
          const name = validName(field.value);
          if (!name) { note.textContent = 'Type a name, up to 40 characters.'; field.focus(); return; }
          void run(go, async () => {
            if (!guest) {
              try { await api('/auth/guest-login', 'POST', { invitation: token, name }); }
              // The only thing the server refuses as wrong in this request is the name.
              catch (error) { throw error.status === 400 ? Object.assign(error, { status: 'name' }) : error; }
              guest = true;
              // The guest's own token for the writes that follow.
              const me = await api('/auth/me');
              window.dispatchEvent(new CustomEvent('v3-csrf-changed', { detail: { token: me.csrf_token || '' } }));
            }
            await redeem();
          }).then(() => { if (guest) field.disabled = true; });
        });
        parts.push(form, node('p', 'join-or', 'or'), press('Sign in', () => signIn(note), 'btn'));
      } else {
        parts.push(node('p', 'join-text', 'Sign in to join this chat.'), note, press('Sign in', () => signIn(note), 'btn btn-primary'));
      }
      card.replaceChildren(...parts);
    }

    /** What only an account may do: a visitor's own session is refused before the link is read. */
    function askSignIn() {
      const note = node('p', 'join-error');
      note.setAttribute('role', 'alert');
      card.replaceChildren(node('p', 'join-text', 'Sign in to join this chat.'), note, press('Sign in', () => signIn(note), 'btn btn-primary'), press('Not now', leave, 'btn btn-quiet'));
    }

    async function read() {
      card.replaceChildren(node('p', 'join-text', 'Opening the invitation…'));
      if (!token) { dead(); return; }
      try {
        const link = await request('/chat-invitations/preview', 'POST', { token });
        if (link.already_in) await redeem();
        else draw(link);
      } catch (error) {
        if (error.status === 404) { dead(); return; }
        if (error.status === 401) { askSignIn(); return; }
        const note = node('p', 'join-error', reason(error));
        note.setAttribute('role', 'alert');
        card.replaceChildren(note, press('Try again', () => { void read().then(onDrawn); }, 'btn btn-primary'), press('Not now', leave, 'btn btn-quiet'));
      }
    }
    void read().then(onDrawn);
  });
}
