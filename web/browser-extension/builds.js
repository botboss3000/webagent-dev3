import {brand} from '../shared-assets/brand/brand.js';

// What each browser's download holds, as published name -> source file in this folder. The
// background, page driver and manifest are per browser; everything else is shared. Used by the
// install page (zipped in the browser) and by build.mjs (zipped on disk, for signing).
const SHARED = ['core.js', 'guard.js', 'draft.js', 'look.js', 'link.js', 'secret.js', 'signin-look.js', 'overlay.js', 'probe.js', 'describe.js', 'testing.js', 'settle.js', 'popup.html', 'popup.js', 'confirm.html', 'confirm.js', 'chat.html', 'chat.js'];
const same = names => Object.fromEntries(names.map(name => [name, name]));
// The logo files come from the top-level brand/ folder.
// The sign-in rules come from the browser inside the app; packed() changes their address in sign-ins.js.
const RULES = {'sign-ins.js': 'sign-ins.js', 'signin.js': '../pages/agent/browser/signin.js', 'agent-rules.js': '../pages/agent/browser/agent-rules.js'};
const ICONS = Object.fromEntries([16, 32, 48, 128].map(size => [`icon-${size}.png`, `../shared-assets/brand/extension-icon-${size}.png`]));

// The product name and web addresses everywhere in the packed files. The sources hold WebAgent's as
// placeholders, replaced by the brand's (docs/browser-extension.md, Renaming).
export const NAME = brand.name;
export function packed(source, bytes, name = NAME, {app, site} = brand) {
  if (!/\.(js|json|html)$/.test(source)) return bytes;
  // Without the brand file the addresses would be written as "undefined" (an extension the
  // browser refuses to load): stop instead.
  const missing = Object.entries({name, app, site}).filter(([, value]) => typeof value !== 'string' || !value).map(([key]) => key);
  if (missing.length) throw new Error(`The brand values ${missing.join(', ')} are missing: the build needs ../shared-assets/brand/brand.js beside this folder`);
  const text = new TextDecoder().decode(bytes);
  const made = text.replace(/(https|wss)(:\/\/)(dev\.)?webagent\.live/g, (_, scheme, _mark, dev) => (dev ? app : site).replace(/^https/, scheme)).replaceAll('WebAgent', () => name)
    .replaceAll("'../pages/agent/browser/", "'./");
  return made === text ? bytes : new TextEncoder().encode(made);
}

export const BUILDS = {
  chrome: {
    // Chrome loads an unzipped folder, so the files sit in one.
    archive: 'webagent-browser-extension.zip', folder: 'webagent-browser-extension/',
    files: {'manifest.json': 'manifest.chrome.json', ...same(['background.chrome.js', 'driver-cdp.js', ...SHARED]), ...RULES, ...ICONS},
  },
  firefox: {
    // Firefox installs the archive itself, with the manifest at its root.
    archive: 'webagent-browser-extension-firefox.xpi', folder: '',
    files: {'manifest.json': 'manifest.firefox.json', ...same(['background.firefox.js', 'driver-dom.js', 'page.js', 'dialogs.js', ...SHARED]), ...RULES, ...ICONS},
  },
};
