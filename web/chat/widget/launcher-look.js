// The look of the website widget's button: its size, colours, icon, picture layers and how they move
// (chat-widget.json `launcher`; docs/chat-widget.md "The button's look"). window.js draws the button with it.
// It also runs on other websites, so it imports nothing but the icons beside it, and pictures are only ever
// <img> links to this app: nothing inside one can run on a visitor's page.

/** The icon names a button may use, beside `bot` and `none` (launcher-icons.js holds the drawings). */
export const BUTTON_ICONS = 'message-circle message-square messages-square message-circle-question circle-help headphones phone mail sparkles wand-sparkles star heart smile user users shopping-bag shopping-cart tag gift truck package calendar clock map-pin compass house building-2 store utensils coffee cake wine paw-print stethoscope heart-pulse scissors shirt dumbbell music camera palette printer book-open library graduation-cap pencil calculator receipt landmark shield-check key wrench hammer car plane bed tree-pine leaf flower-2 sun terminal code rocket zap globe search newspaper'.split(' ');
/** The words each part of a picture layer takes; the server's lists (web_config.rs) must match. */
export const MOTIONS = {
  idle: ['none', 'spin', 'wobble', 'blink', 'pulse', 'float', 'cursor'],
  pointer: ['none', 'look', 'turn', 'tilt'],
  news: ['none', 'bounce', 'shake', 'spin', 'lift', 'rise', 'pop', 'snip', 'flash', 'ripple', 'print', 'flip'],
};
export const MAX_LAYERS = 12;

const TONES = {page: 'var(--bg-0,var(--bg-1,#181a20))', elev: 'var(--bg-elev,#24262e)', tint: 'var(--bg-tint,#8882)', tint_2: 'var(--bg-tint-2,#8883)',
  tint_strong: 'var(--bg-tint-strong,#8885)', accent: 'var(--launcher-accent)', accent_soft: 'color-mix(in srgb,var(--launcher-accent) 18%,transparent)', danger: 'var(--danger,#e5484d)',
  muted: 'var(--border,#555)', success: 'var(--success,#22c55e)'};
