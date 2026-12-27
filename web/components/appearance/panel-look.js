// Which look a floating panel wears. A panel sits on <body>, outside whatever opened it, so the code
// that opens it says where it came from:
//
//   wearLook(panel, opener, 'popup');
//
// Opened from a chat, the panel takes that agent's chat look; opened from anywhere else it keeps the
// app's own. A panel opened from another panel takes that one's look. Call it before the panel shows,
// and again each time a panel kept on the page is reused for another opener.
//
// Kinds, painted by chat-look.js:
//   'popup'  floats: panel colour, border, corners and shadow
//   'sheet'  sits against a screen edge: panel colour and one line on its open side
//   'small'  a dropdown's list or a help bubble: panel colour only, its own corners and shadow
//   ''       only the chat's accent, font and measures, for a panel that paints itself

export const LOOK_VARS = ['--accent', '--font-sans', '--bubble-radius', '--ap-composer-radius', '--ap-radius-inner',
  ...['misc', 'composer', 'controls', 'send', 'agent', 'user'].flatMap((g) => [`--ap-${g}-fill`, `--ap-${g}-ink`]),
  '--ap-misc-border', '--ap-misc-shadow', '--ap-misc-backdrop', '--ap-misc-radius', '--ap-misc-border-width'];

/** Copies the look `source` (a chat, or a panel already wearing one) carries onto `panel`; null clears it. */
export function copyLook(source, panel) {
  if (source) panel.dataset.apLook = source.dataset.apLook;
  else delete panel.dataset.apLook;
  for (const name of LOOK_VARS) {
    const value = source?.style.getPropertyValue(name);
    if (value) panel.style.setProperty(name, value);
    else panel.style.removeProperty(name);
  }
}

/** Gives `panel` the look of `opener`, the element that opened it. */
export function wearLook(panel, opener, kind = '') {
  if (kind) panel.dataset.panel = kind;
  copyLook(opener?.closest?.('[data-ap-look]') || null, panel);
  return panel;
}
