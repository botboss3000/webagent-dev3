// JSON requests to /api/v3 for pages hosted by the new shell, with the CSRF token every
// write needs. The token is read from /api/v3/auth/me once and replaced when a page reports
// a new one (the authenticator setup rotates it). A failed read is not kept, so the next write
// asks again; a write the server turns away for its token rereads the token and is sent once more.

let token = null;

// A page that rotates the token reports the new one; an empty report means "read it again".
window.addEventListener('v3-csrf-changed', (event) => {
  const next = event?.detail?.token;
  token = typeof next === 'string' && next ? Promise.resolve(next) : null;
});

// The server's answer when the x-csrf-token header does not match the session (src/api/auth.rs).
// That check runs before any handler, so a write refused this way changed nothing and is safe to resend.
const CSRF_REJECTED = 'Invalid request token';

function csrf({ fresh = false } = {}) {
  if (fresh) token = null;
  if (!token) {
    const pending = fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' })
      .then((response) => (response.ok ? response.json() : {}))
      .then((me) => (typeof me?.csrf_token === 'string' ? me.csrf_token : ''))
      .catch(() => '');
    token = pending;
    // Keep only a token that was actually read: an empty answer is forgotten, so the next write retries.
    pending.then((value) => { if (!value && token === pending) token = null; });
  }
  return token;
}

/** `api(path, method, body)`: the request helper the moved pages take as `request`. */
export async function api(path, method = 'GET', body) {
  const send = async (fresh) => {
    const headers = { 'Content-Type': 'application/json' };
    if (method !== 'GET') headers['x-csrf-token'] = await csrf({ fresh });
    try {
      return await fetch('/api/v3' + path, {
        method, credentials: 'same-origin', cache: 'no-store', headers,
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    } catch {
      throw Error('The app is unreachable. Check your connection.');
    }
  };
  let response = await send(false);
  let data = await response.json().catch(() => ({}));
  if (response.status === 403 && method !== 'GET' && data?.error === CSRF_REJECTED) {
    response = await send(true);
    data = await response.json().catch(() => ({}));
  }
  if (!response.ok) {
    const error = Error(data?.error || data?.message || 'Request failed (' + response.status + ')');
    error.status = response.status;
    throw error;
  }
  return data;
}
