// Font keys a chat look may name (config/web/fonts.json; the server's FONT_KEYS must match) and
// their CSS stacks. The landing page's display faces live in web/vendor/fonts/display.css, which
// is linked into the document the first time a look names one of them.

export const FONT_STACKS = {
  system: "-apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif",
  inter: "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
  serif: "Georgia, 'Times New Roman', Times, serif",
  rounded: "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  mono: "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
  fraunces: "'Fraunces', Georgia, serif",
  'dm-serif-display': "'DM Serif Display', Georgia, serif",
  'instrument-serif': "'Instrument Serif', Georgia, serif",
  'dm-sans': "'DM Sans', 'Inter', system-ui, sans-serif",
  lexend: "'Lexend', 'Inter', system-ui, sans-serif",
  nunito: "'Nunito', 'Inter', system-ui, sans-serif",
  'space-grotesk': "'Space Grotesk', 'Inter', system-ui, sans-serif",
  'archivo': "'Archivo', 'Inter', system-ui, sans-serif",
  'bricolage-grotesque': "'Bricolage Grotesque', 'Inter', system-ui, sans-serif",
  'ibm-plex-sans': "'IBM Plex Sans', 'Inter', system-ui, sans-serif",
  'ibm-plex-mono': "'IBM Plex Mono', ui-monospace, SFMono-Regular, Menlo, monospace",
  'libre-baskerville': "'Libre Baskerville', Georgia, serif",
  'courier-prime': "'Courier Prime', 'Courier New', ui-monospace, monospace",
};

export const FONT_KEYS = Object.keys(FONT_STACKS);

const DISPLAY = new Set(['fraunces', 'dm-serif-display', 'instrument-serif', 'dm-sans', 'lexend', 'nunito', 'space-grotesk',
  'archivo', 'bricolage-grotesque', 'ibm-plex-sans', 'ibm-plex-mono', 'libre-baskerville', 'courier-prime']);
const DISPLAY_CSS = '/web/vendor/fonts/display.css';

/** The CSS stack for a font key (null for an unknown key), loading the display faces if needed. */
export function fontStack(key) {
  const stack = FONT_STACKS[key];
  if (!stack) return null;
  if (DISPLAY.has(key) && globalThis.document && !document.querySelector(`link[href="${DISPLAY_CSS}"]`)) {
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: DISPLAY_CSS }));
  }
  return stack;
}
