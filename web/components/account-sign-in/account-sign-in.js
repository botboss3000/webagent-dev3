// Sign in or create an account: the form in the sidebar's account section for a signed-out visitor,
// on Manage account for a guest, and in the chat for /login and /signup (chat/core/sign-in-panel.js). Styles in account-sign-in.css.

import { api } from '../../shell/api.js';
import { brand } from '../../shared-assets/brand/brand.js';
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { createConfigForm, createConfigList, createTextRow } from '../config-rows/config-rows.js';
import { mountPasskeyLogin } from '../passkey/passkey.js';

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

// Whether this browser is signed in as a guest with any chat, open or archived. No guest account
// (401) means none; a list that cannot be read counts as some, so chats are never left unsaid.
async function hasGuestChats() {
  try {
    const lists = await Promise.all(['active', 'archived'].map((status) => api(`/sessions?status=${status}&limit=1`)));
    return lists.some((list) => list.sessions.length > 0);
  } catch (error) {
    return error.status !== 401;
  }
}

const LEAVE_GUEST_CHATS = {
  title: 'Leave your guest chats?',
  text: 'Your guest chats stay on this guest account and will not open after you sign in.',
  approveLabel: 'Sign in',
};

/** Before a guest goes on at an agent with accounts of its own: whether they leave the chats they have. */
export const leaveGuestChats = async () => !(await hasGuestChats()) || confirmDialog({
  title: LEAVE_GUEST_CHATS.title,
  text: 'This agent has its own accounts. Your guest chats stay on this guest account and will not open after you continue.',
  approveLabel: 'Continue',
});

// "Forgot password?" and its address field, as on the full-page sign-in screen.
function forgotPassword(agent) {
  const wrap = element('div', 'account-sign-in-forgot');
  const toggle = element('button', 'btn', 'Forgot password?');
  toggle.type = 'button';
  toggle.setAttribute('aria-expanded', 'false');
  const form = element('form');
  form.hidden = true;
  const address = element('input', 'ac-input');
  Object.assign(address, { type: 'email', autocomplete: 'email', maxLength: 254, required: true, placeholder: 'Email address of your account' });
  address.setAttribute('aria-label', 'Email address of your account');
  const send = element('button', 'btn', 'Send link');
  send.type = 'submit';
  const status = element('p', 'account-sign-in-status');
  status.setAttribute('role', 'status');
  form.append(address, send, status);
  wrap.append(toggle, form);
  void import('../../shell/sign-in/email-link.js').then(({ mountForgotPassword }) => mountForgotPassword(toggle, form, agent));
  return wrap;
}

/**
 * The sign-in and create-account form in one: `register` opens it on Create account. A finished
 * sign-in reloads the page (or calls `onSignedIn(register)`), and one that would leave guest chats
 * behind asks first. `forgot` adds "Forgot password?"; `onMode(register)` hears a switch. Returns
 * {element, setRegister(on), say(text)}; `say` shows a line under the form. `agent` is the agent whose
 * accounts are meant (none: the app's own), and `elsewhere` {name, guest} who this browser is signed in
 * as with other accounts, which any sign-in here ends. `sample(username)` stands in
 * for the server in a demonstration: nothing is asked or sent.
 */
