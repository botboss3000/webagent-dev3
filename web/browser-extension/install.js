import {BUILDS, packed} from './builds.js';
import {zip} from './zip.js';

// Each download button packs its browser's build (builds.js); the install page and zip helper
// stay behind.
for (const button of document.querySelectorAll('button[data-browser]')) {
  const build = BUILDS[button.dataset.browser];
  const status = button.parentElement.querySelector('.status');
  button.addEventListener('click', async () => {
    button.disabled = true;
    status.textContent = 'Preparing…';
    try {
      const files = await Promise.all(Object.entries(build.files).map(async ([name, source]) => {
        const response = await fetch(new URL(source, import.meta.url), {cache: 'no-store'});
        if (!response.ok) throw new Error(source + ': ' + response.status);
        return {name: build.folder + name, bytes: packed(source, new Uint8Array(await response.arrayBuffer()))};
      }));
      const link = document.createElement('a');
      link.href = URL.createObjectURL(new Blob([zip(files)], {type: 'application/zip'}));
      link.download = build.archive;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 10000);
      status.textContent = 'Downloaded.';
    } catch (error) {
      status.textContent = 'Download failed: ' + error.message;
    } finally {
      button.disabled = false;
    }
  });
}
// Open the section for the browser this page is viewed in.
const firefox = /firefox|fxios/i.test(navigator.userAgent);
document.getElementById(firefox ? 'firefox' : 'chrome').open = true;
