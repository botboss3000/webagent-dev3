// The way out of the browser (worker.js): a web page may not read other websites, so every request
// and live connection goes through the app's server (docs/browser-page.md), which passes the bytes
// on unread. Unpacking, cookies and redirects are done here and in the engine.

const HOP = '/api/v3/browser/page/hop';
const SIGN_IN = '/api/v3/browser/page/sign-in';
const SOCKET = '/api/v3/browser/page/socket';
/** Where the chat on a website connects: its ticket alone admits it, since it has no cookie. */
const LIVE = '/api/v3/browser/page/live';
/** Requests at once; the server takes 48 from one person, so this leaves room for a second window. */
const AT_ONCE = 24;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** The packings this browser can undo; websites are offered no others. */
const ENCODINGS = [['gzip', 'gzip'], ['deflate', 'deflate'], ['br', 'brotli']].filter(([, format]) => {
  try { new DecompressionStream(format); return true; } catch { return false; }
}).map(([name]) => name).join(', ');

export const hostOf = (url) => { try { return new URL(url).host; } catch { return ''; } };
const bare = (url) => url.split('#')[0];
/** Remembers the newest 200 entries only. */
const note = (map, key, value) => {
  map.delete(key);
  map.set(key, value);
  if (map.size > 200) map.delete(map.keys().next().value);
};

async function unpack(data, name) {
  const formats = name === 'deflate' ? ['deflate', 'deflate-raw'] : [name === 'br' ? 'brotli' : name.replace('x-', '')];
  let problem;
  for (const format of formats) {
    try {
      const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream(format));
      return new Uint8Array(await new Response(stream).arrayBuffer());
    } catch (error) { problem = error; }
  }
  throw problem;
}

/**
 * The network of one browser. `agent` names whose page this is; `onVisit(url, headers, bytes, type)`
 * sees each page a website answers and returns true when it kept it as a file instead; `onRefused()`
 * hears that the app itself no longer lets this person browse here; `log(text)` keeps a line.
 * `mayVisit(url, from)` resolves null for a visit that must not be sent, else { frame }: whether it is for
 * a part of a page; `from` is the address that redirected to it. `chats()` lists the chats whose sites
 * count, for the server's own check, and `onNotAllowed()` hears that it refused a visit. `onAsk(url)` hears every
 * address before it is asked for. In the chat on a
 * website `signIn` is { token, renew(used) }: that chat's sign-in, sent as a header and never in an address,
 * and how to get the next one ('' for none). Without it the app's cookie and CSRF token are used.
 */