export function createAccountSignIn({ register: startRegister = false, forgot = false, onMode = null, agent = '', elsewhere = null, sample = null, onSignedIn = () => window.location.reload() } = {}) {
  const box = element('div', 'account-sign-in');
  const list = createConfigList(box, { label: 'Sign in', plain: true });
  let register = false;
  // The shared config form: its one button signs in (or creates the account) with the rows' values.
  const form = createConfigForm(box, { saveLabel: 'Sign in', showDirty: false, showSaved: false, onSave: submit });
  const username = createTextRow(list, { title: 'Username', stacked: true, hover: false, key: 'username', form });
  const password = createTextRow(list, { title: 'Password', stacked: true, hover: false, key: 'password', form });
  // Create account asks for the password twice; both must match before anything is sent.
  const repeat = createTextRow(list, { title: 'Repeat password', stacked: true, hover: false, key: 'repeat_password', form });
  username.control.autocomplete = 'username';
  password.control.type = 'password';
  password.control.autocomplete = 'current-password';
  repeat.control.type = 'password';
  repeat.control.autocomplete = 'new-password';
  repeat.row.hidden = true;
  // Empties a field and its draft value; this also clears the form's last message.
  const clear = (row, key) => { row.setValue(''); form.set(key, ''); };
  form.attach();
  const save = form.element.querySelector('.btn-primary');
  // Enter in any field signs in, as on any sign-in form.
  box.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && event.target.matches('.cfr-row input') && !save.disabled) save.click();
  });
  // While the second password is typed, a difference shows at once and goes when they match.
  // Runs after the form's own input handling, which clears the message.
  const MISMATCH = 'The two passwords do not match.';
  box.addEventListener('input', () => {
    if (!register || !repeat.getValue() || repeat.getValue() === password.getValue()) return;
    const state = form.element.querySelector('.cfr-form-state');
    state.textContent = MISMATCH;
    state.dataset.state = 'error';
  });
  const toggle = element('button', 'btn account-sign-in-toggle', 'Create account');
  toggle.type = 'button';
  // Right before the submit button; the shared form keeps its buttons at the right.
  save.before(toggle);
  // Someone with a passkey signs in without the password (also after being signed out for too
  // many wrong passwords). Hidden where the browser has no passkeys, and
  // everywhere until it is validated (PASSKEY_SIGN_IN_OFFERED in passkey.js).
  const passkey = element('button', 'btn account-sign-in-passkey', 'Sign in with a passkey');
  passkey.type = 'button';
  passkey.hidden = true;
  const said = element('p', 'account-sign-in-status');
  said.setAttribute('role', 'status');
  box.append(passkey, said);
  const reset = forgot ? forgotPassword(agent) : null;
  if (reset) box.append(reset);
  // No username field: the sidebar field is not marked for passkey autofill, so a background
  // request would bring nothing, use the passkey allowance all visitors share on every page view,
  // and block the passkey second step in Chrome and Edge. A challenge is asked only on a press.
  if (!sample) mountPasskeyLogin(passkey, said, null, () => onSignedIn(false), agent);
  function setRegister(on) {
    if (register === on) return;
    register = on;
    list.setAttribute('aria-label', register ? 'Create account' : 'Sign in');
    save.textContent = register ? 'Create account' : 'Sign in';
    toggle.textContent = register ? 'Log in' : 'Create account';
    repeat.row.hidden = !register;
    clear(repeat, 'repeat_password');
    password.control.autocomplete = register ? 'new-password' : 'current-password';
    if (reset) reset.hidden = register;
    onMode?.(register);
  }
  toggle.addEventListener('click', () => setRegister(!register));
  setRegister(startRegister);
  // A sign-in leaves this browser's guest chats on the guest account, so with any there it asks
  // first (password or passkey button alike). Creating an account keeps the chats and never asks,
  // except with other accounts than the ones this browser is signed in to.
  let approved = false;
  let asking = false;
  box.addEventListener('click', async (event) => {
    // The passkey button signs in also while the form shows Create account, so it asks there too.
    const button = event.target.closest('.account-sign-in-passkey')
      || ((!register || elsewhere) && event.target.closest('.cfr-form-bar .btn-primary'));
    if (approved || sample || !button) return;
    event.preventDefault();
    event.stopPropagation();
    if (asking) return;
    asking = true;
    const account = elsewhere && !elsewhere.guest;
    const chats = account || await hasGuestChats();
    const question = account
      ? { title: 'Sign out first?', text: `This signs you out of ${brand.name} as ${elsewhere.name}.`, approveLabel: register ? 'Create account' : 'Sign in' }
      : { ...LEAVE_GUEST_CHATS, ...(register && { approveLabel: 'Create account' }) };
    const proceed = !chats || (await confirmDialog({ ...question, from: button }));
    asking = false;
    if (!proceed) return;
    approved = true;
    button.click();
    // Asked once per page; with no chats yet, a later press looks again.
    approved = chats;
  }, true);

  async function submit(values) {
    {
      if (register && values.password !== values.repeat_password) throw Error(MISMATCH);
      if (sample) return void sample(String(values.username || '').trim());
      const body = { username: String(values.username || '').trim(), password: values.password || '', ...(agent && { agent }) };
      const response = await fetch(`/api/v3/auth/${register ? 'register' : 'login'}`, {
        method: 'POST', credentials: 'same-origin', cache: 'no-store',
        headers: { 'Content-Type': 'application/json', 'x-csrf-token': '' },
        body: JSON.stringify(body),
      });
      const result = await response.json().catch(() => ({}));
      if (!response.ok) {
        throw Error(!register && response.status === 401 ? 'Incorrect username or password. Please try again.'
          : result.error || result.message || `Request failed (${response.status})`);
      }
      if (result.second_factor) {
        const { secondStep } = await import('../../shell/sign-in/email-link.js');
        // An error keeps the button ready, so Back from the second step can be tried again.
        if (!(await secondStep(result.step, result.methods))) throw Error('Sign-in was not finished. Please try again.');
        onSignedIn(register);
        return;
      }
      if (result.pending_approval) {
        clear(password, 'password');
        clear(repeat, 'repeat_password');
        throw Error('Account created and waiting for administrator approval.');
      }
      onSignedIn(register);
    }
  }
  return { element: box, setRegister, say: (text) => { said.textContent = text; } };
}
