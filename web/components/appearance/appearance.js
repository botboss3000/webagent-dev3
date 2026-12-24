// Resolves a component's surface block against the shared styles and writes it onto the element.
// One schema for every painted element. A key set to null paints nothing; an omitted key
// inherits the named style, then the component default. See docs/web-chat-config.md.
import { isLightTheme } from '../chat-config/chat-config.js';

// Shared style recipes for every surface in web/ (flat, raised, floating, glass, ...).
const CONFIG = '/config/web/styles.json';

// Tone names are the only colour vocabulary a config may name; each resolves to one token.
const TONES = {
  page: '--bg-0',
  elev: '--bg-elev',
  tint: '--bg-tint',
  tint_2: '--bg-tint-2',
  tint_strong: '--bg-tint-strong',
  accent: '--accent',
  accent_soft: '--accent-soft',
  danger: '--danger',
};

const BORDERS = {
  line: '--border',
  hairline: '--border-soft',
  strong: '--border-strong',
};

const BORDER_TONES = {
  muted: '--border',
  accent: '--accent',
  danger: '--danger',
  success: '--success',
};

const PAGE_INK = 'var(--fg-1)';
const DARK_INK = '#0d0d0d';
const LIGHT_INK = '#ffffff';

let sharedStyles;

/* Loads the shared style recipes once; every caller waits for the same read, and a missing file leaves every surface on its own keys. */
export async function loadSharedStyles() {
  if (sharedStyles === undefined) {
    sharedStyles = (async () => {
      try {
        const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
        if (response.ok) return (await response.json())?.styles || {};
      } catch {
        // Token styling stays in place when the styles file cannot be read.
      }
      return {};
    })();
  }
  return sharedStyles;
}

// A literal colour is used as written; anything else is a tone name resolved to its token.
function isLiteral(value) {
  return typeof value === 'string' && (/^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(value) || /^(rgb|hsl)a?\(/i.test(value));
}

// A { light, dark } pair follows the theme at `element` (else the page); a single value is used as written.
function themeValue(value, element) {
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    return isLightTheme(element) ? value.light : value.dark;
  }
  return value;
}

export function colour(value, element = null) {
  const resolved = themeValue(value, element);
  if (resolved === null || resolved === undefined) return null;
  if (isLiteral(resolved)) return resolved;
  const token = TONES[resolved];
  return token ? `var(${token})` : null;
}

const BORDER_STYLES = new Set(['solid', 'dashed', 'dotted', 'double']);

// A border needs a weight (border) or a width; border_tone is a tone word or a colour, and
// border_style draws it solid, dashed, dotted or double. A width of 0 draws none.
function borderValue(spec) {
  const token = BORDERS[spec.border];
  const width = typeof spec.border_width_px === 'number' ? spec.border_width_px : null;
  if (width === 0 || (!token && width === null)) return null;
  const tone = BORDER_TONES[spec.border_tone] ? `var(${BORDER_TONES[spec.border_tone]})` : colour(spec.border_tone);
  const style = BORDER_STYLES.has(spec.border_style) ? spec.border_style : 'solid';
  return `${width === null ? 'var(--border-width)' : `${width}px`} ${style} ${tone || `var(${token || '--border'})`}`;
}

function marginValue(value) {
  if (Array.isArray(value)) return value.map((side) => `${side}px`).join(' ');
  return typeof value === 'number' ? `${value}px` : null;
}

// The light-catching edge of a glass or raised surface: a line along the top, or all round.
const HIGHLIGHTS = {
  top: 'inset 0 1px 0 0 var(--highlight)',
  inner: 'inset 0 0 0 1px var(--highlight)',
};

