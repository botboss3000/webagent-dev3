// File Manager, moved from legacy main-panel/Administrator/app/pages/file-manager/ (its old
// page.js is now files-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { startView, resetExplorerForRemount } from './files-page.js';

export const meta = { title: 'File Manager', legacyIds: ['tab-app', 'app-files-page'], fullBleed: true };

// Signed in again in this page (shell/sign-in-again.js).
window.addEventListener('v3-csrf-changed', (event) => { window.__v3FilesCsrf = event.detail.token; });

export async function start(mount) {
  const me = await fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' }).then((r) => r.json());
  const probe = await fetch('/api/v3/file-manager', {
    method: 'POST', credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token },
    body: JSON.stringify({ action: 'tree', path: '' }),
  });
  if (!probe.ok) throw Error('the File Manager backend is not ready (' + probe.status + ')');
  await mountPageAssets(mount, import.meta.url, { html: 'files.html', css: ['files.css', '../../../shared-assets/shared/css/markdown.css'] });
  // files-page.js reads these globals for its requests, as it does under the old App page.
  window.__v3FilesCsrf = me.csrf_token;
  window.__v3FilesAdmin = true;
  resetExplorerForRemount();
  await startView();
}
