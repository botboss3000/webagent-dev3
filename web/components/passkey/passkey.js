'use strict';
// Passkeys in the browser: turn the server's options (base64url text) into what
// navigator.credentials needs, and the browser's answer back into JSON for the server. Used by
// the sign-in page in the old shell (button and username autofill), the second sign-in step and the
// Account page. Passkeys need a secure page on a domain name; where the browser has no
// WebAuthn (some app shells, plain HTTP) every passkey control stays hidden and codes remain.

// Signing in with a passkey is not validated yet, so no sign-in form offers it and
// Manage account adds no new passkeys (docs/roadmap/passkey-sign-in.md). True offers both again,
// with the username autofill.
export const PASSKEY_SIGN_IN_OFFERED = false;

export function passkeysSupported() {
  return typeof window.PublicKeyCredential === 'function' && !!navigator.credentials && window.isSecureContext;
}

const toBytes = text => {
  const base = text.replace(/-/g, '+').replace(/_/g, '/');
  const raw = atob(base + '='.repeat((4 - base.length % 4) % 4));
  return Uint8Array.from(raw, c => c.charCodeAt(0));
};
const toText = buffer => btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');

async function post(path, body, csrf) {
  const response = await fetch('/api/v3' + path, {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json', ...(csrf ? {'x-csrf-token': csrf} : {})}, body: JSON.stringify(body || {})});
  const data = await response.json().catch(() => ({}));
  if (!response.ok) { const error = Error(data.error || data.message || 'Request failed (' + response.status + ')'); error.status = response.status; throw error; }
  return data;
}

// Ask the browser for an assertion with request `options` from the server; returns the JSON
// the server checks, or null when the person cancelled or the request was aborted.
export async function assertion(options, {mediation, signal} = {}) {
  const publicKey = {...options.publicKey, challenge: toBytes(options.publicKey.challenge), allowCredentials: (options.publicKey.allowCredentials || []).map(c => ({...c, id: toBytes(c.id)}))};
  let credential;
  try { credential = await navigator.credentials.get({publicKey, ...(mediation ? {mediation} : {}), ...(signal ? {signal} : {})}); }
  catch (error) { if (error?.name === 'NotAllowedError' || error?.name === 'AbortError') return null; throw error; }
  if (!credential) return null;
  const r = credential.response;
  return {id: credential.id, rawId: toText(credential.rawId), type: credential.type, response: {clientDataJSON: toText(r.clientDataJSON), authenticatorData: toText(r.authenticatorData), signature: toText(r.signature), userHandle: r.userHandle ? toText(r.userHandle) : null}};
}

// Make a new passkey with creation `options`; returns the JSON the server stores, or null
// when the person cancelled.
export async function creation(options) {
  const o = options.publicKey;
  const publicKey = {...o, challenge: toBytes(o.challenge), user: {...o.user, id: toBytes(o.user.id)}, excludeCredentials: (o.excludeCredentials || []).map(c => ({...c, id: toBytes(c.id)}))};
  let credential;
  try { credential = await navigator.credentials.create({publicKey}); }
  catch (error) { if (error?.name === 'NotAllowedError' || error?.name === 'AbortError') return null; if (error?.name === 'InvalidStateError') throw Error('This passkey is already added.'); throw error; }
  if (!credential) return null;
  const r = credential.response;
  return {id: credential.id, rawId: toText(credential.rawId), type: credential.type, response: {clientDataJSON: toText(r.clientDataJSON), attestationObject: toText(r.attestationObject), transports: typeof r.getTransports === 'function' ? r.getTransports() : []}};
}

// The signed-out sign-in: the "Sign in with a passkey" button, and passkeys offered in the
// username field's autofill where the browser supports it. `agent`: whose accounts are meant. The autofill request starts only
// while the username field is on screen. `onSignedIn` gets the server's answer (the cookie is
// already set).
// The open autofill request, if any. A browser allows one passkey request per page (Chrome and
// Edge refuse a second with "A request is already pending"), so the second step ends it first.
let quiet = null;

export function mountPasskeyLogin(button, status, field, onSignedIn, agent = '') {
  if (!PASSKEY_SIGN_IN_OFFERED || !button || !passkeysSupported()) return;
  button.hidden = false;
  const say = text => { if (status) { status.classList.toggle('is-error', !!text); status.textContent = text; } };
  const at = agent ? {agent} : {};
  const finish = async credential => onSignedIn(await post('/auth/passkeys/login/finish', {credential, ...at}));
  const shown = () => !!field && field.getClientRects().length > 0;
  // Autofill: a quiet request that waits until the person picks a passkey in the username list.
  const listen = async () => {
    if (quiet || !shown() || !(await window.PublicKeyCredential.isConditionalMediationAvailable?.().catch(() => false))) return;
    const controller = new AbortController();
    quiet = controller;
    try {
      const options = await post('/auth/passkeys/login/options', at);
      const credential = await assertion(options, {mediation: 'conditional', signal: controller.signal});
      if (credential && !controller.signal.aborted) await finish(credential);
    } catch (error) { if (!controller.signal.aborted) say(error.status === 401 ? 'That passkey did not sign you in. Try again.' : error.message); }
    finally { if (quiet === controller) quiet = null; }
  };
  if (field && 'IntersectionObserver' in window) new IntersectionObserver(entries => { if (entries.some(entry => entry.isIntersecting)) void listen(); }).observe(field);
  button.onclick = async () => {
    quiet?.abort();
    quiet = null;
    button.disabled = true;
    say('');
    try {
      const options = await post('/auth/passkeys/login/options', at);
      const credential = await assertion(options);
      if (credential) await finish(credential);
    } catch (error) { say(error.status === 401 ? 'That passkey did not sign you in. Try again.' : error.message); }
    finally { button.disabled = false; void listen(); }
  };
}

// A passkey as the second step after a password: options bound to the step token, then the
// answer. Resolves to the sign-in answer, or null when the person cancelled.
export async function passkeyStep(step) {
  quiet?.abort();
  quiet = null;
  const options = await post('/auth/login/second-factor/passkey-options', {step});
  const credential = await assertion(options);
  if (!credential) return null;
  return post('/auth/login/second-factor', {step, assertion: credential});
}

// A fresh proof for this sign-in with a passkey (signed in; `request` is the app's API call).
export async function passkeyReauth(request) {
  const options = await request('/auth/reauth/passkey-options', 'POST', {});
  const credential = await assertion(options);
  if (!credential) throw Error('Cancelled.');
  return request('/auth/reauth', 'POST', {assertion: credential});
}

// Add a passkey (after a fresh proof): creation options, the browser, then the server.
export async function addPasskey(request, label) {
  const options = await request('/auth/passkeys/register/options', 'POST', {});
  const credential = await creation(options);
  if (!credential) throw Error('Cancelled.');
  return request('/auth/passkeys/register/finish', 'POST', {credential, label});
}
