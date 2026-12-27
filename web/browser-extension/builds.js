import {brand} from '../shared-assets/brand/brand.js';

// What each browser's download holds, as published name -> source file in this folder. The
// background, page driver and manifest are per browser; everything else is shared. Used by the
// install page (zipped in the browser) and by build.mjs (zipped on disk, for signing).
const SHARED = ['core.js', 'guard.js', 'look.js', 'link.js', 'overlay.js', 'probe.js', 'settle.js', 'popup.html', 'popup.js', 'confirm.html', 'confirm.js', 'chat.html', 'chat.js'];
const same = names => Object.fromEntries(names.map(name => [name, name]));
// The logo files come from the top-level brand/ folder.
const ICONS = Object.fromEntries([16, 32, 48, 128].map(size => [`icon-${size}.png`, `../shared-assets/brand/extension-icon-${size}.png`]));

// The product name everywhere in the packed files. The sources say WebAgent as a placeholder,
// replaced by the brand's name (docs/browser-extension.md, Renaming).
export const NAME = brand.name;
export function packed(source, bytes, name = NAME) {
  if (name === 'WebAgent' || !/\.(js|json|html)$/.test(source)) return bytes;
  return new TextEncoder().encode(new TextDecoder().decode(bytes).replaceAll('WebAgent', name));
}

export const BUILDS = {
  chrome: {
    // Chrome loads an unzipped folder, so the files sit in one.
    archive: 'webagent-browser-extension.zip', folder: 'webagent-browser-extension/',
    files: {'manifest.json': 'manifest.chrome.json', ...same(['background.chrome.js', 'driver-cdp.js', ...SHARED]), ...ICONS},
  },
  firefox: {
    // Firefox installs the archive itself, with the manifest at its root.
    archive: 'webagent-browser-extension-firefox.xpi', folder: '',
    files: {'manifest.json': 'manifest.firefox.json', ...same(['background.firefox.js', 'driver-dom.js', 'page.js', 'dialogs.js', ...SHARED]), ...ICONS},
  },
};
