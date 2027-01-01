// The agent's name and colours on the website (overlay.js), from what the server sends with each call. Copied from the
// browser extension (web/browser-extension/look.js), whose package stays as it is: a change of the look goes into both.
const HEX = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i;
const DEFAULT = { name: 'The agent', accent: '#7c5cff', background: '#1f1d2b' };

const rgb = (hex) => (hex.length === 4 ? [...hex.slice(1)].map((c) => c + c) : hex.slice(1).match(/../g)).map((part) => parseInt(part, 16));
// Relative luminance (WCAG 2), for choosing black or white text on a colour.
const luminance = (hex) => {
  const [r, g, b] = rgb(hex).map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const inkOn = (hex) => (luminance(hex) > 0.179 ? '#000000' : '#ffffff');

/** Anything missing or not a plain hex colour gives the colours the extension has of its own. */
export function overlayLook(look) {
  const side = look?.theme === 'light' ? 'light' : 'dark';
  const colour = (value) => {
    const one = value && typeof value === 'object' ? value[side] : value;
    return typeof one === 'string' && HEX.test(one) ? one : null;
  };
  const name = (typeof look?.name === 'string' && look.name.trim().slice(0, 60)) || DEFAULT.name;
  const accent = colour(look?.accent) || colour(look?.color) || DEFAULT.accent;
  const background = colour(look?.background) || DEFAULT.background;
  return { name, initial: [...name][0].toUpperCase(), accent, onAccent: inkOn(accent), background, ink: inkOn(background) };
}
