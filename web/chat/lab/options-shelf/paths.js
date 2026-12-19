// The lab's address shim, loaded before anything else. The app asks for its files at absolute
// addresses (/web/..., /config/...) and its API at /api/v3/...; served from the app those are
// already right. Served from anywhere else (a static host that keeps the repository's folders
// under a prefix), it rewrites them onto the repository root found from this file's own
// address, and answers the API from the lab's sample data (fixtures.js) without a network call.

export const ROOT = new URL('../../../../', import.meta.url);
const SAME = ROOT.pathname === '/' && ROOT.origin === location.origin;

/** The address `path` has in this copy of the repository. */
export function repo(path) {
  return SAME ? path : new URL(path.replace(/^\//, ''), ROOT).href;
}

const rewrite = (value) => (typeof value === 'string' && /^\/(web|config)\//.test(value) ? repo(value) : value);

let api = async () => null;
/** Sets who answers /api/v3 requests: `answer(path, method, body)` returns the JSON or throws. */
export function answerApi(answer) { api = answer; }

const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const nativeFetch = window.fetch.bind(window);
window.fetch = async (input, init = {}) => {
  const raw = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
  const url = new URL(raw, location.href);
  const local = url.origin === location.origin;
  if (local && url.pathname.startsWith('/api/v3/')) {
    let body;
    try { body = init.body ? JSON.parse(init.body) : undefined; } catch { body = init.body; }
    try {
      const data = await api(url.pathname.slice('/api/v3'.length) + url.search, (init.method || 'GET').toUpperCase(), body);
      return data == null ? json(404, { error: 'Not in the lab' }) : json(200, data);
    } catch (error) {
      return json(error.status || 500, { error: error.message });
    }
  }
  if (local && !SAME && /^\/(web|config)\//.test(url.pathname)) return nativeFetch(repo(url.pathname) + url.search, init);
  return nativeFetch(input, init);
};

// Stylesheets and scripts the app adds by absolute address (session details' skins, the
// markdown libraries) are pointed at this copy as their address is set.
if (!SAME) {
  for (const [Kind, name] of [[HTMLLinkElement, 'href'], [HTMLScriptElement, 'src']]) {
    const property = Object.getOwnPropertyDescriptor(Kind.prototype, name);
    Object.defineProperty(Kind.prototype, name, {
      configurable: true,
      enumerable: property.enumerable,
      get() { return property.get.call(this); },
      set(value) { property.set.call(this, rewrite(value)); },
    });
  }
  const setAttribute = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function setAttributeInLab(name, value) {
    const moved = (this instanceof HTMLLinkElement && name === 'href') || (this instanceof HTMLScriptElement && name === 'src');
    return setAttribute.call(this, name, moved ? rewrite(String(value)) : value);
  };
}
