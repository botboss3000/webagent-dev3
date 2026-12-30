// Rich parts of agent Markdown: LaTeX maths ($…$, $$…$$, \(…\), \[…\]), and a Copy button and syntax
// colours on each code block. The Markdown is parsed with its own
// marked instance (the shared window.marked stays untouched); the libraries load from web/vendor/
// (the page CSP allows only this origin's scripts) the first time a reply needs each one, and until
// then, or when one fails, the reader sees the source text.
import { copyWithLabel } from '../gutter/actions/basic.js';
import { iconButton } from '../gutter/controls.js';
import { icon } from '../../components/icon/icon.js';

const VENDOR = '/web/vendor/';
const loads = new Map();

/** Loads a script or stylesheet once; resolves true when it arrived. */
function load(url) {
  if (!loads.has(url)) {
    loads.set(url, new Promise((resolve) => {
      const node = url.endsWith('.css')
        ? Object.assign(document.createElement('link'), { rel: 'stylesheet', href: url })
        : Object.assign(document.createElement('script'), { src: url });
      node.onload = () => resolve(true);
      node.onerror = () => resolve(false);
      document.head.append(node);
    }));
  }
  return loads.get(url);
}

const escape = (text) => String(text).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// Inline $…$ needs text hard against both dollars and no digit after the closing one, so prices
// ("$5 and $10", "$5-$10") stay text.
const INLINE = [/^\\\(([\s\S]+?)\\\)/, /^\$\$([^$\n]+?)\$\$/, /^\$(?![\s$])((?:\\.|[^\\$\n])+?)(?<!\s)\$(?!\d)/];
const BLOCK = /^(?:\$\$([\s\S]+?)\$\$|\\\[([\s\S]+?)\\\])[ \t]*(?:\n|$)/;
const math = (tex, display) => `<${display ? 'div' : 'span'} class="md-math${display ? ' md-math-block' : ''}" data-tex="${escape(tex)}"${display ? ' data-display="true"' : ''}>${escape(display ? `$$${tex}$$` : `$${tex}$`)}</${display ? 'div' : 'span'}>`;
const EXTENSIONS = [
  {
    name: 'mathBlock', level: 'block',
    start: (src) => { const at = src.search(/\$\$|\\\[/); return at < 0 ? undefined : at; },
    tokenizer(src) { const m = BLOCK.exec(src); if (m) return { type: 'mathBlock', raw: m[0], tex: (m[1] ?? m[2]).trim() }; },
    renderer: (token) => `${math(token.tex, true)}\n`,
  },
  {
    name: 'mathInline', level: 'inline',
    start: (src) => { const at = src.search(/\$|\\\(/); return at < 0 ? undefined : at; },
    tokenizer(src) {
      for (const pattern of INLINE) {
        const m = pattern.exec(src);
        if (m) return { type: 'mathInline', raw: m[0], tex: m[1].trim(), display: m[0].startsWith('$$') };
      }
    },
    renderer: (token) => math(token.tex, token.display),
  },
];

let parser = null;
/** Agent Markdown to HTML (not yet sanitized), with the maths extensions when marked has instances. */
export function parseMarkdown(text) {
  const options = { gfm: true, breaks: true };
  if (!parser && window.marked?.Marked) parser = new window.marked.Marked(options, { extensions: EXTENSIONS });
  return parser ? parser.parse(String(text)) : window.marked.parse(String(text), options);
}

/** Adds the rich parts to a bubble just filled with sanitized Markdown. Safe to call again after a refill.
    Maths typesetting is skipped for user bubbles, which are parsed without the maths extensions. */
export function enrichMarkdown(bubble, { math = true } = {}) {
  for (const pre of bubble.querySelectorAll('pre')) {
    if (pre.parentElement?.classList.contains('md-code-block')) continue;
    const code = pre.querySelector('code');
    const language = /(?:^|\s)language-([\w+#.-]+)/.exec(code?.className || '')?.[1]?.toLowerCase() || '';
    const wrap = document.createElement('div');
    wrap.className = 'md-code-block';
    pre.replaceWith(wrap);
    wrap.append(pre, iconButton('Copy code', 'copy', (button) => copyWithLabel(button, pre.textContent)));
    if (language && code) void highlight(bubble, code, language);
  }
  fitTables(bubble);
  if (!math) return;
  const maths = [...bubble.querySelectorAll('.md-math[data-tex]')];
  if (maths.length) void typeset(bubble, maths);
}

/* Tables: each sits in its own sideways scroller and takes the width its content asks for, so
   columns are never squeezed to fit the bubble. Each cell's content sits in a box capped at a
   share of the chat panel's width (.md-cell in messages.css), so a short cell stays on one line
   and a long one wraps at that width instead of running out in one line. The scroller's edges
   fade while there is more to scroll toward them. Safe to call again after a refill.

   Pinning: a table that scrolls shows a pin on its first heading cell. Pinned, that column stays
   in place while the rest scrolls under it, and the next heading cell gains a pin to hold it too,
   and so on, as long as the held columns together take no more than half the scroller's width
   (PIN_SHARE), so a phone may hold one or two and a wide panel more. Pressing a held column's
   pin lets it and every column after it go. The number held is the default for tables shown
   after it; where a narrower panel can hold fewer, it holds as many as fit until it widens. */
const PIN_KEY = 'webagent.chat.table-pin';
const PIN_SHARE = 0.5;
const pinDefault = () => {
  try { return Math.max(0, parseInt(localStorage.getItem(PIN_KEY) || '0', 10) || 0); } catch { return 0; }
};
const pinning = new WeakMap();

/** Wraps each table in its rounded frame and sideways scroller, with capped cells and pinned columns. */
export function fitTables(root) {
  for (const table of root.querySelectorAll('table')) {
    if (table.parentElement?.classList.contains('md-table')) continue;
    // The frame draws the rounded outer edge; the scroller inside it holds the table sideways.
    const frame = document.createElement('div');
    frame.className = 'md-table-frame';
    const wrap = document.createElement('div');
    wrap.className = 'md-table';
    // The scroller takes focus so a keyboard can scroll it with the arrow keys.
    wrap.tabIndex = 0;
    wrap.setAttribute('role', 'region');
    wrap.setAttribute('aria-label', 'Table');
    table.replaceWith(frame);
    frame.append(wrap);
    wrap.append(table);
    for (const cell of table.querySelectorAll('th, td')) {
      const box = document.createElement('div');
      box.className = 'md-cell';
      box.append(...cell.childNodes);
      cell.append(box);
    }
    addPins(wrap, table);
    wrap.addEventListener('scroll', () => edges(wrap), { passive: true });
    tableSizes?.observe(wrap);
    edges(wrap);
  }
}

/** A sample Markdown table, drawn by the chat's own table renderer, for the Components page. */
export function create() {
  const bubble = document.createElement('div');
  bubble.className = 'bubble bubble-agent bubble-md';
  const table = document.createElement('table');
  const head = table.createTHead().insertRow();
  for (const text of ['Element', 'Shows']) {
    const cell = document.createElement('th');
    cell.textContent = text;
    head.append(cell);
  }
  const body = table.createTBody();
  for (const [element, shows] of [['Bubble', 'A message'], ['Table', 'Rows of data in an agent reply']]) {
    const row = body.insertRow();
    for (const text of [element, shows]) {
      const cell = row.insertCell();
      cell.textContent = text;
    }
  }
  bubble.append(table);
  fitTables(bubble);
  return bubble;
}

function addPins(wrap, table) {
  const heads = [...(table.tHead?.rows[0]?.cells || [])];
  if (heads.length < 2) return;
  const state = { table, heads, wanted: pinDefault(), held: -1, buttons: [] };
  // Every heading cell but the last can take a pin: the last column has nothing to scroll under it.
  heads.slice(0, -1).forEach((head, index) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'md-pin';
    button.innerHTML = icon('pin', 14);
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      // A held column's pin lets it and the columns after it go; the next one's pin holds it too.
      state.wanted = index < state.held ? index : index + 1;
      try { localStorage.setItem(PIN_KEY, String(state.wanted)); } catch { /* The choice holds for this table only. */ }
      layoutPins(wrap);
    });
    const box = head.querySelector('.md-cell');
    box.classList.add('md-cell-head');
    box.append(button);
    state.buttons.push(button);
  });
  pinning.set(wrap, state);
}

/* Holds the wanted number of columns, or as many as fit in PIN_SHARE of the scroller, and shows
   the pins that apply: each held column's (to let go) and the next column's (to hold it too). */
function layoutPins(wrap) {
  const state = pinning.get(wrap);
  if (!state) return;
  const widths = state.heads.map((head) => head.offsetWidth);
  const room = wrap.clientWidth * PIN_SHARE;
  let fits = 0;
  for (let sum = 0; fits < widths.length - 1 && sum + widths[fits] <= room; fits += 1) sum += widths[fits];
  const scrolls = wrap.scrollWidth - wrap.clientWidth > 1;
  const held = scrolls ? Math.min(state.wanted, fits) : 0;
  // Positions follow the held count and the column widths (fonts and panel size can change them).
  const key = `${held}:${widths.join(',')}`;
  if (key !== state.key) {
    state.key = key;
    state.held = held;
    wrap.classList.toggle('is-pinned', held > 0);
    let at = 0;
    for (let column = 0; column < widths.length; column += 1) {
      const pinned = column < held;
      for (const row of state.table.rows) {
        const cell = row.cells[column];
        if (!cell) continue;
        cell.classList.toggle('md-pinned', pinned);
        cell.classList.toggle('md-pinned-last', pinned && column === held - 1);
        cell.style.insetInlineStart = pinned ? `${at}px` : '';
      }
      at += widths[column];
    }
    if (held > 0) { paintPinned(wrap); watchTheme(); } else clearPinBackdrop(wrap);
  }
  state.buttons.forEach((button, column) => {
    const name = state.heads[column].textContent.trim() || `column ${column + 1}`;
    const pinned = column < held;
    button.hidden = !scrolls || column > held || column >= fits;
    button.setAttribute('aria-pressed', String(pinned));
    button.setAttribute('aria-label', pinned ? `Unpin ${name}` : `Pin ${name}`);
    button.title = pinned ? `Unpin ${name}` : `Pin ${name}`;
  });
}

/* The pinned columns cover the cells that scroll under them, so a strip behind them (inside the
   scroller, held at the start edge like the cells) repaints what is behind the table: every
   ancestor's background colour and picture, from the table outward down to the first opaque
   fill. Each layer takes its ancestor's box, so a picture keeps the size, position and repeat it
   has there. A layer above the transcript's scroller stays on its ancestor's box while the
   transcript scrolls (syncPinBackdrop); a layer inside it scrolls with the table. */
const pinBackdrops = new WeakMap();

function paintPinned(wrap) {
  const state = pinning.get(wrap);
  const table = wrap.querySelector(':scope > table');
  if (!state || !table || state.held <= 0) return;
  let strip = wrap.querySelector(':scope > .md-pin-backdrop');
  if (!strip) {
    strip = document.createElement('div');
    strip.className = 'md-pin-backdrop';
    strip.setAttribute('aria-hidden', 'true');
    wrap.append(strip);
  }
  let scroller = null;
  for (let node = wrap.parentElement; node && node !== document.documentElement; node = node.parentElement) {
    const overflow = getComputedStyle(node).overflowY;
    if (overflow === 'auto' || overflow === 'scroll') { scroller = node; break; }
  }
  const sources = [];
  let base = 'var(--bg-0)';
  // From the table itself (it can carry its own fill), out through the scroller and its ancestors.
  for (let node = table; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    const image = style.backgroundImage !== 'none';
    const color = style.backgroundColor;
    const alpha = color && color !== 'transparent' ? colorAlpha(color) : 0;
    if (!image && alpha === 0) continue;
    // A solid fill hides what is behind it, but its own picture still paints above that fill.
    if (alpha >= 0.99) base = color;
    sources.push({ node, style, stationary: Boolean(scroller && (node === scroller || node.contains(scroller))) });
    if (alpha >= 0.99) break;
  }
  const pinnedWidth = state.heads.slice(0, state.held).reduce((sum, head) => sum + head.offsetWidth, 0);
  strip.style.width = `${pinnedWidth}px`;
  // The transcript zoom scales the table and the strip; CSS sizes and positions use local px.
  const widthRect = strip.getBoundingClientRect();
  const stripWidth = parseFloat(getComputedStyle(strip).width) || pinnedWidth;
  const scale = stripWidth > 0 && widthRect.width > 0 ? widthRect.width / stripWidth : 1;
  const tableHeight = table.getBoundingClientRect().height / scale;
  strip.style.height = `${tableHeight}px`;
  strip.style.marginBlockStart = `${-tableHeight}px`;
  strip.style.backgroundColor = base;
  const stripRect = strip.getBoundingClientRect();
  const signature = [
    Math.round(pinnedWidth * 10), Math.round(tableHeight * 10), scale.toFixed(3),
    ...sources.map(({ node, style, stationary }) => {
      const rect = node.getBoundingClientRect();
      return [stationary ? 1 : 0, Math.round(rect.left * 10), Math.round(rect.top * 10),
        Math.round(rect.width * 10), Math.round(rect.height * 10), style.backgroundColor, style.backgroundImage,
        style.backgroundSize, style.backgroundPosition, style.backgroundRepeat, style.backgroundOrigin,
        style.backgroundClip, style.borderRadius].join(';');
    }),
  ].join('|');
  const cached = pinBackdrops.get(wrap);
  if (cached && cached.signature === signature && strip.querySelector('.md-pin-layer')) {
    syncPinBackdrop(wrap, strip, cached);
    return;
  }
  strip.replaceChildren();
  const stationary = [];
  // Furthest ancestor first, so the nearest one paints on top, as it does behind the table.
  for (const source of [...sources].reverse()) {
    const layer = document.createElement('div');
    layer.className = 'md-pin-layer';
    const to = layer.style;
    const from = source.style;
    to.backgroundImage = from.backgroundImage;
    to.backgroundSize = from.backgroundSize;
    to.backgroundPosition = from.backgroundPosition;
    to.backgroundRepeat = from.backgroundRepeat;
    to.backgroundOrigin = from.backgroundOrigin;
    to.backgroundClip = from.backgroundClip;
    to.backgroundColor = from.backgroundColor;
    to.borderRadius = from.borderRadius;
    const rect = source.node.getBoundingClientRect();
    to.left = `${(rect.left - stripRect.left) / scale}px`;
    to.top = `${(rect.top - stripRect.top) / scale}px`;
    to.width = `${rect.width / scale}px`;
    to.height = `${rect.height / scale}px`;
    if (source.stationary) stationary.push({ layer, node: source.node });
    strip.append(layer);
  }
  pinBackdrops.set(wrap, { signature, stationary, scale });
}

/* Keeps the strip's layers whose ancestor stays put while the transcript scrolls on that box. */
function syncPinBackdrop(wrap, strip, data) {
  if (!data.stationary.length) return;
  const stripRect = strip.getBoundingClientRect();
  for (const { layer, node } of data.stationary) {
    layer.style.top = `${(node.getBoundingClientRect().top - stripRect.top) / data.scale}px`;
  }
}

function syncPinLayers() {
  for (const wrap of document.querySelectorAll('.md-table.is-pinned')) {
    const strip = wrap.querySelector(':scope > .md-pin-backdrop');
    const data = pinBackdrops.get(wrap);
    if (strip && data) syncPinBackdrop(wrap, strip, data);
  }
}

function clearPinBackdrop(wrap) {
  wrap.querySelector(':scope > .md-pin-backdrop')?.remove();
  pinBackdrops.delete(wrap);
}

/* A computed colour's alpha (rgb(), rgba(), oklab(), color() and the like), 1 when it has none. */
function colorAlpha(color) {
  const inner = /\(([^)]*)\)/.exec(color)?.[1] || '';
  const part = inner.includes('/') ? inner.split('/')[1] : inner.split(',')[3];
  if (part === undefined) return 1;
  const value = part.trim();
  return value.endsWith('%') ? parseFloat(value) / 100 : parseFloat(value);
}