// A surface's own shadow list: hard offsets, soft drops and thin rings, drawn in order.
export function shadowList(shadows) {
  const num = (value) => (typeof value === 'number' ? value : 0);
  return shadows.slice(0, 4).map((shadow) => {
    const paint = colour(shadow?.colour);
    if (!paint) return null;
    return `${shadow.inset === true ? 'inset ' : ''}${num(shadow.x_px)}px ${num(shadow.y_px)}px ${Math.max(0, num(shadow.blur_px))}px ${num(shadow.spread_px)}px ${paint}`;
  }).filter(Boolean);
}

function shadowValue(spec) {
  const level = spec.elevation;
  const parts = [];
  // An own shadow list replaces the elevation preset; highlight and bevel still add to it.
  if (Array.isArray(spec.shadows)) parts.push(...shadowList(spec.shadows));
  else if (Number.isInteger(level) && level > 0 && level <= 4) {
    parts.push(`var(--elevation-${level}-ambient), var(--elevation-${level}-drop), var(--elevation-${level}-contact)`);
  }
  if (HIGHLIGHTS[spec.highlight]) parts.push(HIGHLIGHTS[spec.highlight]);
  // A chamfer: a lit band down from the top edge and a shaded band up from the bottom, each
  // with a crisp 1px line on the edge, so a pill reads as a rounded 3D slab. bevel_px is the band.
  if (typeof spec.bevel_px === 'number' && spec.bevel_px > 0) {
    const band = spec.bevel_px;
    parts.push(
      'inset 0 1px 0 0 var(--bevel-light)',
      'inset 0 -1px 0 0 var(--bevel-shade)',
      `inset 0 ${band}px ${band}px -${Math.ceil(band / 2)}px var(--bevel-light)`,
      `inset 0 -${band}px ${band}px -${Math.ceil(band / 2)}px var(--bevel-shade)`,
    );
  }
  if (parts.length) return parts.join(', ');
  return level === 0 ? 'none' : null;
}

function backdropValue(spec) {
  const backdrop = spec.backdrop || {};
  const parts = [];
  if (typeof backdrop.blur_px === 'number') parts.push(`blur(${backdrop.blur_px}px)`);
  if (typeof backdrop.saturate === 'number') parts.push(`saturate(${backdrop.saturate})`);
  return parts.length ? parts.join(' ') : null;
}

function radiusValue(spec) {
  if (spec.radius_px === 'pill') return 'calc(var(--control-size) / 2)';
  if (typeof spec.radius_px === 'number') return `${spec.radius_px}px`;
  // Four corners: top-left, top-right, bottom-right, bottom-left.
  if (Array.isArray(spec.radius_px)) return spec.radius_px.map((corner) => `${corner}px`).join(' ');
  return null;
}

// The only image links a look may name: a picture kept with an agent, or one shipped with the app.
const IMAGE_LINK = /^\/(?:chat-images\/[\w-]{1,128}\/[0-9a-f]{32}|web\/chat-images\/[\w-]{1,64})\.(?:png|jpg|webp|gif|avif|svg)$/;
const IMAGE_SIZES = { cover: 'cover', contain: 'contain', stretch: '100% 100%' };

/* The inline background of a surface's image, or null when it shows none in this theme. The image
   is painted over the fill; an opacity below 1 lays `wash` (the fill colour) back over it, so text
   on a strong picture stays readable without fading the element itself. */
export function imageStyles(image, wash, element = null) {
  const src = themeValue(image?.src, element);
  if (typeof src !== 'string' || !IMAGE_LINK.test(src)) return null;
  const opacity = typeof image.opacity === 'number' ? Math.min(1, Math.max(0, image.opacity)) : 1;
  const veil = `color-mix(in srgb, ${wash} ${Math.round((1 - opacity) * 100)}%, transparent)`;
  const tile = image.fit === 'tile';
  return {
    backgroundImage: `${opacity < 1 ? `linear-gradient(${veil}, ${veil}), ` : ''}url("${src}")`,
    backgroundSize: tile ? (typeof image.tile_px === 'number' ? `${image.tile_px}px auto` : 'auto') : IMAGE_SIZES[image.fit] || 'cover',
    backgroundPosition: /^(center|(top|bottom)(-(left|right))?|left|right)$/.test(image.position) ? image.position.replace('-', ' ')
      : tile ? 'top left' : 'center', // a pattern holds still while its bubble grows
    backgroundRepeat: tile ? 'repeat' : 'no-repeat',
    backgroundOrigin: 'border-box',
  };
}