const LITERAL = /^(#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})|(rgb|hsl)a?\([\d\s.,%/a-z]+\))$/i;
const LINES = ['solid', 'dashed', 'dotted', 'double'];
const LINK = /^\/(chat-images\/[\w-]+\/[0-9a-f]{32}|web\/chat-images\/[\w-]+)\.(png|jpg|webp|gif|avif|svg)$/;
const number = (value, low, high, fallback) => (typeof value === 'number' && Number.isFinite(value) ? Math.min(high, Math.max(low, value)) : fallback);
const paint = value => (typeof value !== 'string' ? null : LITERAL.test(value) ? value : TONES[value] || null);

/** The full address of a picture this app serves, or '' for any other link. */
export const pictureUrl = src => (typeof src === 'string' && LINK.test(src) ? new URL(src, import.meta.url).href : '');

/** The CSS a surface block paints (the keys the server's LAUNCHER_SURFACE_KEYS allow). A key it leaves out is '' and
 *  keeps the stylesheet's own; `fill` null paints none. */
export function surfaceStyle(surface) {
  const spec = surface && typeof surface === 'object' ? surface : {};
  const fill = paint(spec.fill);
  const alpha = number(spec.fill_alpha, 0, 1, 1);
  const width = number(spec.border_width_px, 0, 16, null);
  const corners = Array.isArray(spec.radius_px) ? spec.radius_px : [spec.radius_px];
  const box = Array.isArray(spec.padding_px) ? spec.padding_px : [spec.padding_px];
  const px = (values, high) => (values.every(value => typeof value === 'number') ? values.map(value => number(value, 0, high, 0) + 'px').join(' ') : '');
  const line = LINES.includes(spec.border_style) ? spec.border_style : 'solid';
  const shadows = Array.isArray(spec.shadows) ? spec.shadows.slice(0, 4).filter(shadow => paint(shadow?.colour)).map(shadow => (shadow.inset === true ? 'inset ' : '')
    + ['x_px', 'y_px', 'blur_px', 'spread_px'].map(key => number(shadow[key], -200, 200, 0) + 'px').join(' ') + ' ' + paint(shadow.colour)) : null;
  const ring = spec.outline && paint(spec.outline.colour) ? spec.outline : null;
  return {
    background: spec.fill === null ? 'none' : !fill ? '' : alpha < 1 ? `color-mix(in srgb,${fill} ${Math.round(alpha * 100)}%,transparent)` : fill,
    color: paint(spec.ink) || '',
    border: width === null ? '' : width === 0 ? '0' : `${width}px ${line} ${paint(spec.border_tone) || 'currentColor'}`,
    borderRadius: spec.radius_px === 'pill' ? '999px' : px(corners, 64),
    padding: px(box, 64),
    boxShadow: shadows === null ? '' : shadows.join(', ') || 'none',
    outline: ring ? `${number(ring.width_px, 0, 16, 1)}px ${LINES.includes(ring.style) ? ring.style : 'solid'} ${paint(ring.colour)}` : '',
    outlineOffset: ring ? number(ring.offset_px, -32, 32, 0) + 'px' : '',
  };
}

/* One picture layer. Each kind of movement has an element of its own, so they add up: following the pointer (outermost),
   the change as the pointer comes near, the steady movement, and the reaction to news (the picture itself). */
function layerElement(layer) {
  const src = pictureUrl(layer?.src);
  if (!src) return null;
  const word = (key, value) => (MOTIONS[key].includes(value) && value !== 'none' ? value : '');
  const near = layer.near && typeof layer.near === 'object' ? layer.near : {};
  const turn = number(near.turn_deg, -360, 360, 0);
  const opacity = number(layer.opacity, 0, 1, 1);
  const origin = Array.isArray(layer.origin_pct) ? layer.origin_pct : [50, 50];
  const [follow, close, steady] = ['wa-layer', 'wa-layer-near', 'wa-layer-idle'].map(name => Object.assign(document.createElement('span'), {className: name}));
  const picture = Object.assign(document.createElement('img'), {src, alt: '', decoding: 'async', draggable: false});
  const set = (name, value) => follow.style.setProperty(name, value);
  set('--size', number(layer.size_pct, 5, 300, 100) + '%');
  set('--x', number(layer.x_pct, -150, 150, 0) + '%');
  set('--y', number(layer.y_pct, -150, 150, 0) + '%');
  set('--origin', `${number(origin[0], -100, 200, 50)}% ${number(origin[1], -100, 200, 50)}%`);
  set('--amount', number(layer.pointer_amount, -180, 180, layer.pointer === 'look' ? 4 : layer.pointer === 'tilt' ? 10 : 0));
  set('--opacity', opacity);
  set('--near-x', number(near.x_pct, -150, 150, 0) + '%');
  set('--near-y', number(near.y_pct, -150, 150, 0) + '%');
  set('--near-turn', turn + 'deg');
  set('--near-open', number(near.open_deg, -180, 180, 0) + 'deg');
  set('--near-scale', number(near.scale_pct, 10, 400, 100) / 100);
  set('--near-opacity', number(near.opacity, 0, 1, opacity));
  set('--dir', turn < 0 ? -1 : 1);
  if (typeof layer.idle_ms === 'number') set('--idle', number(layer.idle_ms, 200, 60000, 4000) + 'ms');
  set('--delay', number(layer.news_delay_ms, 0, 5000, 0) + 'ms');
  follow.dataset.pointer = word('pointer', layer.pointer);
  steady.dataset.idle = word('idle', layer.idle);
  picture.dataset.news = word('news', layer.news);
  steady.append(picture);
  close.append(steady);
  follow.append(close);
  return follow;
}

/** The button's picture layers, the first one at the back; null when none can be drawn. */
export function artElement(layers) {
  const drawn = (Array.isArray(layers) ? layers.slice(0, MAX_LAYERS) : []).map(layerElement).filter(Boolean);
  if (!drawn.length) return null;
  const art = Object.assign(document.createElement('span'), {className: 'wa-art'});
  art.setAttribute('aria-hidden', 'true');
  art.append(...drawn);
  return art;
}

/** The agent's avatar as the button's icon: its picture, or its initial, on its own colour. */
export function avatarElement(agent) {
  const mark = Object.assign(document.createElement('span'), {className: 'wa-avatar'});
  mark.setAttribute('aria-hidden', 'true');
  if (/^#[0-9a-f]{6}$/i.test(agent?.avatar_color || '')) mark.style.background = agent.avatar_color;
  const src = pictureUrl(agent?.avatar_image);
  if (src) mark.append(Object.assign(document.createElement('img'), {src, alt: '', decoding: 'async', draggable: false}));
  else mark.textContent = String(agent?.name || '').match(/[\p{L}\p{N}]/u)?.[0].toUpperCase() || '?';
  return mark;
}

/** Draws the named icon in `svg`; one that is not known keeps what it holds. */
export async function drawIcon(svg, name) {
  if (!BUTTON_ICONS.includes(name)) return;
  const {ICONS} = await import('./launcher-icons.js');
  if (ICONS[name]) svg.innerHTML = ICONS[name];
}

const SYSTEM = 'system-ui,sans-serif';
const FONTS = {system: SYSTEM, rounded: SYSTEM, serif: "Georgia,'Times New Roman',serif", inter: `Inter,${SYSTEM}`, mono: "'JetBrains Mono',ui-monospace,Menlo,Consolas,monospace",
  fraunces: 'Fraunces,Georgia,serif', 'dm-serif-display': "'DM Serif Display',Georgia,serif", 'instrument-serif': "'Instrument Serif',Georgia,serif", 'dm-sans': `'DM Sans',${SYSTEM}`,
  lexend: `Lexend,${SYSTEM}`, nunito: `Nunito,${SYSTEM}`, 'space-grotesk': `'Space Grotesk',${SYSTEM}`, archivo: `Archivo,${SYSTEM}`, 'bricolage-grotesque': `'Bricolage Grotesque',${SYSTEM}`,
  'ibm-plex-sans': `'IBM Plex Sans',${SYSTEM}`, 'ibm-plex-mono': "'IBM Plex Mono',ui-monospace,monospace", 'libre-baskerville': "'Libre Baskerville',Georgia,serif", 'courier-prime': "'Courier Prime','Courier New',monospace"};
const PLAIN = ['system', 'rounded', 'serif'];
/** The CSS family for a font key. Its face file is linked into the page the first time a button uses one, because a
 *  shadow root cannot load a font; the file only declares font faces, so it changes nothing else on the page. */
export function fontFamily(key) {
  const family = FONTS[key];
  if (!family) return '';
  if (!PLAIN.includes(key)) {
    const file = ['inter', 'mono'].includes(key) ? 'fonts.css' : 'display.css';
    const href = new URL('/web/vendor/fonts/' + file, import.meta.url).href;
    if (![...document.querySelectorAll('link[rel="stylesheet"]')].some(link => link.href === href)) document.head.append(Object.assign(document.createElement('link'), {rel: 'stylesheet', href}));
  }
  return family;
}

/** Puts the profile's `launcher` look on the button's elements; an unset value keeps the stylesheet's. */
export function paintButton(element, button, launcher = {}) {
  const size = number(launcher.size_px, 36, 120, 58);
  const set = (name, value) => (value === null ? element.style.removeProperty(name) : element.style.setProperty(name, value));
  set('--launcher-size', size + 'px');
  set('--launcher-icon', number(launcher.icon_size_px, 10, 96, Math.round(size * 0.47)) + 'px');
  set('--launcher-x', typeof launcher.offset_x_px === 'number' ? number(launcher.offset_x_px, 0, 200, 22) + 'px' : null);
  set('--launcher-y', typeof launcher.offset_y_px === 'number' ? number(launcher.offset_y_px, 0, 200, 22) + 'px' : null);
  set('--launcher-gap', typeof launcher.label_gap_px === 'number' ? number(launcher.label_gap_px, 0, 40, 6) + 'px' : null);
  element.dataset.bubble = launcher.bubble?.place === 'beside' ? 'beside' : 'above';
  element.dataset.glow = String(launcher.glow !== false);
  element.dataset.hover = ['grow', 'lift', 'tilt', 'none'].includes(launcher.hover) ? launcher.hover : 'grow';
  element.dataset.entrance = ['pop', 'slide', 'fade'].includes(launcher.entrance) ? launcher.entrance : 'none';
  Object.assign(button.style, surfaceStyle(launcher.surface));
  Object.assign(button.style, {fontFamily: fontFamily(launcher.font), fontSize: typeof launcher.label_size_px === 'number' ? number(launcher.label_size_px, 8, 32, 15) + 'px' : '',
    fontWeight: typeof launcher.label_weight === 'number' ? String(number(launcher.label_weight, 100, 900, 600)) : ''});
}

const NEAR_PX = 130;
const REACH_PX = 260;
/** Tells the button's pictures where the pointer is: its direction (--mx, --my from -1 to 1), its angle (--ang) and
 *  whether it is close (data-near). Returns {stop}. Fingers and reduced motion leave the pictures still. */
export function followPointer(button, still) {
  let at = null;
  let frame = 0;
  const draw = () => {
    frame = 0;
    if (!at || !button.isConnected || still()) return;
    const box = button.getBoundingClientRect();
    if (!box.width) return;
    const dx = at.x - box.left - box.width / 2;
    const dy = at.y - box.top - box.height / 2;
    const part = value => Math.max(-1, Math.min(1, value / REACH_PX)).toFixed(3);
    button.style.setProperty('--mx', part(dx));
    button.style.setProperty('--my', part(dy));
    button.style.setProperty('--ang', (Math.atan2(dy, dx) * 180 / Math.PI).toFixed(1) + 'deg');
    button.toggleAttribute('data-near', Math.hypot(dx, dy) < NEAR_PX);
  };
  const move = event => {
    if (event.pointerType === 'touch') return;
    at = {x: event.clientX, y: event.clientY};
    if (!frame) frame = requestAnimationFrame(draw);
  };
  document.addEventListener('pointermove', move, {passive: true});
  return {stop() { document.removeEventListener('pointermove', move); cancelAnimationFrame(frame); }};
}

const NEWS_MS = 1700;
/** Plays each layer's reaction once; again from the start when called while one is running. */
export function playNews(button) {
  clearTimeout(button.newsTimer);
  button.removeAttribute('data-news');
  void button.offsetWidth;
  button.setAttribute('data-news', '');
  button.newsTimer = setTimeout(() => button.removeAttribute('data-news'), NEWS_MS);
}
