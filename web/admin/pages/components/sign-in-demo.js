// The screens that ask a person to sign in or keep them out (shell/sign-in/, the join page, first setup),
// drawn from the app's own files. Each stands in a shadow root and out of reach: the app finds its real
// sign-in screen by ids, which a sample must not answer to, and a press here would sign somebody in or out.
// Nothing is asked of the server.

import { SIGNED_OUT } from '../../../shell/sign-in-again.js';
import { stampedModule } from '../../../shell/version.js';
import { failed, node, whenShown, withChoices } from './sample-tools.js';
import { panelCard } from './chat-panels.js';

const WEB = new URL('../../../', import.meta.url);
const use = (path) => import(stampedModule(new URL(path, WEB).href));
const SIGN_IN = ['shell/sign-in/sign-in.css'];

async function page(path) {
  const response = await fetch(new URL(path, WEB));
  if (!response.ok) throw new Error(`${path} answered ${response.status}`);
  return new DOMParser().parseFromString(await response.text(), 'text/html').body;
}

/** An empty page of its own in `stage`, with the stylesheets `css`; returns its body. */
async function screen(stage, css) {
  const host = node('div', 'g-screen');
  host.inert = true;
  const root = host.attachShadow({ mode: 'open' });
  const body = document.createElement('body');
  const loaded = css.map((path) => new Promise((resolve) => {
    const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href: new URL(path, WEB).href });
    link.onload = link.onerror = resolve;
    root.append(link);
  }));
  // What the app's own page sets for everything on it, and the sample's size in place of the window's.
  root.append(node('style', '', '*{box-sizing:border-box}body{margin:0;height:100%;min-height:0!important}.setup-box{max-width:94%!important}'), body);
  stage.append(host);
  await Promise.all(loaded);
  return body;
}

/** The sign-in screen as sign-in.js leaves it in each state; `over` puts the card in front of a page. */
async function signIn(stage, { form = 'in', notice = false, over = false, approval = false, guest = false, another = false }) {
  const body = await screen(stage, SIGN_IN);
  const overlay = document.createElement(over ? 'dialog' : 'div');
  overlay.id = 'app-restricted-overlay';
  overlay.append(...(await page('shell/sign-in/sign-in.html')).childNodes);
  if (over) {
    overlay.setAttribute('open', '');
    body.append(node('h2', '', 'The page somebody was on'), node('p', '', 'It stays underneath, with everything typed on it.'));
  }
  const $ = (selector) => overlay.querySelector(selector);
  if (notice) {
    $('#signed-out-title').textContent = SIGNED_OUT.title;
    $('#signed-out-text').textContent = SIGNED_OUT.text;
    $('#signed-out-line').hidden = false;
  }
  $('[data-private-access-reveal]').hidden = form !== 'closed';
  $('[data-private-access-form]').hidden = form === 'closed';
  $('.private-access-approval').hidden = !approval;
  $('#guest-login').hidden = !guest;
  $('#another-account').hidden = !another;
  $('#forgot-form').hidden = form !== 'forgot';
  if (form === 'new') {
    for (const id of ['#login-title', '#login-submit']) $(id).textContent = 'Create account';
    $('#register-toggle').textContent = 'Back to sign in';
    $('#register-repeat').hidden = false;
  }
  if (form === 'wrong') {
    $('#login-password-error').textContent = 'Incorrect username or password. Please try again.';
    $('#login-password-error').hidden = false;
  }
  body.append(overlay);
}

/** A panel of email-link.js: `open` puts it on the page, and it moves into the sample at once. */
async function panel(stage, open) {
  const body = await screen(stage, SIGN_IN);
  const parts = await use('shell/sign-in/email-link.js');
  const had = document.activeElement;
  const all = () => [...document.querySelectorAll('[aria-labelledby="email-link-title"]')];
  const before = all();
  open(parts);
  body.append(all().find((one) => !before.includes(one)));
  had?.focus?.({ preventScroll: true });
}

async function invitation(stage, link) {
  const body = await screen(stage, ['pages/join/join.css', 'components/button/button.css', 'components/config-controls/config-controls.css']);
  const { showJoin } = await use('pages/join/join.js');
  const sample = { agent_name: 'Basil & Ember', agent_avatar: { avatar_color: '#B45309' }, inviter_name: 'Ann', whole_history: true, signed_in_as: null, guest_allowed: false, ...link };
  await new Promise((onDrawn) => { void showJoin('sample', { onDrawn, into: body, request: async () => sample }); });
}

const SCREENS = [
  ['signed-out', 'Signed out: covers the app until somebody signs in', [['Over the open app', { over: true, notice: true }], ['For an account of an agent’s own', { over: true, notice: true, another: true }], ['After a reload, in an app without visitors', { notice: true }]], signIn],
  ['restricted', 'Restricted access: the sign-in screen', [
    ['First view', { form: 'closed' }], ['First view, new accounts need approval', { form: 'closed', approval: true }], ['Sign in', {}], ['Sign in or go on as a guest', { guest: true }],
    ['Wrong password', { form: 'wrong' }], ['Forgot password', { form: 'forgot' }], ['Create account', { form: 'new' }],
  ], signIn],
  ['second-step', 'Second sign-in step', [['Code or passkey', ['totp', 'passkey']], ['Code only', ['totp']], ['Passkey only', ['passkey']]],
    (stage, methods) => panel(stage, ({ secondStep }) => { void secondStep('sample', methods); })],
  ['new-password', 'New password, from the link in the mail', [['New password', 'sample'], ['Link no longer valid', '']],
    (stage, token) => panel(stage, ({ reset }) => reset(token, async () => () => []))],
  ['invitation', 'Invitation to a chat', [['Guests may join', { guest_allowed: true }], ['Account needed', {}], ['Signed in', { signed_in_as: 'bo' }]], invitation],
  ['website-connect', 'Connect a website’s chat to an account', [['Connect', null]], async (stage) => {
    const body = await screen(stage, [...SIGN_IN, 'embed/embed-base.css']);
    const { embedConnectCard } = await use('shell/sign-in/sign-in.js');
    const { overlay, detail, connect, says } = embedConnectCard();
    detail.textContent = says('https://shop.example', 'Basil & Ember', 'bo');
    connect.disabled = false;
    body.append(overlay);
  }],
  ['first-setup', 'First setup: the administrator’s account', [['Setup', null]], async (stage) => {
    const body = await screen(stage, ['shared-assets/shared/css/design-system.css', 'setup/setup.css']);
    body.className = 'setup-page';
    body.getRootNode().host.classList.add('is-tall');
    body.append(...(await page('setup/setup.html')).childNodes);
  }],
];

/** One card for each screen, drawn once it is looked at. */
export function signInCards() {
  return SCREENS.map(([id, title, states, draw]) => {
    const host = node('div');
    whenShown(host, () => {
      const show = (stage, { state }) => draw(stage, states[Number(state)][1]);
      const choices = states.length > 1 ? [{ key: 'state', label: 'State', options: states.map(([label], index) => [String(index), label]) }] : [];
      void Promise.resolve(choices.length ? withChoices(host, choices, show) : show(host, { state: 0 })).catch((error) => failed(host, error));
    });
    return panelCard(id, title, host);
  });
}
