// The app takes its colours from the chat it has open: chat/chat.js announces the look it painted
// (`chat:look-applied`) and this module writes the palette's base colours onto <body>, from which
// tokens.css computes every other surface, border and text colour. Colours only: the chat's borders,
// shadows, corners and fonts stay in the chat (docs/web-chat-config.md, "The app follows the chat").
//
//   panel   sidebar and cards: the chat's theme colour, else its card's fill
//   page    one lightness step below the panel, as the app's own white-on-grey pair is
//   accent  highlights, links and filled buttons: the chat's theme accent
//
// A chat that names no colour (a tone such as `elev`, or null) leaves the app's own value, so the
// default agent shows exactly what config/web/chat/ says. The last colours are remembered per
// browser, so a reload opens in them instead of flashing grey first.

import { waveColours } from './colour-wave.js';

const KEY = 'webagent.web.app-colours';
const PROPS = ['--bg-0', '--bg-elev', '--fg-1', '--brand', '--on-accent', '--app-page', '--bg-0-rgb', '--brand-rgb', '--accent-rgb'];
// The page's distance below the panel in OKLab lightness: what #f5f5f5 is to white, and #0d0d0d to its raised tone.
const PAGE_STEP = { light: 0.03, dark: 0.067 };
// An accent also colours text and thin lines, so it keeps this contrast with the page behind it.
const MIN_ACCENT_CONTRAST = 3;
const OWN_PAGE = { light: [245, 245, 245], dark: [13, 13, 13] };

const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
const linear = (value) => { const v = value / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
const encoded = (value) => { const v = clamp(value, 0, 1); return Math.round(255 * (v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055)); };

/* An opaque colour as [r, g, b]. The canvas normalizes any CSS colour to #rrggbb; hex needs none. */
function rgbOf(value) {
  if (typeof value !== 'string') return null;
  let text = value.trim();
  if (!/^#|^(rgb|hsl)a?\(/i.test(text)) return null;
  if (!/^#[0-9a-f]{6}$/i.test(text)) {
    if (typeof document === 'undefined' || !CSS.supports('color', text)) return null;
    const brush = document.createElement('canvas').getContext('2d');
    brush.fillStyle = text;
    text = String(brush.fillStyle);
    if (!/^#[0-9a-f]{6}$/i.test(text)) return null;
  }
  return [1, 3, 5].map((at) => parseInt(text.slice(at, at + 2), 16));
}

/* The same hue, `step` darker in OKLab; the hue parts shrink with it so the colour stays drawable. */
function darker(rgb, step) {
  const [r, g, b] = rgb.map(linear);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const from = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const to = Math.max(0, from - step);
  const scale = from > 0 ? to / from : 0;
  const L = to;
  const A = (1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s) * scale;
  const B = (0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s) * scale;
  const l3 = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m3 = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s3 = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  return [
    4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
    -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
    -0.0041960863 * l3 - 0.7034186147 * m3 + 1.707614701 * s3,
  ].map(encoded);
}

const luminance = (rgb) => { const [r, g, b] = rgb.map(linear); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
export const contrast = (a, b) => { const [x, y] = [luminance(a), luminance(b)]; return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
const inkOn = (rgb) => (contrast(rgb, [0, 0, 0]) >= contrast(rgb, [255, 255, 255]) ? [0, 0, 0] : [255, 255, 255]);
const hex = (rgb) => `#${rgb.map((part) => part.toString(16).padStart(2, '0')).join('')}`;

/* The accent moved toward the text colour until it reads on the page. */
function readable(accent, page) {
  const ink = inkOn(page);
  let out = accent;
  for (let part = 0.1; contrast(out, page) < MIN_ACCENT_CONTRAST && part <= 1; part += 0.1) {
    out = accent.map((value, at) => Math.round(value + (ink[at] - value) * part));
  }
  return out;
}

const side = (value, mode) => (value && typeof value === 'object' ? value[mode] : value);

/** The colours a resolved chat-shell.json names, per theme: `{ light: {panel, accent}, dark: {…} }`, null where it names none. */
export function coloursOf(config) {
  const look = config?.appearance?.theme || {};
  const theme = config?.theme || {};
  const first = (values, mode) => {
    for (const value of values) { const rgb = rgbOf(side(value, mode)); if (rgb) return hex(rgb); }
    return null;
  };
  return Object.fromEntries(['light', 'dark'].map((mode) => [mode, {
    panel: first([look.base, theme.colour, config?.surface?.fill], mode),
    accent: first([look.accent, theme.brand], mode),
  }]));
}

/** The custom properties for one theme's `{ panel, accent }`; empty when both are the app's own. */
export function paletteOf(colours, mode) {
  const out = {};
  const panel = rgbOf(colours?.panel);
  const accent = rgbOf(colours?.accent);
  const page = panel ? darker(panel, PAGE_STEP[mode]) : OWN_PAGE[mode];
  if (panel) {
    Object.assign(out, { '--bg-0': hex(page), '--app-page': hex(page), '--bg-0-rgb': page.join(', '),
      '--bg-elev': hex(panel), '--fg-1': hex(inkOn(panel)) });
  }
  // With no accent of its own the brand stays the text colour, as in the app's own themes.
  const brand = accent ? readable(accent, page) : panel ? inkOn(panel) : null;
  if (brand) {
    const triple = brand.join(', ');
    Object.assign(out, { '--brand': hex(brand), '--on-accent': hex(inkOn(brand)), '--brand-rgb': triple, '--accent-rgb': triple });
  }
  return out;
}

let current = null;

function paint() {
  const { body } = document;
  const mode = body.classList.contains('light-mode') ? 'light' : 'dark';
  const palette = paletteOf(current?.[mode], mode);
  for (const name of PROPS) {
    const value = palette[name] || '';
    if (body.style.getPropertyValue(name) === value) continue;
    if (value) body.style.setProperty(name, value);
    else body.style.removeProperty(name);
  }
  body.toggleAttribute('data-app-palette', Object.keys(palette).length > 0);
}

/** Paints the remembered colours, then follows the open chat and the light/dark switch. */
export function installAppPalette() {
  try { current = JSON.parse(localStorage.getItem(KEY) || 'null'); } catch { current = null; }
  paint();
  document.addEventListener('chat:look-applied', (event) => {
    const mode = document.body.classList.contains('light-mode') ? 'light' : 'dark';
    const before = JSON.stringify(paletteOf(current?.[mode], mode));
    current = coloursOf(event.detail?.config);
    try { localStorage.setItem(KEY, JSON.stringify(current)); } catch { /* not remembered */ }
    // Spread from the chat; a phone's chat covers the app, so there is nothing to sweep.
    const box = event.detail?.host?.getBoundingClientRect();
    const beside = matchMedia('(min-width: 801px)').matches && box?.width > 0;
    if (!beside || before === JSON.stringify(paletteOf(current[mode], mode))) paint();
    else waveColours(paint, { x: box.left + box.width / 2, y: box.top + box.height / 2 });
  });
  new MutationObserver(paint).observe(document.body, { attributes: true, attributeFilter: ['class'] });
}
