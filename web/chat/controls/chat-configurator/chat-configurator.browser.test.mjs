// Chat configurator in a real browser: the row, ticked targets painted live as a draft, Reset
// putting the chat back, Save sending one common-layer patch, a 409 keeping the draft, and the
// administrator-only Save to JSON line. The app's API is answered by a fake fetch in the page.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  try {
    const u = new URL(req.url, 'http://localhost').pathname;
    if (u === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
        + '<div data-chat-mount="desktop|a" data-chat-agent="a"><header class="chat-panel-head"><button data-chat-control="sidebar">S</button></header>'
        + '<section data-session="s1"><div class="chat-above-pill"><button class="chat-activity-bar">A</button></div><footer id="composer"><div class="composer-surface" style="padding: 4px"><textarea class="composer-input"></textarea><button class="composer-btn composer-btn-send">Go</button></div></footer></section></div>'
        + '<main id="host" style="width:300px"></main>');
      return;
    }
    if (u === '/config/web/styles.json') { res.setHeader('content-type', 'application/json'); res.end(await fs.readFile(path.join(root, 'config/web/styles.json'))); return; }
    const file = path.resolve(root, '.' + u);
    if (!file.startsWith(path.join(root, 'web') + '/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const admin of [true, false]) {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addInitScript((isAdmin) => {
      const real = window.fetch.bind(window);
      window.patches = [];
      window.conflictNext = false;
      const doc = (revision) => ({ agent_id: 'a', revision, overlay: {}, warnings: [], effective: { styles: {}, components: { composer: { common: { surface: { style: 'flat', fill: 'page' } } }, controls: { common: { controls: {} } }, header: { common: { controls: {} } } } } });
      const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
      window.fetch = async (url, init = {}) => {
        const target = String(url);
        if (target.startsWith('/api/v3/auth/me')) return json({ is_admin: isAdmin, csrf_token: 't' });
        if (target.startsWith('/config/web/chat/chat-session.json')) return json({ configurator: { save_to_json: true } });
        if (target === '/api/v3/sessions') { window.chats = (window.chats || 0) + 1; return json({ id: 'new-chat' }); }
        if (target === '/api/v3/sessions/new-chat/messages') { window.prompt = JSON.parse(init.body).text; return json({ ok: true }); }
        if (target.startsWith('/api/v3/agents/a/chat-config/web')) {
          if (init.method === 'PATCH') {
            if (window.conflictNext) { window.conflictNext = false; return json({ error: 'revision moved' }, 409); }
            window.patches.push(JSON.parse(init.body));
            return json(doc(2));
          }
          return json(doc(1));
        }
        return real(url, init);
      };
    }, admin);
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const result = await page.evaluate(async () => {
      const { panelItem } = await import('/web/chat/controls/chat-configurator/chat-configurator.js');
      const host = document.getElementById('host');
      const context = { surface: document.querySelector('[data-session]'), push: (title, body) => host.replaceChildren(body) };
      const row = await panelItem(context);
      row.click();
      await new Promise((resolve) => setTimeout(resolve, 50));
      const composer = document.querySelector('.composer-surface');
      const send = document.querySelector('.composer-btn-send');
      const box = (id) => host.querySelector(`[data-target="${id}"]`);
      const lever = (name, value) => {
        const input = host.querySelector(`[data-lever="${name}"]`);
        if (input.type === 'range') {
          input.value = value;
          input.dispatchEvent(new Event('input', { bubbles: true }));
          return;
        }
        // A choice lever is the app's dropdown over a native select: its value and change event.
        input.value = value;
        input.dispatchEvent(new Event('change', { bubbles: true }));
      };
      const settle = () => new Promise((resolve) => setTimeout(resolve, 80));
      // Pressing a choice lever opens the app's own floating list, not the device picker.
      const border = host.querySelector('[data-lever="border"]');
      border.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 }));
      const listed = document.querySelectorAll('.ctl-select-panel [role="option"]').length;
      document.querySelector('.ctl-select-panel [role="option"]:nth-child(3)').click();
      const out = { listed, picked: border.value, backButtons: host.querySelectorAll('.chat-options-back').length, label: row.textContent, lastLocked: box('composer').disabled, saveToJson: Boolean(host.querySelector('.cpp-actions .cpp-option')) };
      box('controls').checked = true;
      box('controls').dispatchEvent(new Event('change'));
      lever('border', 'strong');
      await settle();
      out.borderShown = host.querySelector('[data-lever="border"]').value;
      out.draft = { composer: composer.dataset.surface, send: send.dataset.surface, padding: composer.style.padding };
      host.querySelector('.cpp-reset').click();
      await settle();
      out.reset = { style: composer.getAttribute('style'), surface: composer.dataset.surface ?? null };
      lever('fill', 'none');
      window.conflictNext = true;
      host.querySelector('.cpp-save').click();
      await settle();
      out.conflict = host.querySelector('.chat-configurator-status').textContent;
      host.querySelector('.cpp-save').click();
      await settle();
      out.patch = window.patches[0];
      out.saved = host.querySelector('.chat-configurator-status').textContent;
      box('header').checked = true;
      box('header').dispatchEvent(new Event('change'));
      lever('elevation', '3');
      await settle();
      out.chipPainted = document.querySelector('.chat-activity-bar').dataset.surface;
      host.querySelector('.cpp-save').click();
      await settle();
      out.misc = window.patches[1]?.patch;
      const json = host.querySelector('.cpp-actions .cpp-option input');
      if (json) {
        json.checked = true;
        lever('elevation', '1');
        host.querySelector('.cpp-save').click();
        await settle();
        out.toJson = { status: host.querySelector('.chat-configurator-status').textContent, chats: window.chats, patches: window.patches.length, prompt: window.prompt, link: host.querySelector('.chat-configurator-status a')?.getAttribute('href') };
      }
      return out;
    });
    assert.equal(result.label.includes('Chat configurator'), true);
    assert.equal(result.listed, 4, 'the border dropdown lists its four choices');
    assert.equal(result.picked, 'hairline', 'a pick sets the lever');
    assert.equal(result.backButtons, 0, 'no Back buttons');
    assert.equal(result.lastLocked, true, 'the only ticked target cannot be unticked');
    assert.equal(result.saveToJson, admin, 'Save to JSON shows for administrators only');
    assert.ok(result.draft.composer && result.draft.send, 'both ticked targets are painted');
    assert.equal(result.borderShown, 'strong', 'the row shows the picked value');
    assert.equal(result.draft.padding, '4px', 'the chat\'s own padding survives the paint');
    assert.deepEqual(result.reset, { style: 'padding: 4px', surface: null }, 'Reset puts the chat back');
    assert.match(result.conflict, /changed somewhere else/);
    assert.equal(result.patch.expected_revision, 1);
    assert.deepEqual(result.patch.patch.composer.common.surface.fill, { $none: true });
    assert.deepEqual(Object.keys(result.patch.patch.controls.common.controls).sort(), ['input', 'send']);
    assert.equal(result.patch.patch.header, undefined, 'an unticked target is not saved');
    assert.match(result.saved, /Saved/);
    assert.ok(result.chipPainted, 'Misc controls paints the chips above the composer');
    assert.equal(result.misc.chips.common.chips.surface.elevation, 3, 'Misc saves the chips surface');
    assert.deepEqual(Object.keys(result.misc.header.common.controls), ['sidebar']);
    if (admin) {
      assert.equal(result.toJson.chats, 1, 'Save to JSON starts one chat: ' + result.toJson.status);
      assert.equal(result.toJson.patches, 2, 'Save to JSON leaves the agent overlay alone');
      assert.equal(result.toJson.link, '/app?session_id=new-chat');
      for (const location of ['chat-footer.json /common/surface', 'chat-footer.json /common/controls/send/surface', 'chat-header.json /common/controls/sidebar/surface', 'chat-footer.json /common/chips/surface']) {
        assert.ok(result.toJson.prompt.includes(location), `the prompt names ${location}`);
      }
      assert.ok(result.toJson.prompt.includes('"elevation":1') && result.toJson.prompt.includes('build_work begin'));
    }
    assert.deepEqual(errors, []);
    await page.close();
  }
  console.log('chat-configurator browser test passed');
} finally {
  await browser?.close();
  server.close();
}
