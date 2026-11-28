// JSON requests to /api/v3 for pages hosted by the new shell, with the CSRF token every
// write needs. The token is read from /api/v3/auth/me once and replaced when a page reports
// a new one (the authenticator setup rotates it).

let token = null;

window.addEventListener('v3-csrf-changed', (event) => { token = Promise.resolve(event.detail.token); });

async function csrf() {
  token ??= fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' })
    .then((response) => (response.ok ? response.json() : {}))
    .then((me) => me.csrf_token || '')
    .catch(() => '');
  return token;
}

/** `api(path, method, body)`: the request helper the moved pages take as `request`. */
export async function api(path, method = 'GET', body) {
  const headers = { 'Content-Type': 'application/json' };
  if (method !== 'GET') headers['x-csrf-token'] = await csrf();
  let response;
  try {
    response = await fetch('/api/v3' + path, {
      method, credentials: 'same-origin', cache: 'no-store', headers,
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
  } catch {
    throw Error('The app is unreachable. Check your connection.');
  }
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const error = Error(data.error || data.message || 'Request failed (' + response.status + ')');
    error.status = response.status;
    throw error;
  }
  return data;
}