/* A theme switch (a class or style on the page's root or body, or the system's scheme) repaints
   the pinned columns, which sample their colours once. */
let themeWatch = null;
function watchTheme() {
  if (themeWatch || typeof MutationObserver !== 'function') return;
  // A frame later, so the app's own theme code has set its colours first.
  const repaint = () => requestAnimationFrame(() => { for (const wrap of document.querySelectorAll('.md-table.is-pinned')) paintPinned(wrap); });
  themeWatch = new MutationObserver(repaint);
  for (const node of [document.documentElement, document.body]) {
    if (node) themeWatch.observe(node, { attributes: true, attributeFilter: ['class', 'style', 'data-theme'] });
  }
  window.matchMedia?.('(prefers-color-scheme: dark)').addEventListener?.('change', repaint);
  // A scroller above a table (the transcript) moves the table against a fixed background layer.
  window.addEventListener('scroll', syncPinLayers, { capture: true, passive: true });
  window.addEventListener('resize', syncPinLayers);
}

const tableSizes = typeof ResizeObserver === 'function'
  ? new ResizeObserver((entries) => { for (const entry of entries) edges(entry.target); })
  : null;

/* Marks which sides of a table's scroller (left, right) have more to scroll toward. In a
   right-to-left page scrollLeft runs from 0 at the right edge down to negative values. */
