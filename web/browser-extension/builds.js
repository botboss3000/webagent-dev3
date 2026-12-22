// What each browser's download holds, as published name -> source file in this folder. The
// background, page driver and manifest are per browser; everything else is shared. Used by the
// install page (zipped in the browser) and by build.mjs (zipped on disk, for signing).
const SHARED = ['core.js', 'guard.js', 'look.js', 'link.js', 'overlay.js', 'popup.html', 'popup.js', 'confirm.html', 'confirm.js', 'chat.html', 'chat.js'];
const same = names => Object.fromEntries(names.map(name => [name, name]));

export const BUILDS = {
  chrome: {
    // Chrome loads an unzipped folder, so the files sit in one.
    archive: 'webagent-browser-extension.zip', folder: 'webagent-browser-extension/',
    files: {'manifest.json': 'manifest.chrome.json', ...same(['background.chrome.js', 'driver-cdp.js', ...SHARED])},
  },
  firefox: {
    // Firefox installs the archive itself, with the manifest at its root.
    archive: 'webagent-browser-extension-firefox.xpi', folder: '',
    files: {'manifest.json': 'manifest.firefox.json', ...same(['background.firefox.js', 'driver-dom.js', 'page.js', ...SHARED])},
  },
};