export function createRelay({ agent, onVisit, onRefused, log, mayVisit = async () => ({ frame: false }), chats = () => [], onNotAllowed = () => {}, onAsk = () => {}, signIn = null }) {
  let token = signIn?.token ?? '';
  let reading = null;
  let quietUntil = 0;
  /** What came back for each visited address: { method, status, problem }. */
  const visits = new Map();
  /** Which visited address redirected to an address that is not asked for yet. */
  const redirects = new Map();
  /** The browser name last sent to each website; its live connections use the same. */
  const names = new Map();
  let lastName = '';
  let going = 0;
  /** Requests waiting for their turn. */
  const line = [];

  /** Waits for a free place. The opening of a page goes before the files of others. */
  async function turn(first, signal) {
    if (going < AT_ONCE) { going++; return; }
    await new Promise((done, fail) => {
      if (first) line.unshift(done); else line.push(done);
      signal?.addEventListener('abort', () => {
        const place = line.indexOf(done);
        if (place < 0) return;
        line.splice(place, 1);
        fail(signal.reason);
      }, { once: true });
    });
  }
  const leave = () => { const next = line.shift(); if (next) next(); else going--; };

  const readNew = () => (signIn ? signIn.renew(token)
    : fetch('/api/v3/auth/me', { cache: 'no-store' }).then((answer) => (answer.ok ? answer.json() : {})).then((me) => me.csrf_token));
  const signed = () => (signIn ? { authorization: 'Bearer ' + token } : { 'x-csrf-token': token });
  const refused = ({ status }) => status === 401 || status === 403;

  /** Reads the sign-in's CSRF token, or the next sign-in; not again for 10 seconds after a read that found nothing new. */
  function readToken() {
    if (!reading && performance.now() < quietUntil) return Promise.resolve();
    reading ??= readNew()
      .catch(() => '')
      .then((next) => {
        if (!next || next === token) quietUntil = performance.now() + 10_000;
        token = next || token;
        reading = null;
      });
    return reading;
  }

  /** One request to the app. A token changed elsewhere is read again and the request sent once more. */
  async function send(path, type, body, signal, onNo = onRefused) {
    const attempt = () => fetch(path, {
      method: 'POST', body, signal, cache: 'no-store', credentials: signIn ? 'omit' : 'same-origin',
      headers: { 'content-type': type, 'x-browser-agent': agent, ...signed() },
    });
    if (!token) await readToken();
    const used = token;
    let answer = await attempt();
    if (refused(answer)) {
      // A website's sign-in that may not do this is not renewed for it.
      if (token === used && !(signIn && answer.status === 403)) await readToken();
      if (token && token !== used) answer = await attempt();
      if (refused(answer)) onNo();
    }
    return answer;
  }

  /** The engine's `fetch`. */
  async function relayFetch(input, init = {}) {
    const url = typeof input === 'string' ? input : input.url ?? String(input);
    const method = init.method || 'GET';
    const listed = init.headers instanceof Headers || Array.isArray(init.headers);
    const headers = listed ? [...init.headers] : Object.entries(init.headers ?? {});
    const header = (name) => headers.find(([key]) => key.toLowerCase() === name)?.[1];
    const body = init.body == null ? new Uint8Array() : new Uint8Array(await new Response(init.body).arrayBuffer());
    // The engine marks the opening of a page, unlike the page's own files, with this header.
    const visit = header('upgrade-insecure-requests') !== undefined;
    lastName = header('user-agent') ?? lastName;
    if (visit) note(names, hostOf(url), lastName);
    const fail = (problem) => {
      if (visit) note(visits, bare(url), { method, status: 0, problem });
      throw new TypeError(problem);
    };
    init.signal?.throwIfAborted();
    // The server holds a visitor's every request to the lists, those of these chats too.
    let more = { chats: chats() };
    if (visit) {
      const from = redirects.get(bare(url));
      redirects.delete(bare(url));
      // "No content" leaves the page that is showing.
      const may = await mayVisit(url, from);
      if (!may) return new Response(null, { status: 204 });
      more.frame = may.frame;
    }
    onAsk(url);
    const about = encoder.encode(JSON.stringify({ method, url, headers, encodings: ENCODINGS, ...more }));
    const packet = new Uint8Array(4 + about.length + body.length);
    new DataView(packet.buffer).setUint32(0, about.length);
    packet.set(about, 4);
    packet.set(body, 4 + about.length);
    await turn(visit, init.signal);
    let answer;
    let bytes;
    try {
      answer = await send(HOP, 'application/octet-stream', packet, init.signal);
      bytes = new Uint8Array(await answer.arrayBuffer());
    } finally { leave(); }
    if (!answer.ok) fail(answer.status === 429 ? 'limit' : 'refused');
    const start = 4 + new DataView(bytes.buffer).getUint32(0);
    const meta = JSON.parse(decoder.decode(bytes.subarray(4, start)));
    if (visit && meta.error === 'not_allowed') onNotAllowed();
    if (meta.error) fail(meta.error);
    let data = bytes.subarray(start);
    const packed = meta.headers.filter(([name]) => name === 'content-encoding').map(([, value]) => value.trim().toLowerCase()).join(',');
    const list = new Headers();
    for (const [name, value] of meta.headers) {
      if (name === 'content-encoding') continue;
      try { list.append(name, value); } catch { /* a malformed header is skipped */ }
    }
    if (data.length) {
      for (const name of packed.split(',').map((part) => part.trim()).reverse()) {
        if (name && name !== 'identity') data = await unpack(data, name);
      }
    }
    if (visit) {
      note(visits, bare(url), { method, status: meta.status, problem: '' });
      const to = meta.status >= 300 && meta.status < 400 && list.get('location');
      if (to) try { note(redirects, bare(new URL(to, url).href), url); } catch { /* not an address */ }
      // Kept as a file: "no content" leaves the page that is showing.
      if (meta.status < 300 && data.length && onVisit(url, list, data)) return new Response(null, { status: 204 });
    }
    const empty = [101, 204, 205, 304].includes(meta.status) || !data.length;
    const response = new Response(empty ? null : data, { status: meta.status });
    // A Response hides Set-Cookie from scripts, but the engine keeps the cookies, so it gets the plain list.
    Object.defineProperty(response, 'headers', { value: list });
    Object.defineProperty(response, 'url', { value: url });
    return response;
  }

  /**
   * A website's live connection. The app is told where to in an ordinary request, answers with a
   * ticket for one use, and then only passes bytes. Opened straight from here instead, a website
   * could reach the person's own network.
   */
  class RelaySocket extends EventTarget {
    #real;
    #state = 0;
    #type = 'arraybuffer';
    #ended = false;

    constructor(url, { protocols, origin, cookie }) {
      super();
      this.#open(url, protocols, origin, cookie).catch((error) => {
        log('Live connection: ' + error.message);
        this.#over(false, 1006, '');
      });
    }

    async #open(url, protocols, origin, cookie) {
      const name = names.get(hostOf(origin)) || lastName;
      onAsk(url);
      const answer = await send(SOCKET, 'application/json', JSON.stringify({ url, origin, cookie: cookie ?? '', agent: name, chats: chats() }));
      if (!answer.ok) throw new Error('refused (' + answer.status + ')');
      const { ticket } = await answer.json();
      if (this.#ended) return;
      const at = new URL((signIn ? LIVE : SOCKET) + '?ticket=' + ticket, self.location.href);
      at.protocol = at.protocol.replace('http', 'ws');
      const real = new WebSocket(at, [...protocols]);
      this.#real = real;
      real.binaryType = this.#type;
      real.onopen = () => { this.#state = 1; this.dispatchEvent(new Event('open')); };
      real.onmessage = ({ data }) => this.dispatchEvent(new MessageEvent('message', { data }));
      real.onerror = () => { if (this.#state) this.dispatchEvent(new Event('error')); };
      real.onclose = (event) => this.#over(event.wasClean, event.code, event.reason);
    }

    #over(wasClean, code, reason) {
      if (this.#ended) return;
      this.#ended = true;
      if (!this.#state) this.dispatchEvent(new Event('error'));
      this.#state = 3;
      this.dispatchEvent(new CloseEvent('close', { wasClean, code, reason }));
    }

    get readyState() { return this.#state; }
    get protocol() { return this.#real?.protocol ?? ''; }
    get extensions() { return this.#real?.extensions ?? ''; }
    get binaryType() { return this.#type; }
    set binaryType(type) { this.#type = type; if (this.#real) this.#real.binaryType = type; }
    send(data) { this.#real.send(data); }

    close(code, reason) {
      if (this.#ended || this.#state === 2) return;
      if (!this.#state) { this.#real?.close(); this.#over(false, 1006, ''); return; }
      this.#state = 2;
      if (code === undefined || code === 1000 || (code >= 3000 && code < 5000)) this.#real.close(code, reason);
      else this.#real.close();
    }
  }

  return {
    fetch: relayFetch,
    webSocket: (url, handshake) => new RelaySocket(url, handshake),
    visited: (url) => visits.get(bare(url)),
    /** One request about a sign-in to save (signin-watch.js): { status, body }. */
    async signIn(what) {
      const answer = await send(SIGN_IN, 'application/json', JSON.stringify({ ...what, chats: chats() }), undefined, () => {});
      return { status: answer.status, body: await answer.json().catch(() => null) };
    },
  };
}