function edges(wrap) {
  const max = wrap.scrollWidth - wrap.clientWidth;
  const at = Math.abs(wrap.scrollLeft);
  const rtl = getComputedStyle(wrap).direction === 'rtl';
  const passed = max > 1 && at > 1;
  const ahead = max > 1 && at < max - 1;
  wrap.classList.toggle('has-more-left', rtl ? ahead : passed);
  wrap.classList.toggle('has-more-right', rtl ? passed : ahead);
  wrap.classList.toggle('can-scroll', max > 1);
  layoutPins(wrap);
  // The theme may have changed since the columns were pinned.
  if (wrap.classList.contains('is-pinned')) paintPinned(wrap);
  else clearPinBackdrop(wrap);
}

async function highlight(bubble, code, language) {
  if (!await load(`${VENDOR}highlight/highlight.min.js`) || !bubble.contains(code)) return;
  const hljs = window.hljs;
  if (!hljs?.getLanguage(language)) return;
  hljs.configure({ ignoreUnescapedHTML: true });
  hljs.highlightElement(code);
}

async function typeset(bubble, nodes) {
  const [script] = await Promise.all([load(`${VENDOR}katex/katex.min.js`), load(`${VENDOR}katex/katex.min.css`)]);
  if (!script || !window.katex) return;
  for (const node of nodes) {
    if (!bubble.contains(node)) continue;
    // trust stays off (KaTeX's default): no \href, \url or \includegraphics output.
    try { window.katex.render(node.dataset.tex, node, { displayMode: node.dataset.display === 'true', throwOnError: false, output: 'htmlAndMathml' }); } catch { /* The source stays. */ }
  }
}
