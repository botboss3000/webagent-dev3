// Whether the signed-in person administers the app, for the debugging rows of the session menu and
// a message's More menu. Read once per page load; a website widget has no sign-in cookie and never
// an administrator. The server checks every debugging read itself.

let known = false;

/** The answer so far: false until the read lands. */
export const isAdministrator = () => known;

if (typeof location !== 'undefined' && !location.pathname.includes('/embed/')) {
  void fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' })
    .then((response) => (response.ok ? response.json() : null))
    .then((me) => { known = me?.is_admin === true; }).catch(() => {});
}
