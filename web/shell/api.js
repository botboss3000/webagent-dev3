// JSON requests to /api/v3 for pages hosted by the new shell, with the CSRF token every
// write needs. The token is read from /api/v3/auth/me and replaced when a page reports
// a new one (the authenticator setup rotates it). A failed read is not cached, and a write
// refused with 403 rereads the token and is sent once more.

let token = null;

window.addEventListener('v3-csrf-changed', (event) => { token = Promise.resolve(event.detail.token); });

// The CSRF token, read once and kept only when the read returned one.
export async function csrf() {
  if (!token) {
    const read = fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' })
      .then((response) => (response.ok ? response.json() : {}))
      .then((me) => me.csrf_token || '')
      .catch(() => '');
    token = read;
    read.then((value) => { if (!value && token === read) token = null; });
  }
  return token;
}

async function send(path, method, body) {
  const headers = { 'Content-Type': 'application/json' };
  if (method !== 'GET') headers['x-csrf-token'] = await csrf();
  try {
    return await fetch('/api/v3' + path, {
      method, credentials: 'same-origin', cache: 'no-store', headers,
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
  } catch {
    throw Error('The app is unreachable. Check your connection.');
  }
}

/** `api(path, method, body)`: the request helper the moved pages take as `request`. */
export async function api(path, method = 'GET', body) {
  let response = await send(path, method, body);
  // A stale or missing token: read a fresh one and try the write once more.
  if (response.status === 403 && method !== 'GET') {
    token = null;
    response = await send(path, method, body);
  }
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const error = Error(data.error || data.message || 'Request failed (' + response.status + ')');
    error.status = response.status;
    // A refusal the page answers in its own words names itself.
    error.code = data.code;
    // What the page can offer against the refusal, when the server names it (a chat message: add_credit).
    error.action = data.action;
    // The whole answer, such as `reauth`: the server first wants a fresh proof that it is the person.
    error.data = data;
    throw error;
  }
  return data;
}
