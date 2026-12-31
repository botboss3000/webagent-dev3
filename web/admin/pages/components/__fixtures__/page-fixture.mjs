// The Components page for browser tests: the app's own page frame and style list, read from
// web/index.html, with the page mounted where the shell mounts it. No list of styles is kept here,
// so a sample looks in a test as it does in the app.

import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { layOver } from '../../../../components/appearance/appearance-model.js';

const WEB = fileURLToPath(new URL('../../../..', import.meta.url));

// The recipes the server answers with, copied from config/web/styles.json: the card must paint
// every recipe the config names, and the tests must not depend on the live config file.
export const STYLES_DOC = {
  styles: {
    flat: { elevation: 0 },
    raised: { fill: 'elev', elevation: 2, highlight: 'top' },
    floating: { fill: 'elev', elevation: 3, border: 'hairline', highlight: 'top' },
    glass: { fill_alpha: 0.5, backdrop: { blur_px: 8, saturate: 1.4 }, elevation: 2, bevel_px: 4 },
    glass_strong: { fill_alpha: 0.75, backdrop: { blur_px: 16, saturate: 1.2 }, elevation: 2, bevel_px: 4 },
  },
};

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
};

// The chat's settings files, resolved for a profile as the server answers them, from the Chat designer's
// saved copy of the app's values (designer-matcher.test.mjs keeps that copy in step with config/web/chat/).
const CHAT_FILES = {
  'chat-header.json': ['header'], 'chat-footer.json': ['composer', 'controls', 'chips'], 'chat-messages.json': ['bubble.user', 'bubble.agent', 'gutters'],
  'chat-widget.json': ['widget.layout', 'widget.window', 'widget.launcher'],
};
async function chatDoc(file, profile) {
  const { components } = JSON.parse(await readFile(path.join(WEB, 'pages/agent/chat-designer/matcher-inherited.json'), 'utf8'));
  return Object.assign({}, ...CHAT_FILES[file].map((name) => layOver(components[name].common, components[name][profile] || {})));
}

// The app's page without its scripts, which would start the shell, and past its loading screen.
async function frame() {
  const html = await readFile(path.join(WEB, 'index.html'), 'utf8');
  return html
    .replace(/<script\b[^>]*>[^]*?<\/script>/g, '')
    .replace(/<div id="boot-curtain"[^]*?<\/div>/, '')
    .replace(' class="is-booting"', '');
}

/** Serves web/ as the app does: { server, origin }. Of config/web/ it has the styles and the chat's settings, from copies: the UI test runner has no config/. */
export function startServer() {
  const server = createServer(async (request, response) => {
    const { pathname } = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = TYPES['.json']) => {
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    const missing = () => send(404, '{"error":"not found"}');
    if (pathname === '/api/v3/auth/me') return send(200, JSON.stringify({ is_admin: true, user_id: 'fixture', csrf_token: 'fixture' }));
    if (pathname === '/fixture.html') return send(200, await frame(), TYPES['.html']);
    if (pathname === '/config/web/styles.json') return send(200, JSON.stringify(STYLES_DOC));
    const chatFile = pathname.startsWith('/config/web/chat/') && pathname.slice('/config/web/chat/'.length);
    if (chatFile && CHAT_FILES[chatFile]) return send(200, JSON.stringify(await chatDoc(chatFile, new URL(request.url, 'http://127.0.0.1').searchParams.get('profile'))));
    // As the real server: the app's own page has one address, /app.
    if (pathname === '/web/index.html' || (!pathname.startsWith('/web/') && pathname !== '/app')) return missing();
    const file = path.join(WEB, pathname === '/app' ? 'index.html' : pathname.slice('/web/'.length));
    try {
      return send(200, await readFile(file), TYPES[path.extname(file)] || 'application/octet-stream');
    } catch {
      return missing();
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

/** Draws the page in a browser tab, in the light theme when asked. */
export async function openComponentsPage(page, origin, { light = false } = {}) {
  await page.goto(`${origin}/fixture.html`, { waitUntil: 'load' });
  if (light) await page.evaluate(() => document.body.classList.add('light-mode'));
  await page.evaluate(async () => {
    const { start } = await import('/web/admin/pages/components/page.js');
    await start(document.getElementById('page-body'));
  });
}

/** Opens one category from the list and waits for `selector` in it. */
export async function openCategory(page, id, selector = '.gallery-card') {
  await page.click(`.spl-row[data-register-for="${id}"]`);
  await page.waitForSelector(`.spl-detail:not([hidden]) ${selector}`);
}
