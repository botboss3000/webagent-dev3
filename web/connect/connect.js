// Opens the connect page (view.js) for the request in this page's address: signs requests with the
// session's token and leaves for the address the server gives.
import { createAccountSignIn } from '../components/account-sign-in/account-sign-in.js';
import { mountConnect } from './view.js';

// The colours the person chose in the app, as the shell stores them.
document.body.classList.toggle('light-mode', localStorage.getItem('v3-theme') === 'light');
let csrf = '';

async function call(path, method = 'GET', body) {
  const response = await fetch('/api/v3' + path, {
    method, credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', ...(csrf ? { 'x-csrf-token': csrf } : {}) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(data.error || `Request failed (${response.status})`), { status: response.status, data });
  return data;
}

mountConnect({
  main: document.querySelector('.connect'),
  query: window.location.search,
  call,
  // A signed-out browser has no request token and needs none to look.
  session: async () => { csrf = (await call('/auth/me').catch(() => ({}))).csrf_token || ''; },
  signInForm: (options) => createAccountSignIn(options).element,
  go: (address) => window.location.assign(address),
});
