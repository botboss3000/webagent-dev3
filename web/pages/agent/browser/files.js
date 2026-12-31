// Files a website offers for download, for the browser's worker (worker.js).

/** What a page may show; anything else a website sends when a page is opened is a file to keep. */
const SHOWN = /^(text\/(html|plain|css|javascript|xml|markdown|csv)|application\/(xhtml\+xml|xml|json|[\w.]+\+json|javascript)|image\/|multipart\/)/i;
const MAX_HANDED = 24e6;

/** A name that is safe on any device: no folders, no control or direction-changing characters. */
export function safeName(name) {
  return name.replace(/[\u0000-\u001f\u202a-\u202e\u2066-\u2069\\/:*?"<>|]+/g, '_').replace(/^\.+/, '').slice(-120) || 'download';
}

/** The file name when this answer to a visit is a file, else ''. */
export function fileName(url, headers) {
  const how = headers.get('content-disposition') || '';
  const type = headers.get('content-type') || '';
  if (!/^\s*attachment/i.test(how) && (!type || SHOWN.test(type))) return '';
  const star = /filename\*\s*=\s*utf-8''([^;]+)/i.exec(how);
  const plain = /filename\s*=\s*(?:"((?:\\.|[^"])*)"|([^;]+))/i.exec(how);
  try {
    if (star) return safeName(decodeURIComponent(star[1].trim()));
    if (plain) return safeName((plain[1] ?? plain[2]).trim());
    return safeName(decodeURIComponent(new URL(url).pathname.split('/').pop()));
  } catch { return 'download'; }
}

// The engine ignores <a download>, also for files a page makes itself, so this small script in
// every page hands those over. It keeps its own copies of what it uses, and removes its way out,
// before the page's scripts run.
export const HAND_OVER = '__keepFile';
export const KEEP_DOWNLOADS = `(() => {
  const give = globalThis.${HAND_OVER}, B = btoa, F = fetch.bind(globalThis), U = URL, S = String.fromCharCode, J = JSON.stringify;
  delete globalThis.${HAND_OVER};
  const take = (a) => {
    let url;
    try { url = new U(a.href, document.baseURI); } catch { return false; }
    if (!a.hasAttribute('download') || !(/^(blob|data):$/.test(url.protocol) || url.origin === location.origin)) return false;
    F(url.href).then(async (r) => {
      if (!r.ok) return;
      const b = new Uint8Array(await r.arrayBuffer());
      if (b.length > ${MAX_HANDED}) return;
      let s = '';
      for (let i = 0; i < b.length; i += 8192) s += S(...b.subarray(i, i + 8192));
      give(J({ name: a.getAttribute('download') || url.pathname.split('/').pop(), data: B(s) }));
    }).catch(() => {});
    return true;
  };
  addEventListener('click', (e) => {
    if (e.defaultPrevented) return;
    const a = e.composedPath().find((n) => n.tagName === 'A' && n.hasAttribute && n.hasAttribute('download'));
    if (a && take(a)) e.preventDefault();
  });
  const press = HTMLElement.prototype.click;
  HTMLElement.prototype.click = function click() { if (this.tagName === 'A' && !this.isConnected && take(this)) return; return press.call(this); };
})()`;

let handed = [];
/** The file a page handed over, or null; at most five in ten seconds. */
export function handOver(text) {
  const now = performance.now();
  handed = handed.filter((at) => now - at < 10_000);
  if (handed.length >= 5 || text.length > MAX_HANDED * 1.4) return null;
  handed.push(now);
  try {
    const { name, data } = JSON.parse(text);
    return { name: safeName(String(name)), bytes: Uint8Array.from(atob(data), (letter) => letter.charCodeAt(0)) };
  } catch { return null; }
}