/* The named style under the component's own keys: a key on the component wins, null included. */
export function resolveSurface(surface, styles) {
  const base = styles?.[surface?.style] || {};
  const resolved = { ...base };
  for (const [key, value] of Object.entries(surface || {})) {
    if (key === 'style') continue;
    if ((key === 'backdrop' || key === 'image') && value && base[key]) {
      resolved[key] = { ...base[key], ...value };
      continue;
    }
    resolved[key] = value;
  }
  resolved.style = surface?.style || 'custom';
  return resolved;
}

// Relative luminance of the painted background, so auto ink can pick a readable tone.
let probe = null;
function rgbaOf(colour) {
  probe ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  probe.clearRect(0, 0, 1, 1);
  probe.fillStyle = colour;
  probe.fillRect(0, 0, 1, 1);
  return Array.from(probe.getImageData(0, 0, 1, 1).data);
}

function luminanceOf(element) {
  // A running background transition reports the old colour, so read the target with it off.
  const transition = element.style.transition;
  element.style.transition = 'none';
  const painted = getComputedStyle(element).backgroundColor;
  element.style.transition = transition;
  // Computed palette colours come back as oklab(); a canvas pixel gives sRGB for any syntax.
  const [r, g, b, a] = rgbaOf(painted);
  if (a === 0) return null;
  const channel = (value) => {
    const c = value / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

// Contrast of white text and of near-black text on the fill, choosing whichever reads better.
function autoInk(element) {
  const luminance = luminanceOf(element);
  if (luminance === null) return PAGE_INK;
  const whiteText = 1.05 / (luminance + 0.05);
  const darkText = (luminance + 0.05) / 0.05;
  return whiteText >= darkText ? LIGHT_INK : DARK_INK;
}

function inkValue(spec, element, fillPainted) {
  const ink = spec.ink;
  if (ink === null || ink === undefined || ink === 'inherit') return null;
  if (ink === 'auto') {
    if (!fillPainted) return PAGE_INK;
    return autoInk(element);
  }
  if (ink === 'theme') return PAGE_INK;
  return colour(ink, element);
}

// The paint rule is written once, synchronously, so a surface is never measured before it paints.
const RULE = `[data-surface] {
  background-color: var(--surface-fill);
  border: var(--surface-border);
  box-shadow: var(--surface-shadow);
  color: var(--surface-ink);
  -webkit-backdrop-filter: var(--surface-backdrop);
  backdrop-filter: var(--surface-backdrop);
}`;
let ruleAdded = false;
function ensureStyles() {
  if (ruleAdded || typeof document === 'undefined') return;
  ruleAdded = true;
  const style = document.createElement('style');
  style.id = 'surface-styles';
  style.textContent = RULE;
  document.head.append(style);
  watchTheme();
}

// The resolved spec each painted element was last given, so a theme change can repaint it.
const painted = new WeakMap();

/* Repaints every surface when the theme flips: `auto` ink and `{ light, dark }` fills are
   resolved against the theme that was active at paint time, so they must be resolved again. */
function watchTheme() {
  const body = document.body;
  if (!body || typeof MutationObserver === 'undefined') return;
  let light = body.classList.contains('light-mode');
  new MutationObserver(() => {
    const now = body.classList.contains('light-mode');
    if (now === light) return;
    light = now;
    for (const host of document.querySelectorAll('[data-frame-surround]')) {
      const surround = surrounds.get(host);
      if (surround) paintSurround(host, surround);
    }
    // Document order paints a surface before the surfaces inside it.
    for (const element of document.querySelectorAll('[data-surface]')) {
      const spec = painted.get(element);
      if (spec) applySurface(element, spec);
    }
    for (const host of document.querySelectorAll('[data-frame-surround]')) announceLook(host);
  }).observe(body, { attributes: true, attributeFilter: ['class'] });
}

/* Writes one resolved surface: paint as variables, geometry inline only when configured. */
export function applySurface(element, spec) {
  if (!element) return element;
  ensureStyles();
  painted.set(element, spec);
  element.dataset.surface = spec.style;
  const set = (name, value) => {
    if (value === null || value === undefined) element.style.removeProperty(name);
    else element.style.setProperty(name, value);
  };
  const fill = colour(spec.fill, element);
  const alpha = typeof spec.fill_alpha === 'number' ? ` ${Math.round(spec.fill_alpha * 100)}%, transparent)` : '';
  const paint = fill ? (alpha ? `color-mix(in srgb, ${fill}${alpha}` : fill) : null;
  // Paint is always written, "none" included: custom properties inherit, so an unset value would
  // repaint the enclosing surface's fill, border, shadow or blur on this element. Ink alone inherits.
  set('--surface-fill', paint ?? 'transparent');
  set('--surface-border', borderValue(spec) ?? 'none');
  set('--surface-shadow', shadowValue(spec) ?? 'none');
  set('--surface-backdrop', backdropValue(spec) ?? 'none');
  // Ink is resolved after the fill is on the element, so auto can read what was painted.
  set('--surface-ink', inkValue(spec, element, Boolean(paint)));
  // Radius, padding and height stay off the element unless configured, so a component's own
  // rule keeps applying when the config is silent.
  element.style.borderRadius = radiusValue(spec) || '';
  element.style.padding = marginValue(spec.padding_px) || '';
  element.style.height = typeof spec.height_px === 'number' ? `${spec.height_px}px` : '';
  // A second line apart from the border; a negative offset draws it inside the surface.
  const outline = spec.outline && typeof spec.outline === 'object' ? spec.outline : null;
  const outlinePaint = outline ? colour(outline.colour) : null;
  if (outline && outlinePaint && outline.width_px !== 0) {
    const width = typeof outline.width_px === 'number' ? `${outline.width_px}px` : 'var(--border-width)';
    element.style.outline = `${width} ${BORDER_STYLES.has(outline.style) ? outline.style : 'solid'} ${outlinePaint}`;
    element.style.outlineOffset = `${typeof outline.offset_px === 'number' ? outline.offset_px : 0}px`;
  } else {
    element.style.outline = '';
    element.style.outlineOffset = '';
  }
  // A background image, inline so a component's own hover fill never drops it. Cleared only when
  // this resolver set it. `--surface-wash` is the colour under it (chat-look.js may override it).
  const image = imageStyles(spec.image, 'var(--surface-wash)', element);
  if (image) {
    set('--surface-wash', fill ?? 'var(--bg-0)');
    Object.assign(element.style, image);
    element.dataset.surfaceImage = '';
  } else if ('surfaceImage' in element.dataset) {
    set('--surface-wash', null);
    for (const name of ['Image', 'Size', 'Position', 'Repeat', 'Origin']) element.style[`background${name}`] = '';
    delete element.dataset.surfaceImage;
  }
  // The gap to the element's container, so a frame shows the page around it as a card. Cleared
  // only when this resolver set it, so the composer's own margin handling is left alone.
  const margin = marginValue(spec.margin_px);
  if (margin) {
    element.style.margin = margin;
    element.dataset.surfaceMargin = '';
  } else if ('surfaceMargin' in element.dataset) {
    element.style.margin = '';
    delete element.dataset.surfaceMargin;
  }
  return element;
}

/* Paints an element from its component config: colours first, then the recipe's structure.
   Styles carry structure only, so the first pass is already the finished colour. */
export async function paintSurface(element, surface, agentStyles) {
  applySurface(element, resolveSurface(surface, {}));
  const styles = { ...(await loadSharedStyles()), ...(agentStyles || {}) };
  return applySurface(element, resolveSurface(surface, styles));
}

/* Paints a chat mount's frame (chat-shell.json `surface` and `surround`). The card is the
   mount's .chat-surface: it takes the surface (fill, corners, outline, margin), so every
   layout shares one geometry. The mount itself is the surround: its background is what shows
   round the card (black system bars on a phone, the app page on a desktop, none in a widget),
   and `clip` cuts the card's content to its corners (on for phones). Before the chat is in
   the mount only the surround paints. */
export async function paintFrame(host, frame, agentStyles) {
  ensureStyles();
  paintSurround(host, frame?.surround || {});
  const card = host.querySelector(':scope > .chat-surface');
  if (card) {
    await paintSurface(card, frame?.surface || { style: 'plain' }, agentStyles);
    setCardInset(card);
  }
  announceLook(host);
}

/* The room the card keeps clear inside its edge: its own padding or an inward outline (the
   inset frame line), whichever reaches further, plus the border. The header and composer sit
   on the card absolutely, so they ignore its padding; chat.css moves them in by this one value
   on every layout (column, phone page, widget). A plain card with no padding, no inward outline and at most a hairline border keeps
   the edge-to-edge placement; a heavier border gets a minimum 8 px gap. */
const CARD_GAP = 8;
function setCardInset(card) {
  const style = getComputedStyle(card);
  const px = (value) => parseFloat(value) || 0;
  const outline = style.outlineStyle !== 'none' && px(style.outlineWidth) > 0 && px(style.outlineOffset) < 0
    ? px(style.outlineWidth) - px(style.outlineOffset) : 0;
  const border = px(style.borderTopWidth);
  // A border heavier than a hairline gets a minimum gap too, so the title and divider never touch it.
  const room = Math.max(px(style.paddingLeft), px(style.paddingTop), outline, border > 1 ? CARD_GAP : 0);
  if (room > 0) card.style.setProperty('--card-inset', `${Math.round((room + border) * 10) / 10}px`);
  else card.style.removeProperty('--card-inset');
}

/* A chat in a floating window (chat/widget/window.js, directly or through a website's loader):
   the window takes the card's corners and outer shadows, so its clip matches the card and the
   shadow falls outside the window instead of being cut off. Elsewhere nothing listens. */
export function announceLook(host) {
  const card = host.querySelector(':scope > .chat-surface');
  if (!card || !host.isConnected) return;
  const style = getComputedStyle(card);
  const outer = splitShadows(style.boxShadow).filter((part) => !/\binset\b/.test(part));
  host.dispatchEvent(new CustomEvent('chat:window', {
    bubbles: true,
    detail: { action: 'look', radius: style.borderTopLeftRadius, shadow: outer.join(', ') },
  }));
}

// Splits a computed box-shadow list at its top-level commas (colours hold commas too).
function splitShadows(value) {
  if (!value || value === 'none') return [];
  const parts = [];
  let depth = 0, start = 0;
  for (let i = 0; i < value.length; i += 1) {
    if (value[i] === '(') depth += 1;
    else if (value[i] === ')') depth -= 1;
    else if (value[i] === ',' && depth === 0) { parts.push(value.slice(start, i).trim()); start = i + 1; }
  }
  parts.push(value.slice(start).trim());
  return parts.filter(Boolean);
}

// Kept per mount so a theme flip repaints a { light, dark } surround with the card.
const surrounds = new WeakMap();

function paintSurround(host, surround) {
  surrounds.set(host, surround);
  host.dataset.frameSurround = '';
  // `page` is the app's page, which may follow the chat's colours while the mount keeps its own tokens.
  const background = colour(surround.background);
  host.style.backgroundColor = background === 'var(--bg-0)' ? 'var(--app-page, var(--bg-0))' : background || '';
  if (surround.clip === true) host.dataset.frameClip = '';
  else delete host.dataset.frameClip;
}
