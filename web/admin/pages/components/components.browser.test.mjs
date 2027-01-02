// Browser fixture for the administrator Components page: the category list must offer the
// three groups of components and the chat's parts, and each row must open a subpage with that category's specimens.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { components, chatComponents } from '../../../components/components.js';
import { STYLES_DOC, openCategory, openComponentsPage, startServer } from './__fixtures__/page-fixture.mjs';

// The cards come from the inventory itself, so adding a component needs no edit here; the page
// draws the surface styles card on top of it.
const CARDS = [...components, ...chatComponents].map(({ id }) => id).concat('surface-styles').sort();
const STYLES = Object.keys(STYLES_DOC.styles);
// The buttons and fields a chat can hold, by the names its settings use. `session-shelf` is an old name of
// `session-button`, kept for saved settings.
const REGISTRY = await readFile(new URL('../../../chat/controls/registry.js', import.meta.url), 'utf8');
const CONTROLS = [...REGISTRY.matchAll(/^ {2}'?([a-z-]+)'?: \(\) => import\(/gm)].map(([, id]) => id).filter((id) => id !== 'session-shelf');

test('the Components page opens each category as its own subpage', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    for (const [width, light] of [[1280, false], [1280, true], [390, false], [390, true]]) {
      const context = await browser.newContext({
        viewport: { width, height: width === 390 ? 844 : 900 },
        hasTouch: width === 390,
        isMobile: width === 390,
      });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);

      await openComponentsPage(page, origin, { light });

      const rows = await page.$$eval('.spl-row[data-register-for]', (nodes) => nodes.map((node) => ({
        id: node.dataset.registerFor,
        title: node.querySelector('.spl-title')?.textContent,
        hint: node.querySelector('.spl-hint')?.textContent,
      })));
      assert.deepEqual(rows.map((row) => row.id), ['blocks', 'features', 'behaviours', 'chat-controls', 'chat-panels', 'notifications', 'sign-in', 'outside-agents'], `eight categories at ${width}px`);
      assert.deepEqual(rows.map((row) => row.title), ['Building blocks', 'Full features', 'Behaviours', 'Chat controls and elements', 'Chat action panels', 'Notifications', 'Sign-in & restricted access', 'Connecting outside agents'], 'the rows name the kinds of feature');
      assert.match(rows[0].hint, /^\d+ parts every page/, 'the building blocks row counts its cards');
      assert.match(rows[3].hint, /^\d+ composer, header and message parts/, 'the chat controls row counts its cards');

      const open = (id, selector) => openCategory(page, id, selector);
      // The app's frame hides what sticks out sideways, so each box from the samples up to the frame is
      // measured. The opening slide widens them for a moment, so the check waits for them to settle.
      const tooWide = () => {
        const found = [];
        const start = document.querySelector('.spl-detail:not([hidden]) .gallery-grid') || document.querySelector('.spl-menu');
        for (let box = start; box; box = box.parentElement) {
          if (box.scrollWidth > box.clientWidth + 1) found.push(`${box.id || box.className || box.tagName} ${box.scrollWidth} in ${box.clientWidth}`);
        }
        return found;
      };
      const fits = async (where) => {
        await page.waitForFunction(`(${tooWide})().length === 0`, null, { timeout: 4000 }).catch(() => {});
        assert.deepEqual(await page.evaluate(tooWide), [], `${where} fits at ${width}px`);
      };
      const back = async () => {
        await fits(await page.$eval('.spl-detail-body .gallery-grid', (grid) => grid.parentElement.className));
        await broken('the open category');
        await page.click('.spl-back');
        await page.waitForFunction(() => document.querySelector('.spl-detail')?.hidden === true);
      };

      // Every category's specimens are mounted before the list is drawn.
      const mounted = () => page.$$eval('.spl-anchors .gallery-card', (nodes) => nodes.map((node) => node.dataset.component).sort());
      assert.deepEqual(await mounted(), CARDS, 'every component and chat part has its card');
      const gaps = await page.evaluate(async ({ cards, controls }) => {
        const { hasSample } = await import('/web/admin/pages/components/samples.js');
        const { alsoCovers } = await import('/web/admin/pages/components/chat-parts.js');
        const shown = new Set(cards.flatMap((id) => [id, ...alsoCovers(id)]));
        return { sample: cards.filter((id) => !hasSample(id)), card: controls.filter((id) => !shown.has(id)) };
      }, { cards: [...components, ...chatComponents].map(({ id }) => id), controls: CONTROLS });
      assert.ok(CONTROLS.length > 30, `the chat's controls are read from its registry (${CONTROLS.length})`);
      assert.deepEqual(gaps.sample, [], 'every card has a sample: add it to samples.js or chat-parts.js');
      assert.deepEqual(gaps.card, [], 'every chat control has a card: add it to chatComponents in components.js, with its sample in chat-parts.js');
      // A sample that breaks while drawing marks its card, in whichever category is open.
      const broken = async (where) => assert.deepEqual(await page.$$eval('[data-sample-failed]', (nodes) => nodes.map((node) => `${node.closest('[data-component]')?.dataset.component}: ${node.dataset.sampleFailed}`)), [], `every sample of ${where} draws at ${width}px`);

      // The page's own field sits above the list; the page-search specimen card draws another one.
      assert.equal(await page.$$eval('.gallery-page > .page-search', (nodes) => nodes.length), 1, 'the page has one search field above the list');
      const searchState = () => page.evaluate(() => {
        const results = document.querySelector('.gallery-page > .page-search-results');
        const list = document.querySelector('.gallery-page > .spl-shell');
        const cards = [...(results?.querySelectorAll('.page-search-matches > *') || [])];
        return {
          hidden: results?.hidden ?? null,
          status: results?.querySelector('.page-search-status')?.textContent || '',
          matches: cards.map((node) => node.dataset.component || node.dataset.panel || ''),
          moved: cards.length,
          listHidden: list?.hasAttribute('data-search-hidden') ?? null,
        };
      });

      let found = await searchState();
      assert.equal(found.listHidden, false, 'the category list shows with no query');
      assert.equal(found.moved, 0, 'no card is a result before a query');

      await page.fill('.gallery-page > .page-search .search-field-input', 'zzz-no-such-component');
      found = await searchState();
      assert.equal(found.hidden, false, 'the result area shows while a query is present');
      assert.equal(found.moved, 0, 'a query matching nothing shows no container');
      assert.equal(found.status, 'No results for "zzz-no-such-component"', 'the field reports that nothing matched');
      assert.equal(found.listHidden, true, 'the category list steps aside while results show');

      await page.fill('.gallery-page > .page-search .search-field-input', 'Subpage');
      found = await searchState();
      assert.ok(found.matches.includes('subpage-list'), 'the matching card itself is shown as the result');
      assert.ok(found.matches.every((id) => id), 'every result is a card or panel, not a category row');

      await page.fill('.gallery-page > .page-search .search-field-input', '');
      found = await searchState();
      assert.equal(found.hidden, true, 'clearing closes the results');
      assert.equal(found.moved, 0, 'clearing empties the result list');
      assert.equal(found.listHidden, false, 'clearing shows the category list again');
      assert.deepEqual(await mounted(), CARDS, 'every card returns to where it was mounted');

      // A back press inside the 220ms slide is honoured when it ends, not dropped.
      await page.evaluate(() => {
        document.querySelector('.spl-row[data-register-for="chat-controls"]').click();
        document.querySelector('.spl-back').click();
      });
      await page.waitForFunction(() => document.querySelector('.spl-detail')?.hidden === true);
      assert.equal(await page.$eval('.spl-menu', (menu) => menu.hidden), false, 'the list returns after a back press inside the opening slide');

      // Building blocks: the standard ones by name; a finished piece built on one is a feature.
      await open('blocks', '.gallery-card');
      const blocks = await page.$$eval('.spl-detail-body .gallery-grid > *', (nodes) => nodes.map((node) => node.dataset.component || 'heading'));
      for (const id of ['card', 'list', 'popover', 'config-controls', 'search-field']) assert.ok(blocks.includes(id), id + ' is a building block');
      assert.ok(!blocks.includes('session-menu') && !blocks.includes('heading'), 'nothing waits to be merged');
      const block = (id) => page.locator(`.spl-detail-body .gallery-card[data-component="${id}"]`);
      assert.match(await block('button').innerText(), /Options: Outlined, primary/);
      // Where each is used comes from the app's own files once the cards are in view.
      await block('popover').locator('.gallery-places').waitFor();
      const chat = block('popover').locator('.gallery-places a', { hasText: 'Chat' }).first();
      assert.equal(await chat.getAttribute('href'), '/app#/chat', 'a part of the app links to itself');
      const popoverUse = await page.locator('.spl-detail:not([hidden]) [data-component="popover"]').innerText();
      assert.match(popoverUse, /Agent settings/, 'pages reached only from the app\'s own page are counted');
      assert.doesNotMatch(popoverUse, /may be incomplete/, 'every starting page is read');
      await block('popover').locator('.gallery-files summary').click();
      assert.match(await block('popover').locator('.gallery-files').innerText(), /web\/chat\/controls\/mode\/mode\.js/, 'the files are listed');
      assert.equal(await page.locator('.spl-detail-body').getByText('checking the app…').count(), 0, 'every card is filled in');

      // The config-rows specimen shows one live form whose options are toggled by the switches above it.
      const configCard = page.locator('.gallery-card[data-component="config-rows"]');
      await configCard.locator('.g-config-demo .list').waitFor();
      assert.equal(await configCard.locator('.g-config-option').count(), 4, `four form option switches at ${width}px`);
      for (const key of ['showDirty', 'showSaved', 'hover', 'bordered']) {
        assert.equal(await configCard.locator(`.g-config-option[data-option="${key}"] input`).isChecked(), true, `${key} starts on`);
      }
      assert.equal(await configCard.locator('.g-config-demo .list').count(), 1, 'the demo form starts as a bordered list');
      assert.equal(await configCard.locator('.g-config-demo .cfr-stage').count(), 0, 'the demo form does not start on a plain stage');
      assert.equal(await configCard.locator('.g-config-demo .cfr-no-hover').count(), 0, 'demo rows highlight on hover by default');
      const demoInput = configCard.locator('.g-config-demo input[aria-label="Display name"]');
      await demoInput.fill('Changed');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), 'Unsaved changes', 'the dirty note shows by default');
      await configCard.locator('.g-config-option[data-option="showDirty"]').click();
      assert.equal(await configCard.locator('.g-config-option[data-option="showDirty"] input').isChecked(), false, 'the dirty-note switch turns off');
      await demoInput.fill('Changed again');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), '', 'the dirty note can be hidden');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-bar .btn-primary').isDisabled(), false, 'Save stays ready with the dirty note hidden');
      await configCard.locator('.g-config-option[data-option="showSaved"]').click();
      await demoInput.fill('Changed once more');
      const demoSave = configCard.locator('.g-config-demo .cfr-form-bar .btn-primary');
      await demoSave.click();
      await page.waitForFunction((button) => button.disabled, await demoSave.elementHandle());
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), '', 'the saved text can be hidden');
      await configCard.locator('.g-config-option[data-option="bordered"]').click();
      assert.equal(await configCard.locator('.g-config-demo .cfr-stage').count(), 1, 'the form rows move onto a plain stage');
      assert.equal(await configCard.locator('.g-config-demo .list').count(), 0, 'the bordered list is gone');
      await configCard.locator('.g-config-option[data-option="hover"]').click();
      assert.equal(await configCard.locator('.g-config-demo .cfr-no-hover').count(), 2, 'both demo rows turn row hover off');
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/blocks-${width}-${light ? 'light' : 'dark'}.png` });
      // The choices over a sample redraw it.
      const picture = block('agent-avatar').locator('.g-stage .agent-placeholder-avatar').first();
      const small = (await picture.boundingBox()).width;
      await block('agent-avatar').locator('[data-option="size"] select').selectOption({ index: 2 });
      await page.waitForFunction(([card, was]) => card.querySelector('.g-stage .agent-placeholder-avatar')?.getBoundingClientRect().width > was, [await block('agent-avatar').elementHandle(), small]);
      await back();
      await open('features', '.gallery-card[data-component="models"]');
      await back();
      await open('behaviours', '.gallery-card[data-component="press"]');
      await back();

      // Chat controls and elements get their own subpage.
      await open('chat-controls', '.gallery-card');
      const controls = await page.$$eval('.spl-detail-body .gallery-card', (nodes) => nodes.map((node) => node.dataset.component));
      assert.ok(controls.includes('send') && controls.includes('typing-ellipsis'), 'the chat control cards are in their own subpage');

      // Every chat sample draws: none says it needs the running chat.
      await page.waitForFunction(() => {
        const bodies = [...document.querySelectorAll('.spl-detail-body .gallery-card .gallery-body')];
        return bodies.length > 0 && bodies.every((body) => body.childElementCount > 0);
      }, null, { timeout: 15000 });
      const chatSamples = await page.$$eval('.spl-detail-body .gallery-card', (nodes) => nodes.map((node) => ({
        id: node.dataset.component,
        text: node.textContent,
      })));
      assert.deepEqual(chatSamples.filter((sample) => /needs the running chat/.test(sample.text)).map((sample) => sample.id), [], `every chat sample draws at ${width}px`);

      // The samples leave the app around them alone: text in a sample's message box does not hide the app's own
      // corner button, and a dragged sample button stays in its card.
      const launcherCard = page.locator('.spl-detail-body .gallery-card[data-component="launcher"]');
      const sampleButton = launcherCard.locator('.wa-launcher-main');
      await sampleButton.scrollIntoViewIfNeeded();
      const at = await sampleButton.boundingBox();
      await page.mouse.move(at.x + 20, at.y + 20);
      await page.mouse.down();
      await page.mouse.move(at.x + 20, at.y - 120, { steps: 4 });
      await page.mouse.up();
      assert.deepEqual(await page.evaluate(() => {
        const button = Object.assign(document.createElement('div'), { className: 'wa-chat-launcher' });
        document.body.append(button);
        const field = document.querySelector('[data-chat-preview] .composer-input[placeholder]');
        const had = field.value;
        field.value = 'A draft';
        const seen = getComputedStyle(button).visibility;
        field.value = had;
        button.remove();
        return { seen, saved: Object.keys(localStorage).filter((key) => /launcher.*position/.test(key)) };
      }), { seen: 'visible', saved: [] }, `the samples change nothing outside their cards at ${width}px`);

      // A chat part offers the Chat designer's settings for it: one changes the sample, Reset undoes it.
      await page.waitForFunction(() => [...document.querySelectorAll('.spl-detail-body .gallery-card .g-part-settings')].length >= 20);
      const bubbleCard = page.locator('.spl-detail-body .gallery-card[data-component="bubble-user"]');
      const bubbleLook = () => bubbleCard.locator('.g-stage .bubble-user').first().evaluate((node) => getComputedStyle(node).backgroundColor);
      const before = await bubbleLook();
      await bubbleCard.locator('.g-part-options > summary').click();
      await bubbleCard.locator('.g-part-surface > summary').click();
      const fill = bubbleCard.locator('[data-setting$="surface.fill"] select');
      await fill.selectOption(await fill.inputValue() === 'accent' ? 'none' : 'accent');
      await page.waitForFunction(([card, was]) => {
        const bubble = card.querySelector('.g-stage .bubble-user');
        return bubble && getComputedStyle(bubble).backgroundColor !== was;
      }, [await bubbleCard.elementHandle(), before]);
      await fits('an open settings list');
      await bubbleCard.getByRole('button', { name: 'Reset options' }).click();
      await page.waitForFunction(([card, was]) => {
        const bubble = card.querySelector('.g-stage .bubble-user');
        return bubble && getComputedStyle(bubble).backgroundColor === was;
      }, [await bubbleCard.elementHandle(), before]);
      await bubbleCard.locator('.g-part-options > summary').click();

      // The Context summary card draws the ring, the Context row and the view it opens.
      const contextCard = page.locator('.spl-detail-body .gallery-card[data-component="context-summary"]');
      await contextCard.locator('.context-panel .context-bar').waitFor();
      assert.equal(await contextCard.locator('.context-ring').count(), 1, 'the context ring is drawn');
      await contextCard.locator('.composer-btn-chat-options[aria-label^="Chat options."]').waitFor();
      assert.match(await contextCard.locator('.composer-btn-chat-options').getAttribute('aria-label'), /38% of the compaction trigger/, 'the ring fills from the sample run');
      assert.match(await contextCard.locator('.chat-options-row').innerText(), /Context[\s\S]*40,000\/200,000/, 'the row shows the sample total');
      assert.ok(await contextCard.locator('.context-legend-row').count() >= 5, 'the opened view lists the sample layout');

      // The Chat Designer card draws the row a manager sees; pressing it goes nowhere.
      const chatConfigCard = page.locator('.spl-detail-body .gallery-card[data-component="chat-configurator"]');
      assert.deepEqual(await chatConfigCard.locator('.chat-options-row-label').allInnerTexts(), ['Chat Designer']);
      const pageUrl = page.url();
      const askedNow = [];
      page.on('request', (request) => { if (request.url().includes('/api/')) askedNow.push(request.url()); });
      await contextCard.locator('.chat-options-row').evaluate((node) => node.click());
      await chatConfigCard.locator('.chat-options-row').evaluate((node) => node.click());
      await page.waitForTimeout(150);
      assert.deepEqual(askedNow, [], 'pressing the samples asks the server nothing');
      assert.equal(page.url(), pageUrl, 'pressing the samples stays on the page');

      // The chat table is one of those parts: its sample draws with the chat's table frame and styles.
      assert.ok(controls.includes('table'), 'the chat table card is in its own subpage');
      await page.waitForFunction(() => {
        const frame = document.querySelector('.spl-detail-body .gallery-card[data-component="table"] .md-table-frame');
        return frame && getComputedStyle(frame).borderTopWidth === '1px';
      });
      const tableLook = await page.evaluate(() => {
        const card = document.querySelector('.spl-detail-body .gallery-card[data-component="table"]');
        const frame = card.querySelector('.md-table-frame');
        const grid = frame.querySelector('table');
        return {
          radius: getComputedStyle(frame).borderTopLeftRadius,
          fills: [getComputedStyle(frame).backgroundColor, getComputedStyle(grid).backgroundColor],
          headers: grid.querySelectorAll('th').length,
          rows: grid.querySelectorAll('tbody tr').length,
        };
      });
      assert.equal(tableLook.radius, '16px', 'the table specimen takes the default chat panel corner');
      assert.deepEqual(tableLook.fills, ['rgba(0, 0, 0, 0)', 'rgba(0, 0, 0, 0)'], 'the table specimen paints no fill of its own');
      assert.deepEqual([tableLook.headers, tableLook.rows], [2, 2], 'the table specimen shows its header and rows');

      // The surface styles card comes first and lists every recipe beside the coded default row.
      await page.waitForSelector('.spl-detail:not([hidden]) .g-surface-stage');
      const surface = await page.evaluate(() => {
        const card = document.querySelector('.spl-detail-body .gallery-card[data-component="surface-styles"]');
        const groups = [...card.querySelectorAll('.g-surface-stage > .g-surface-group:not(.g-surface-play)')];
        const play = card.querySelector('.g-surface-play');
        const rows = [...groups[1].querySelectorAll('.g-surface-row')];
        const name = (row) => row.querySelector('.g-surface-name').textContent;
        const read = () => ({
          controls: play.querySelectorAll('.cpp-control').length,
          playShapes: play.querySelectorAll('.g-surface-shape').length,
          blur: getComputedStyle(play.querySelector('.g-surface-composer')).backdropFilter,
          json: play.querySelector('.g-surface-json').textContent,
        });
        const before = read();
        const blur = play.querySelector('[data-lever="blur"]');
        blur.value = '16';
        blur.dispatchEvent(new Event('input', { bubbles: true }));
        const after = read();
        // A choice lever is the app's dropdown: pressing it opens the floating list, a pick sets it.
        const border = play.querySelector('[data-lever="border"]');
        border.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 }));
        const inline = document.querySelectorAll('.ctl-select-panel [role="option"]').length;
        document.querySelector('.ctl-select-panel [role="option"]:nth-child(4)').click();
        const choice = { inline, open: Boolean(document.querySelector('.ctl-select-panel')), shown: border.value, json: read().json.includes('"border": "strong"') };
        return {
          choice,
          first: card === document.querySelector('.spl-detail-body .gallery-card'),
          pills: [...groups[0].querySelectorAll('.g-surface-pill')].map((pill) => pill.textContent),
          rows: rows.map(name),
          shapes: rows.map((row) => row.querySelectorAll('.g-surface-shape').length),
          knobs: groups[2].querySelectorAll('.g-surface-pill').length,
          flat: getComputedStyle(groups[0].querySelector('.g-surface-pill')).backgroundColor,
          header: getComputedStyle(rows[0].querySelector('.g-surface-header')).borderRadius,
          glass: getComputedStyle(rows.find((row) => name(row) === 'glass').querySelector('.g-surface-composer')).backdropFilter,
          before,
          after,
        };
      });
      assert.equal(surface.first, true, 'the surface styles card opens the chat controls subpage');
      assert.deepEqual(surface.pills, STYLES, 'one pill per shared recipe');
      assert.deepEqual(surface.rows, ['unconfigured', ...STYLES], 'a coded default row above one row per recipe');
      assert.deepEqual(surface.shapes, surface.rows.map(() => 3), 'each row shows the composer, header and bubble shapes');
      assert.equal(surface.knobs, 16, 'eight fill tones, three borders and five elevations');
      assert.equal(surface.flat, 'rgba(0, 0, 0, 0)', 'the flat recipe paints no fill');
      assert.equal(surface.header, '22px', 'a header control circle is half the 44px stage control size');
      assert.match(surface.glass, /blur\(8px\)/, 'the glass recipe blurs what is behind it');
      assert.equal(surface.before.controls, 8, 'the playground exposes eight levers');
      assert.deepEqual(surface.choice, { inline: 4, open: false, shown: 'strong', json: true }, 'a choice lever picks from its inline list');
      assert.equal(surface.before.playShapes, 3, 'the playground previews the three shapes');
      assert.match(surface.before.blur, /blur\(8px\)/, 'the playground starts from the glass blur');
      assert.match(surface.after.blur, /blur\(16px\)/, 'moving the blur lever repaints the preview');
      assert.match(surface.after.json, /"blur_px": 16/, 'the playground shows the config it paints');
      await back();

      // Chat action panels get theirs, drawn by the chat's own panel code.
      await page.waitForSelector('.spl-anchors .gallery-panel[data-panel="mini-transcript"]', { state: 'attached' });
      await open('chat-panels', '.gallery-panel[data-panel="mini-transcript"]');
      const panels = await page.$$eval('.spl-detail-body .gallery-panel', (nodes) => nodes.map((node) => ({
        id: node.dataset.panel,
        drawn: !!node.querySelector('.chat-action, .chat-activity-panel, .v2-activity-group, .v2-activity-body, .composer-suggestion, .message-admission-status'),
        text: node.textContent,
      })));
      assert.deepEqual(panels.map((panel) => panel.id), [
        'credential', 'credential-saved', 'access', 'access-revoke', 'access-removed', 'site',
        'tool-approval', 'tool-approval-remember', 'tool-approval-repeat', 'tool-approval-locked', 'tool-approval-remote',
        'tool-approval-held', 'tool-approval-next', 'tool-approval-asked',
        'automation-approval', 'messaging-approval', 'plan-approval', 'auto-mode-approval', 'auto-mode-confirm', 'issue-report',
        'run-waiting', 'run-recovery', 'sign-in', 'repository-notice', 'send-error',
        'review-checking', 'review-refused', 'review-refused-own', 'review-failed',
        'choice', 'choice-answered', 'form', 'form-paged', 'form-answered', 'form-dismissed',
        'audit-question', 'audit-finding', 'audit-answered', 'approval-display', 'status', 'todo',
        'activity', 'help-ask', 'outside-held', 'context-remedy', 'activity-group', 'activity-group-open', 'mini-transcript',
      ], `every panel variant is in the panels subpage at ${width}px`);
      // Dismiss stands beside the question, never over its words.
      const covered = await page.$$eval('.gallery-panel .v3-reply-dismiss:not([hidden])', (buttons) => buttons.filter((button) => {
        const question = button.closest('.message-content').querySelector('.v3-reply-prompt, .v3-reply-field:not([hidden]) > .v3-reply-q');
        const words = document.createRange();
        words.selectNodeContents(question);
        const box = button.getBoundingClientRect();
        return [...words.getClientRects()].some((line) => line.right > box.left && line.bottom > box.top && line.top < box.bottom);
      }).map((button) => button.closest('.gallery-panel').dataset.panel));
      assert.deepEqual(covered, [], `no question runs under its Dismiss button at ${width}px`);
      // A notice takes its colours from a real chat, never from an example that stands before it.
      const notice = await page.evaluate(async () => {
        const { showNotification } = await import('/web/chat/core/chat-action-panel.js');
        const example = Object.assign(document.createElement('div'), { innerHTML: '<div data-chat-mount style="--bg-0: red"></div>' });
        example.dataset.chatPreview = '1';
        document.body.prepend(example);
        showNotification({ key: 'fixture', title: 'Saved', timeout: 0 });
        const host = document.querySelector('[data-notification-key="fixture"]').parentElement;
        const colour = host.style.getPropertyValue('--bg-0');
        host.remove();
        example.remove();
        return colour;
      });
      assert.notEqual(notice.trim(), 'red', 'a notice leaves an example’s colours alone');
      for (const panel of panels) assert.ok(panel.drawn && !/needs the running chat/.test(panel.text), `${panel.id} draws`);
      const refused = await page.$eval('.gallery-panel[data-panel="review-refused-own"] .message-admission-status', (node) => ({ text: node.textContent, border: getComputedStyle(node).borderTopWidth }));
      assert.deepEqual(refused, { text: 'We can only help with questions about our shop.', border: '1px' }, 'a refusal shows the owner’s text as the chat’s own card');
      assert.equal(await page.locator('.gallery-panel[data-panel="review-failed"] .message-admission-retry').count(), 1, 'a failed review offers Try again');
      const toolRows = await page.$eval('.gallery-panel[data-panel="activity"] .chat-activity-panel', (node) => node.childElementCount);
      assert.equal(toolRows, 3, 'the activity panel lists its three sample tool calls');
      const group = await page.$eval('.gallery-panel[data-panel="activity-group"] .v2-activity-group', (node) => ({ open: node.open, label: node.querySelector('.tc-head-label')?.textContent || '' }));
      assert.equal(group.open, false, 'the counter summary specimen stays closed');
      assert.match(group.label, /3/, `the counter summary counts the three tool calls (${group.label})`);
      const opened = await page.$eval('.gallery-panel[data-panel="activity-group-open"] .v2-activity-body', (node) => !node.hidden && node.childElementCount > 0);
      assert.ok(opened, 'the opened group shows its mini transcript rows');
      const mini = await page.$eval('.gallery-panel[data-panel="mini-transcript"] .v2-activity-body', (node) => !node.hidden && node.childElementCount > 0);
      assert.ok(mini, 'the mini transcript shows its rows');
      await back();

      // Every kind of notification, as the app's card and on each device.
      await open('notifications', '.notice-pop');
      const { KINDS } = await page.evaluate(async () => ({ KINDS: Object.entries((await import('/web/admin/pages/components/notifications-demo.js')).KINDS).map(([id, kind]) => ({ id, name: kind.name, title: kind.says[0], buttons: kind.buttons })) }));
      const popUp = page.locator('.gallery-panel[data-panel="notification-card"]');
      const device = page.locator('.gallery-panel[data-panel="notification-device"]');
      const choose = (panel, key, option) => panel.locator(`[data-option="${key}"] select`).selectOption(option);
      for (const { id, title, buttons } of KINDS) {
        await choose(popUp, 'kind', id);
        await popUp.locator('.g-stage:not(.is-drawing) .notice-pop').waitFor();
        await choose(device, 'kind', id);
        await device.locator('.g-stage:not(.is-drawing) strong', { hasText: title }).waitFor();
        assert.deepEqual(await device.locator('.g-stage:not(.is-drawing) .g-device-buttons span').allInnerTexts(), buttons, `${id}: the buttons a device shows`);
        await fits(`notification ${id}`);
      }
      await choose(popUp, 'kind', 'approval');
      await popUp.getByRole('button', { name: 'Approve', exact: true }).waitFor();
      if (process.env.SHOTS) { await choose(device, 'kind', 'approval'); await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/notices-${width}-${light ? 'light' : 'dark'}.png` }); }
      await popUp.getByRole('button', { name: 'Approve', exact: true }).click();
      await popUp.getByText('Put away.').waitFor();
      await choose(device, 'device', 'iphone');
      await device.getByText('An iPhone shows no buttons here.').waitFor();
      await back();

      const asked = [];
      page.on('request', (request) => { if (request.url().includes('/api/')) asked.push(request.url()); });
      // Every sign-in screen in every state: drawn by the app's own files, out of reach, and unseen by the
      // code that looks for the real one.
      await open('sign-in', '.gallery-panel[data-panel="first-setup"] .g-screen');
      const screens = { 'signed-out': /You were signed out/, restricted: /Sign in/, 'second-step': /Enter your code/, 'new-password': /Choose a new password/,
        invitation: /Ann invites you to a chat with Basil & Ember/, 'website-connect': /wants to use Basil & Ember as bo/, 'first-setup': /Create your admin account/ };
      for (const [id, words] of Object.entries(screens)) {
        const panel = page.locator(`.gallery-panel[data-panel="${id}"]`);
        const states = await panel.locator('select option').evaluateAll((options) => options.map((option) => option.value));
        for (const state of states.length ? states : ['']) {
          if (state) await panel.locator('select').selectOption(state);
          const shown = panel.locator(state ? '.g-stage:not(.is-drawing) .g-screen' : '.g-screen');
          await page.waitForFunction(([id, state]) => {
            const stages = [...document.querySelectorAll(`.gallery-panel[data-panel="${id}"] .g-screen`)];
            return stages.length === 1 && !stages[0].closest('.is-drawing') && stages[0].shadowRoot.querySelector('body').childElementCount && (!state || document.querySelector(`.gallery-panel[data-panel="${id}"] select`).value === state);
          }, [id, state], { timeout: 20000 });
          const seen = await shown.evaluate((host) => ({ inert: host.inert, text: host.shadowRoot.querySelector('body').innerText, wide: host.scrollWidth - host.clientWidth,
            cut: [...host.shadowRoot.querySelectorAll('.private-access-card, .setup-box, .join-card, [role=dialog] > div')].some((card) => { const [a, b] = [card.getBoundingClientRect(), host.getBoundingClientRect()]; return a.top < b.top || a.bottom > b.bottom || a.left < b.left + 8 || a.right > b.right - 8; }) }));
          if (state === '0' || !state) assert.match(seen.text, words, id);
          assert.equal(seen.cut, false, `${id} ${state}: the whole card shows at ${width}px`);
          assert.ok(seen.inert && seen.text.trim() && seen.wide <= 1, `${id} ${state}: drawn, out of reach and not too wide (${seen.wide}px)`);
          if (process.env.SHOTS && (width === 390) === !light) await panel.screenshot({ path: `${process.env.SHOTS}/gallery-${id}-${state || 0}-${width}.png` });
        }
      }
      assert.equal(await page.evaluate(() => document.querySelectorAll('#app-restricted-overlay, #login-form, [aria-labelledby="email-link-title"]').length), 0);
      assert.equal(await page.locator('[data-sample-failed]').count(), 0);
      await fits('sign-in screens');
      await back();

      // The page where a person connects an outside agent: the whole way, asked of the samples only.
      await open('outside-agents', '.connect h1');
      const demo = page.locator('.gallery-panel[data-panel="connect"]');
      assert.equal(await demo.locator('.connect h1').innerText(), 'Connect claude.ai to Basil & Ember');
      if (process.env.SHOTS) { await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/components-${width}-${light ? 'light' : 'dark'}.png` }); }
      await demo.getByRole('button', { name: 'Continue as visitor' }).click();
      await demo.getByText('You are connected as a visitor').waitFor();
      await demo.getByRole('button', { name: 'Both ways open' }).click();
      await demo.getByLabel('Username').fill('admin');
      await demo.getByLabel('Password', { exact: true }).fill('sample');
      await demo.getByRole('button', { name: 'Sign in', exact: true }).click();
      await demo.getByText('Signed in as admin').waitFor();
      await demo.getByRole('button', { name: 'Allow' }).click();
      await demo.getByText('You are connected as admin').waitFor();
      await demo.getByRole('button', { name: 'Unverified app' }).click();
      await demo.getByText('We could not verify this app.').waitFor();

      // The page behind an assistant's link, in every state it can be in.
      const needs = page.locator('.gallery-panel[data-panel="needs-you"]');
      for (const [state, title, control] of [['Question', 'claude.ai needs you', 'Submit'], ['Form', 'claude.ai needs you', 'Submit'], ['Approval', 'claude.ai needs you', 'Approve'],
        ['Credential', 'claude.ai needs you', 'Save'], ['GitHub access', 'claude.ai needs you', ''], ['Website', 'claude.ai needs you', ''], ['After Stop', 'claude.ai needs you', 'Let claude.ai continue'],
        ['Unverified app', 'An app needs you', 'Save'], ['Signed out', 'An assistant you connected needs you', 'Sign in'], ['Used link', 'This link was already used', '']]) {
        await needs.getByRole('button', { name: state, exact: true }).click();
        await needs.getByRole('heading', { name: title, exact: true }).waitFor();
        if (control) await needs.locator('.connect').getByRole('button', { name: control, exact: true }).waitFor();
        const wide = await needs.locator('.connect').evaluate((demo) => [demo, ...demo.querySelectorAll('.chat-action, .chat-action-actions')]
          .filter((part) => part.scrollWidth > part.clientWidth + 1).map((part) => `${part.className} ${part.scrollWidth} in ${part.clientWidth}`));
        assert.deepEqual(wide, [], `${state} fits at ${width}px`);
      }
      await needs.getByRole('button', { name: 'Approval', exact: true }).click();
      await needs.getByRole('button', { name: 'Approve', exact: true }).click();
      await needs.getByRole('heading', { name: 'All done' }).waitFor();
      await needs.getByRole('button', { name: 'Keep this page open' }).click();
      assert.deepEqual(asked, [], 'the demonstrations ask the server nothing');
      await back();

      // The list is back, and the panel specimens did not leak into it.
      assert.equal(await page.$$eval('.spl-menu .gallery-panel', (nodes) => nodes.length), 0, 'the list holds no specimens');

      await fits('the list');
      assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
