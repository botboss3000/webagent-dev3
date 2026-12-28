// Turns this folder into the files under web/ that browsers load: brand.js, the logo copies, the
// web app manifest, and pages and classic scripts that carry the name as plain text. apply.mjs
// writes them; web/shared-assets/brand/brand.test.mjs fails while any of them is out of date.

/** Pages and classic scripts holding the name (and the landing page the tagline) as plain text. */
export const TEXT_FILES = [
  'admin/gallery/index.html', 'browser-extension/install.html', 'browser-extension/privacy.html', 'embed/embed.html',
  'embed/loader.js', 'index.html', 'landing/landing.html', 'panel/panel.html', 'push/worker.js', 'setup/setup.html',
];
/** Folder under web/ holding nothing but copies made here (and their test). */
export const SERVED = 'shared-assets/brand/';
/** Logo copies, path under web/ -> file here. */
export const COPIES = {
  ...Object.fromEntries(['logo.svg', 'mark.svg', 'icon.svg', 'icon-192.png', 'extension-icon-16.png', 'extension-icon-32.png',
    'extension-icon-48.png', 'extension-icon-128.png'].map(name => [SERVED + name, name])),
  'app-icon.svg': 'icon.svg', 'og-card.png': 'social-card.png', 'push/badge-96.png': 'badge-96.png',
};

// The name lands in HTML, JSON and script strings unescaped, so it holds no character special there.
const NAME = /^[\p{L}\p{N}](?:[\p{L}\p{N} .-]{0,28}[\p{L}\p{N}])?$/u;
const TAGLINE = /^[\p{L}\p{N}](?:[\p{L}\p{N} .,’-]{0,88}[\p{L}\p{N}.])?$/u;
// Addresses also land in scripts, manifests and request headers.
const ORIGIN = /^https:\/\/[a-z0-9-]+(?:\.[a-z0-9-]+)+$/, LINK = /^https:\/\/[a-z0-9-]+(?:\.[a-z0-9-]+)+(?:\/[A-Za-z0-9._-]+)*$/;
const COLOUR = /^#[0-9a-f]{6}$/i;

/** The brand as brand.json's text states it, or an error naming the value that is wrong. */
export function read(text) {
  const brand = JSON.parse(text);
  for (const key of ['name', 'short_name']) {
    if (typeof brand[key] !== 'string' || !NAME.test(brand[key])) throw new Error(`brand.json: ${key} must be 1 to 30 letters, digits, spaces, dots or hyphens`);
  }
  if (!TAGLINE.test(brand.tagline)) throw new Error('brand.json: tagline must be 1 to 90 letters, digits, spaces, dots, commas, hyphens or ’');
  for (const key of ['site', 'app']) {
    if (!ORIGIN.test(brand[key])) throw new Error(`brand.json: ${key} must be an address such as https://example.com, without a slash at the end`);
  }
  if (!LINK.test(brand.source)) throw new Error('brand.json: source must be an https address');
  for (const key of ['theme_color', 'background_color']) {
    if (!COLOUR.test(brand[key])) throw new Error(`brand.json: ${key} must be a colour such as #000000`);
  }
  return brand;
}

export const script = brand => `// Written by brand/apply.mjs from brand/brand.json; edit that file instead (docs/branding.md).
export const brand = Object.freeze(${JSON.stringify(brand, null, 2)});
`;

/** `text` as a whole word: `WebAgent` but not `WebAgentWidget`, a name websites already use. */
export const word = text => new RegExp(`(?<![\\p{L}\\p{N}_])${text.replaceAll('.', '\\.')}(?![\\p{L}\\p{N}_])`, 'gu');

/** A text file that shows `from`, showing `to` instead. */
export const renamed = (source, from, to) => source.replace(word(from.name), () => to.name).replace(word(from.tagline), () => to.tagline);

/** The web app manifest with the brand's names and colours; the rest stays. */
export function manifest(source, {name, short_name, theme_color, background_color}) {
  return JSON.stringify({...JSON.parse(source), name, short_name, theme_color, background_color}, null, 2) + '\n';
}

/** Every file the brand decides, as path under web/ -> its bytes. `master` reads a file of this folder, `file` one under web/. */
export function render(master, file) {
  const to = read(master('brand.json').toString()), old = file(SERVED + 'brand.js').toString();
  const from = JSON.parse(old.slice(old.indexOf('{'), old.lastIndexOf('}') + 1));
  const out = {
    'manifest.webmanifest': manifest(file('manifest.webmanifest').toString(), to),
    ...Object.fromEntries(TEXT_FILES.map(path => [path, renamed(file(path).toString(), from, to)])),
    ...Object.fromEntries(Object.entries(COPIES).map(([copy, name]) => [copy, master(name)])),
    // Last: it records the name the text files hold, so a run that stops early can run again.
    [SERVED + 'brand.js']: script(to),
  };
  return Object.fromEntries(Object.entries(out).map(([path, bytes]) => [path, Buffer.from(bytes)]));
}
