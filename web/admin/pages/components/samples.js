// The cards of the Components page (page.js): one per entry in components.js, with a live specimen.
// Administrators only: the server gates the whole web/admin/ folder.
//
// A new component adds its specimen here when it lands.

import { brand } from '../../../shared-assets/brand/brand.js';
import { makeCarousel } from '../../../components/carousel/carousel.js';
import { stretchable } from '../../../components/rubber-band/rubber-band.js';
import { components, chatComponents } from '../../../components/components.js';
import { agentAvatarHtml } from '../../../components/agent-avatar/agent-avatar.js';
import { icon, iconNames } from '../../../components/icon/icon.js';
import { installPress } from '../../../components/press/press.js';
import { installSelectLists } from '../../../components/select-list/select-list.js';
import { applySurface, loadSharedStyles, resolveSurface } from '../../../components/appearance/appearance.js';

import { installHoverTips, tipBadge } from '../../../components/tooltip/tooltip.js';
import { createConfigText } from '../../../components/config-text/config-text.js';
import { createSwitch } from '../../../components/config-controls/config-controls.js';
import { stampedModule } from '../../../shell/version.js';
import { applyChatLook } from '../../../components/appearance/chat-look.js';
import { ENTRY_FILES, placesOf, readComponentUsage, servedAt } from './component-usage.js';
const COMPONENTS_BASE = new URL('../../../components/', import.meta.url);

// Draws a specimen with the component's own module; one that needs the running app says so.
async function live(body, path, draw) {
  try {
    draw(await import(stampedModule(new URL(path, import.meta.url).href)));
  } catch {
    body.replaceChildren(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'This part needs the running app to draw.' }));
  }
}

// The colours of a made-up agent, the same in both themes, so a chat's look is plainly not the app's.
const CHAT_LOOK = { theme: { base: { light: '#1d3a2f', dark: '#1d3a2f' }, accent: { light: '#7fd1a5', dark: '#7fd1a5' } } };

// The same specimen twice: as the app shows it, and as a chat with its own colours does.
function bothLooks(body, draw) {
  const looks = Object.assign(document.createElement('div'), { className: 'g-looks' });
  for (const [name, look] of [['In the app', null], ['In a chat with its own colours', CHAT_LOOK]]) {
    const side = Object.assign(document.createElement('div'), { className: 'g-look' });
    const stage = Object.assign(document.createElement('div'), { className: 'g-look-stage' });
    side.append(Object.assign(document.createElement('p'), { className: 'g-look-name', textContent: name }), stage);
    if (look) applyChatLook(stage, look);
    draw(stage);
    looks.append(side);
  }
  body.append(looks);
}

// One specimen per component id. A component without a specimen is still listed,
// with a note saying so, so the page can never quietly skip a component.
// Three invented plans in the shape loadPlans() gives (components/plan-cards/plan-data.js).
const SPECIMEN_PLANS = {
  content: { people: { question: 'How many people?', stops: [10, 100, 1000], start: 1, beyond: 'Talk to us' } },
  plans: [['small', 'Small', 0, 10, 0], ['medium', 'Medium', 20, 100, 500], ['large', 'Large', 60, 1000, 2000]].map(([id, name, month, people, cents]) => ({
    id, name, for: 'What it is good for.', price: { month, year: month * 10 / 12 }, yearly: '2 months free', models_cents: cents,
    limits: { agents: people / 5, agent_users: people, automations: people, storage_mb: people * 100, daily_turns: null, widgets: 'yes', agent_users_at_once: 5 },
  })),
};
const SPECIMEN_CREDIT = { title: 'Top up.', lead: 'What credit is for.', models: 'Used before any credit.', amounts: [5, 20], start: 1 };

const SPECIMENS = {
  // The "?" badge drawn by the tooltip component itself; hover or tap it for the bubble.
  tooltip: (body) => {
    const label = document.createElement('span');
    label.textContent = 'Token ceiling ';
    label.append(tipBadge('The most one call may ever hold, request and reply together.'));
    body.append(label);
  },
  // Read-only and editable lines drawn by the config-text component; editing here saves nothing.
  'config-text': (body) => {
    const stats = createConfigText(body, {label: 'Sample limits'});
    stats.add({label: 'Model limit', value: '200,000'});
    let ceiling = null;
    stats.add({label: 'Token ceiling', tip: 'Click the underlined value to change it.',
      value: () => (ceiling == null ? '200,000 (default)' : ceiling.toLocaleString()),
      edit: {kind: 'number', current: () => ceiling, placeholder: () => '200,000 (default)', onSave: (n) => { ceiling = n ?? null; }}});
  },
  'agent-avatar': `
    <div class="g-row">
      ${agentAvatarHtml({ name: brand.name, avatar_color: '#1D4ED8' }, 24)}
      ${agentAvatarHtml({ name: 'Builds', avatar_color: '#15803D' }, 24)}
      ${agentAvatarHtml({ name: 'Notes', avatar_color: '#B91C1C' }, 24)}
    </div>`,
  // Every recipe in config/web/styles.json, painted by the appearance resolver itself, with the
  // keys it sets. A new recipe or key shows up here without editing this file.
  appearance: async (body) => {
    const styles = await loadSharedStyles();
    const names = Object.keys(styles);
    if (!names.length) {
      body.textContent = 'No shared styles could be read.';
      return;
    }
    body.innerHTML = '<div class="g-styles"></div>';
    const list = body.firstElementChild;
    for (const name of names) {
      const chip = document.createElement('div');
      chip.className = 'g-style';
      const swatch = document.createElement('span');
      swatch.className = 'g-style-swatch';
      swatch.textContent = name;
      applySurface(swatch, resolveSurface({ style: name, fill: styles[name].fill ?? 'elev' }, styles));
      const keys = document.createElement('code');
      keys.className = 'g-style-keys';
      keys.textContent = JSON.stringify(styles[name]).replaceAll('"', '');
      chip.append(swatch, keys);
      list.append(chip);
    }
  },
  'chat-config': `
    <div class="g-row">
      <span class="badge">app common</span>
      <span class="badge">app profile</span>
      <span class="badge" style="background: var(--accent); color: var(--bg-0)">agent overlay</span>
      <span class="badge" style="border: var(--border-width) solid var(--border)">resolved by the server</span>
    </div>`,
  popover: (body) => bothLooks(body, (stage) => { stage.innerHTML = `
    <div class="popover is-open" data-panel="popup" style="position: static; width: 240px; max-width: 100%;" role="listbox" aria-label="Specimen">
      <div style="padding: 10px 12px;"><b>Ask</b><br><small>Investigate and recommend.</small></div>
      <div style="padding: 10px 12px;"><b>Plan</b><br><small>Agree the plan first.</small></div>
    </div>
    <div class="popover is-open" data-panel="popup" style="position: static; width: 240px; max-width: 100%; margin-top: 12px;">
      <div class="popover-menu" role="menu" aria-label="Specimen menu">
        <div class="popover-title">Heading</div>
        <button type="button" class="popover-item is-checked" role="menuitem"><span class="popover-icon">${icon('eye', 15)}</span><span>Ticked</span><span class="popover-check">✓</span></button>
        <button type="button" class="popover-item" role="menuitem" disabled><span class="popover-icon">${icon('eye', 15)}</span><span>Not available</span></button>
        <div class="popover-text">A line that is not pressed.</div>
        <div class="popover-sep"></div>
        <button type="button" class="popover-item is-danger" role="menuitem"><span>Dangerous</span></button>
        <button type="button" class="popover-item is-danger is-armed" role="menuitem"><span>Press again to confirm</span></button>
        <div class="popover-field"><label for="g-popover-field">A field</label><input id="g-popover-field" class="ac-input" placeholder="Type here"></div>
      </div>
    </div>`; }),
  'session-menu': (body) => bothLooks(body, (stage) => { stage.innerHTML = `
    <div class="popover is-open" data-panel="popup" style="position: static; width: max-content;" role="menu" aria-label="Specimen">
      <div class="session-menu">
        <button type="button" class="popover-item"><span>Pin session</span></button>
        <button type="button" class="popover-item"><span>Rename session</span></button>
        <button type="button" class="popover-item is-danger"><span>Archive session</span></button>
      </div>
    </div>`; }),
  badge: `
    <div class="g-row">
      <span class="badge">Default</span>
      <span class="badge badge-live">Live</span>
      <span class="badge badge-count">3 sessions</span>
      <span class="avatar avatar-sm">W</span>
      <span class="avatar avatar-accent">A</span>
    </div>`,
  // Plain class names; the last row's Archive is made by button.js and asks for a second press (it does nothing here).
  button: (body) => live(body, '../../../components/button/button.js', ({ createButton }) => {
    const b = (text, names = '', rest = '') => `<button type="button" class="btn ${names}" ${rest}>${text}</button>`;
    body.innerHTML = [
      b('Ordinary') + b('Primary', 'btn-primary') + b('Quiet', 'btn-quiet') + b('Danger', 'btn-danger') + b('Disabled', '', 'disabled'),
      b('Small', 'btn-sm') + b('Large', 'btn-lg') + b(icon('plus', 18), 'btn-quiet btn-icon', 'aria-label="Only an icon"') + b('Chosen', 'btn-sm active'),
      b('Working', 'is-working') + b('Done', 'is-done'),
    ].map((row) => `<div class="g-row">${row}</div>`).join('');
    body.lastElementChild.append(createButton({ label: 'Archive', kind: 'danger', size: 'lg', stacked: true, iconHtml: icon('archive', 18), confirm: 'Archive?', onPress: () => {} }).element);
  }),
  card: `
    <div class="grid" style="--grid-min: 180px">
      <article class="card">
        <div class="card-head"><h3 class="card-title">Plain card</h3></div>
        <p class="card-hint">One idea, with a foot that lines up with its neighbours.</p>
        <div class="card-foot"><button type="button" class="btn btn-sm">Open</button></div>
      </article>
      <button type="button" class="card card-action"><b class="card-title">Card to press</b><p class="card-hint">The whole card is one button.</p></button>
      <div class="card card-number"><span class="card-value">128</span><span class="card-label">One number</span></div>
      <div class="card card-number" style="--card-tone: var(--warning)"><span class="card-value">91%</span><span class="card-label">A number to watch</span></div>
      <div class="card card-flat"><p class="card-hint">Flat: no shadow</p></div>
      <div class="card card-raised"><p class="card-hint">Raised: a stronger shadow</p></div>
    </div>`,
  grid: `
    <p class="card-note">As many as fit</p>
    <div class="grid grid-narrow">
      ${['One', 'Two, with more words than the others, so the row shows equal heights', 'Three', 'Four', 'Five'].map((text) => `<div class="card">${text}</div>`).join('')}
    </div>
    <p class="card-note">At most two columns</p>
    <div class="grid grid-narrow" style="--grid-columns: 2">
      ${['One', 'Two', 'Three'].map((text) => `<div class="card">${text}</div>`).join('')}
    </div>
    <p class="card-note">Shares of twelve: a half and two quarters, then a whole row</p>
    <div class="grid grid-twelfths">
      ${[['Half', 6], ['Quarter', 3], ['Quarter', 3], ['Whole row', 12]].map(([text, span]) => `<div class="card" style="--span: ${span}">${text}</div>`).join('')}
    </div>`,
  'control-box': `
    <div class="g-row" style="background: var(--bg-tint); border-radius: var(--r-pill); --control-space: 4px; gap: 0; width: max-content">
      ${['plus', 'sidebar', 'message']
        .map((name) => `<button type="button" class="btn btn-quiet btn-icon" data-control-box aria-label="${name}" style="background: var(--bg-0)">${icon(name, 18)}</button>`)
        .join('')}
    </div>`,
  press: `
    <div class="g-row">
      <button type="button" class="btn btn-quiet btn-icon" aria-label="Round press">${icon('plus', 18)}</button>
      <button type="button" class="btn">Wide press</button>
    </div>`,
  'sidebar-button': `
    <button type="button" class="btn btn-quiet btn-icon" aria-label="Menu" title="Menu">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3.5"/><path d="M9.5 3v18"/></svg>
    </button>`,
  list: `
    <div class="list">
      <div class="list-row">
        <span class="list-text"><span class="list-title">A setting</span><span class="list-hint">What it changes, on its own line</span></span>
        <span class="list-control"><button type="button" class="btn btn-sm">Change</button></span>
      </div>
      <button type="button" class="list-row">
        <span class="list-text"><span class="list-title">A row to press</span></span>
        <span class="list-trailing">2m</span>
      </button>
      <div class="list-item expanded">
        <div class="list-row"><span class="list-text"><span class="list-title">A row that opens in place</span></span><span class="list-chevron">${icon('chevron', 13)}</span></div>
        <div class="list-body">What the open row shows.</div>
      </div>
    </div>`,
  // Every icon in the set, named, so a new icon appears here by itself.
  icon: () => `
    <div class="g-icon-grid">${iconNames
      .map((name) => `<span class="g-icon" title="${name}">${icon(name, 20)}<small>${name}</small></span>`)
      .join('')}</div>`,
  scrollbars: `
    <div class="g-row">
      <div class="card" style="height: 96px; width: 160px; overflow-y: auto">
        ${Array.from({ length: 8 }, (_, i) => `<div>Row ${i + 1}</div>`).join('')}
      </div>
      <div class="card" style="height: 96px; width: 160px; overflow-y: auto">Fits: the gutter is kept.</div>
      <div style="height: 96px; width: 160px; overflow-y: auto">
        ${Array.from({ length: 8 }, (_, i) => `<div>Faded row ${i + 1}</div>`).join('')}
      </div>
      <div data-wa-fade="off" style="height: 96px; width: 160px; overflow-y: auto">
        ${Array.from({ length: 8 }, (_, i) => `<div>Fade off ${i + 1}</div>`).join('')}
      </div>
    </div>`,
  // A strip wider than its card: scroll it, wheel it, pull it past either end.
  carousel: (body) => {
    const strip = document.createElement('div');
    strip.style.cssText = 'display: flex; gap: 6px; width: 100%; min-width: 0; max-width: 100%';
    for (let i = 1; i <= 12; i += 1) {
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'btn';
      chip.style.flex = 'none';
      chip.textContent = `Tab ${i}`;
      strip.append(chip);
    }
    body.append(strip);
    makeCarousel(strip);
  },
  // Drag the card sideways: it follows on the edge profile and springs back on release.
  'rubber-band': (body) => {
    const box = document.createElement('div');
    box.className = 'card';
    box.style.cssText = 'width: max-content; touch-action: none; cursor: grab';
    box.textContent = 'Drag me sideways';
    const stretch = stretchable(box);
    let startX = null;
    box.addEventListener('pointerdown', (event) => { startX = event.clientX; box.setPointerCapture(event.pointerId); });
    box.addEventListener('pointermove', (event) => { if (startX !== null) stretch.pull(event.clientX - startX, 'edge'); });
    const end = () => { startX = null; stretch.release(); };
    box.addEventListener('pointerup', end);
    box.addEventListener('pointercancel', end);
    body.append(box);
  },
  // The gesture works on the app's own drawers, so the specimen says where to try it.
  'drawer-swipe': `
    <p class="card-note">On a phone (or at phone width), swipe in from the left edge: the sidebar follows your finger.
      Swipe back toward the edge before letting go to cancel. Swipe anywhere on an open drawer to push it closed.</p>`,
  // The form itself, out of reach: a real sign-in would leave this administrator's own.
  'connected-agents': (body) => live(body, '../../../components/connected-agents/connected-agents.js', ({ mountConnectedAgents }) => {
    // Samples only: Cancel and Create a token change this list and nothing else.
    const now = Math.floor(Date.now() / 1000), day = 86400;
    const one = (id, over) => ({ id, name: 'Claude', host: 'claude.ai', checked: true, token: false, agent_name: 'Workshop helper', way: 'mcp_agent',
      created_at: now - 12 * day, last_used_at: now - 7200, expires_at: now + 18 * day, unused_ends_at: null, paused: null, held: null, ...over });
    const token = (id, name, end, after) => one(id, { name, host: name, token: true, way: 'mcp_tools', created_at: now, last_used_at: null, expires_at: end, unused_ends_at: after ? now + after : null });
    let list = [one('1', {}), token('2', 'Sample app', null, 30 * day)];
    let count = 2;
    const give = (name, end, after) => { const id = String(++count); list = [token(id, name, end, after), ...list]; return { id, name, token: 'wat_sample', address: 'https://app.example/a/workshop-helper/mcp', expires_at: end }; };
    return mountConnectedAgents(body, async (path, method = 'GET', sent) => {
      const id = path.split('/')[2];
      if (method === 'DELETE') { list = list.filter((entry) => entry.id !== path.split('/').pop()); return { ended: true, stopping: false }; }
      if (path.endsWith('/agents')) return { agents: [{ name: 'Workshop helper', short_name: 'workshop-helper' }] };
      if (path.startsWith('/outside-tokens/ways/')) return { ways: ['mcp_tools', 'mcp_agent'] };
      if (path.endsWith('/replace')) { const old = list.find((entry) => entry.id === id); list = list.filter((entry) => entry !== old); return give(old.name, old.expires_at, 30 * day); }
      if (path === '/outside-tokens') return give(sent.name, sent.seconds && now + sent.seconds, sent.unused_after);
      return { available: true, more: false, connections: list };
    });
  }),
  'account-sign-in': (body) => live(body, '../../../components/account-sign-in/account-sign-in.js', ({ createAccountSignIn }) => {
    const form = createAccountSignIn({ register: true }).element;
    form.inert = true;
    form.style.maxWidth = '360px';
    body.append(form);
  }),
  'confirm-dialog': (body) => live(body, '../../../components/confirm-dialog/confirm-dialog.js', ({ confirmDialog, promptDialog }) => bothLooks(body, (stage) => {
    const text = 'Nothing happens either way.';
    for (const [label, options] of [
      ['Open the dialog', { title: 'Try the dialog?', text }],
      ['Open a delete question', { title: 'Delete this sample?', text: 'It holds nothing.\n\n' + text, approveLabel: 'Delete', danger: true }],
      ['Open a text question', { title: 'Name this sample', label: 'Name', value: 'Sample', approveLabel: 'Save' }],
    ]) {
      const open = Object.assign(document.createElement('button'), { type: 'button', className: 'btn', textContent: label });
      open.addEventListener('click', () => void (options.label ? promptDialog : confirmDialog)({ ...options, from: open }));
      stage.append(open);
    }
  })),
  // The context panel's footer: the pencil grows into a note composer over its neighbour; sending does nothing here.
  'expanding-composer': (body) => live(body, '../../../components/expanding-composer/expanding-composer.js', ({ createExpandingComposer }) => {
    const row = document.createElement('div');
    row.className = 'g-row';
    row.style.cssText = 'max-width: 360px; flex-wrap: nowrap; align-items: flex-end';
    const note = createExpandingComposer({ iconHtml: icon('pencil', 18), label: 'Write a note', placeholder: 'A sample note', onSubmit: () => note.fold() });
    row.append(note.element);
    body.append(row);
  }),
  refresh: `
    <div class="g-row">
      <svg viewBox="0 0 48 48" width="44" height="44" aria-hidden="true">
        <path class="ptr-arc ptr-arc-soft" d="M24,7 A17,17 0 1,1 10.3,15.3 L15.5,10.5" stroke-dasharray="98" stroke-dashoffset="40"/>
        <path class="ptr-arc ptr-arc-hard" d="M24,7 A17,17 0 1,1 10.3,15.3 L15.5,10.5" stroke-dasharray="98" stroke-dashoffset="98"/>
      </svg>
      <span class="ptr-hint show">Hard refresh</span>
    </div>`,
  // Page parts ported from the old UI. Each draws with its own module; a part that needs the
  // running app says so instead of failing the page.
  // Opens inside the box, as a phone's session list opens inside the chat card.
  shelf: (body) => live(body, '../../../components/shelf/shelf.js', ({ createShelf }) => {
    linkCss(new URL('shelf/shelf.css', COMPONENTS_BASE).href);
    const stage = document.createElement('div');
    stage.className = 'g-frame g-shelf-stage';
    const button = Object.assign(document.createElement('button'), { type: 'button', className: 'btn', textContent: 'Open the shelf' });
    button.addEventListener('click', () => {
      const panel = Object.assign(document.createElement('div'), { className: 'card g-shelf-panel' });
      const backdrop = Object.assign(document.createElement('div'), { className: 'g-shelf-backdrop' });
      const shelf = createShelf({ side: 'left', panel, backdrop });
      const done = Object.assign(document.createElement('button'), { type: 'button', className: 'btn', textContent: 'Close' });
      for (const node of [done, backdrop]) node.addEventListener('click', () => shelf.close());
      panel.append(done);
      shelf.open(stage);
    });
    stage.append(button);
    body.append(stage);
  }),
  'control-popover-panel': (body) => live(body, '../../../components/control-popover-panel/control-popover-panel.js', ({ createControlPanel, panelActions }) => {
    linkCss(new URL('control-popover-panel/control-popover-panel.css', COMPONENTS_BASE).href);
    const panel = createControlPanel();
    panel.head.append('Pinned heading');
    panel.body.append(paragraph('card-note', 'The middle scrolls when it is long; the heading and buttons stay in place.'));
    panel.foot.append(panelActions({ onReset: async () => {}, onSave: async () => {} }).element);
    const frame = Object.assign(document.createElement('div'), { className: 'g-frame' });
    frame.append(panel.element);
    body.append(frame);
  }),
  'agent-chat': `
    <p class="card-note">Nothing to see: it starts a chat with an agent and sends the first message. Save to JSON in the appearance settings uses it.</p>`,
  actions: (body) => live(body, '../../../components/actions/actions-list.js', ({ renderActions }) => {
    const now = Date.now() / 1000;
    renderActions(body, [
      { id: 'a1', tool: 'file_write', state: 'completed', created_at: now - 300, args: { path: 'notes.md' } },
      { id: 'a2', tool: 'browser_open', state: 'uncertain', created_at: now - 60, args: { url: 'https://example.test' } },
    ], { resolve: () => {} });
  }),
  // Every row type, first saving as you go, then collected into a form with Save and Reset.
  // Saving does nothing here, so every row can be tried.
  'config-rows': (body) => live(body, '../../../components/config-rows/config-rows.js', (rows) => {
    const saved = async () => {};
    const list = rows.createConfigList(body, { label: 'Rows that save as you go' });
    rows.createToggleRow(list, { title: 'Toggle row', hint: 'createToggleRow: a switch', value: true, onSave: saved });
    rows.createSelectRow(list, { title: 'Select row', hint: 'createSelectRow: a dropdown', options: [['dark', 'Dark'], ['light', 'Light']], value: 'dark', onSave: saved });
    rows.createTextRow(list, { title: 'Text row', hint: 'createTextRow: one line of text', value: brand.name, maxLength: 40, onSave: saved });
    rows.createNumberRow(list, { title: 'Number row', hint: 'createNumberRow: a stepper with a unit', value: 30, min: 1, max: 365, unit: 'days', onSave: saved });
    rows.createSelectRow(list, { title: 'Colour row', hint: 'createSelectRow with colourPair: a theme tone, none, or a light and dark pair', options: [['accent', 'accent'], ['tint', 'tint'], ['none', 'No fill'], ['custom', 'Light and dark colours']], value: 'accent', colourPair: true, onSave: saved });
    rows.createNumberRow(list, { title: 'Length row', hint: 'createNumberRow with units: a size in px or %', value: { width: 640, unit: 'px' }, min: 0, max: 2000, units: ['px', '%'], onSave: saved });
    rows.createChoiceRow(list, { title: 'Choice row', hint: 'createChoiceRow: radio cards',
      options: [{ value: 'ask', title: 'Ask', hint: 'Investigate and recommend' }, { value: 'plan', title: 'Plan', hint: 'Agree the plan first' }], value: 'ask', onSave: saved });
    const state = Object.assign(document.createElement('span'), { className: 'ac-input ac-input-sm ctl-state', textContent: 'On request' });
    state.dataset.tone = 'request';
    const brief = rows.createBriefRow(list, { title: 'Brief row', hint: 'createBriefRow: one line of its hint until it is pressed, for a list of things that open; its field here is a state field', field: state }).row;
    brief.addEventListener('click', (event) => { if (!event.target.closest('button')) brief.classList.toggle('list-row-open'); });
    rows.createAddressRow(list, { title: 'Address row', hint: 'createAddressRow: a field per web address, completed when it is left', value: 'https://www.example.com', onSave: saved });
    rows.createLongTextRow(list, { title: 'Long text row', hint: 'createLongTextRow: the rich-text editor', value: 'Be brief and **plain**.', minHeight: 80, onSave: saved });
    rows.createReadTextRow(list, { title: 'Read text row', hint: 'createReadTextRow: read-only text', value: 'Assembled by the server; not editable here.', minHeight: 40 });
    rows.createActionRow(list, { title: 'Action row', hint: 'createActionRow: buttons', actions: [{ label: 'Test', onClick: () => {} }, { label: 'Apply', kind: 'primary', onClick: () => {} }, { label: 'Remove', kind: 'danger', onClick: () => {} }] });
    const heading = document.createElement('p');
    heading.className = 'card-note';
    heading.textContent = 'createConfigForm: one form whose options are live below.';
    const options = { showDirty: true, showSaved: true, hover: true, plain: false };
    const switches = document.createElement('div');
    switches.className = 'g-row g-config-options';
    const demo = document.createElement('div');
    demo.className = 'g-config-demo';
    const drawForm = () => {
      demo.replaceChildren();
      const form = rows.createConfigForm(demo, { onSave: saved, onReset: saved, resetLabel: 'Reset', showDirty: options.showDirty, showSaved: options.showSaved });
      const formList = rows.createConfigList(demo, { label: 'Rows in a form', plain: options.plain });
      rows.createTextRow(formList, { title: 'Display name', value: brand.name, key: 'name', form, hover: options.hover });
      rows.createToggleRow(formList, { title: 'Show tool calls', value: false, key: 'tools', form, hover: options.hover });
      form.attach();
    };
    const optionSwitch = (key, label, get, set) => {
      const control = createSwitch({ label, value: get(), onChange: value => { set(value); drawForm(); } });
      control.element.classList.add('g-config-option');
      control.element.dataset.option = key;
      control.element.append(Object.assign(document.createElement('span'), { textContent: label }));
      switches.append(control.element);
    };
    optionSwitch('showDirty', 'Show “Unsaved changes”', () => options.showDirty, value => { options.showDirty = value; });
    optionSwitch('showSaved', 'Show “Saving…” and “Saved”', () => options.showSaved, value => { options.showSaved = value; });
    optionSwitch('hover', 'Highlight rows on hover', () => options.hover, value => { options.hover = value; });
    optionSwitch('bordered', 'Bordered list', () => !options.plain, value => { options.plain = !value; });
    drawForm();
    body.append(heading, switches, demo);
  }),
  // The table draws no box. The wide one runs to the edges of a card; the narrow one stands on its own.
  'data-table': (body) => live(body, '../../../components/data-table/data-table.js', ({ createDataTable }) => {
    const rows = [['Morning report', 128, 'Daily', 'Dec 26', '2 min', '$0.42'], ['Inbox triage', 1904, 'Hourly', 'Dec 26', '14 s', '$3.10'], ['Release notes', 12, 'Weekly', 'Dec 22', '6 min', '$1.75']]
      .map(([name, runs, repeats, last, took, cost]) => ({ id: name, name, runs, repeats, last, took, cost }));
    for (const width of ['100%', '340px']) {
      const add = document.createElement('button');
      add.type = 'button'; add.className = 'btn'; add.textContent = 'Add a task';
      const table = createDataTable({
        label: 'Tasks', rows, footer: [add],
        columns: [
          { key: 'name', label: 'Task', main: true }, { key: 'runs', label: 'Runs', width: 64, align: 'right', keep: true },
          { key: 'repeats', label: 'Repeats', width: 90 }, { key: 'last', label: 'Last Run', width: 90 },
          { key: 'took', label: 'Took', width: 70, align: 'right' }, { key: 'cost', label: 'Cost', width: 70, align: 'right', end: true }],
        detail: (row) => document.createTextNode(`${row.name} has run ${row.runs} times.`),
      });
      const box = document.createElement('div');
      if (width === '100%') { box.className = 'card'; box.style.cssText = 'padding: 0; overflow: clip'; }
      box.style.width = width; box.style.maxWidth = '100%'; box.style.marginBottom = '16px';
      box.append(table.element);
      body.append(box);
    }
  }),
  narrow: (body) => live(body, '../../../components/narrow/narrow.js', ({ NARROW, isNarrow }) => {
    const note = document.createElement('p');
    note.className = 'card-note';
    const say = () => { const width = Math.round(body.clientWidth); note.textContent = `This specimen is ${width}px wide: ${isNarrow(width) ? 'narrow' : 'not narrow'} (${NARROW}px or less).`; };
    body.append(note);
    new ResizeObserver(say).observe(body);
    say();
  }),
  // Plain selects: every one on a page opens the shared list by itself.
  'select-list': `
    <div class="g-row">
      <select class="ac-input" style="width: 180px" aria-label="Range"><option>Week</option><option>4 weeks</option><option>Custom</option></select>
      <select class="ac-input" style="width: 180px; border-radius: 999px" aria-label="Fruit"><optgroup label="Citrus"><option>Lemon</option><option>Orange</option></optgroup><optgroup label="Other"><option>Apple</option><option disabled>Pear (sold out)</option></optgroup></select>
    </div>`,
  // The bare inputs on their own; Config rows above wraps each of them in a setting row.
  'config-controls': (body) => live(body, '../../../components/config-controls/config-controls.js', ({ createSwitch, createSelect, createTextField, createStateField, createStepper, createChoiceCards }) => {
    const row = document.createElement('div');
    row.className = 'g-row';
    row.append(
      createSwitch({ label: 'Switch', value: true }).element,
      createSelect({ label: 'Menu', options: [['a', 'First'], ['b', 'Second']], value: 'a' }).element,
      createTextField({ label: 'Text', placeholder: 'Type here' }).element,
      ...[['Off', 'off'], ['On request', 'request'], ['Loaded', 'loaded']].map((shown) => { const state = createStateField(); state.show(...shown); return state.element; }),
      createStepper({ label: 'Number', value: 4000, min: 0, max: 100000, step: 100 }).element,
    );
    body.append(row, createChoiceCards({ label: 'Choice', options: [{ value: 'ask', title: 'Ask', hint: 'Investigate and recommend' }, { value: 'plan', title: 'Plan', hint: 'Agree the plan first' }], value: 'ask' }).element);
    const more = document.createElement('div');
    more.innerHTML = '<textarea class="ac-input" rows="2" aria-label="Several lines" placeholder="Several lines"></textarea><input class="ac-input ac-input-lg" aria-label="Large" placeholder="Large, for a form that stands alone"><code class="ac-input ac-input-text">https://example.com/a-text-to-copy</code>';
    body.append(more);
  }),
  'expand-list': (body) => live(body, '../../../components/expand-list/expand-list.js', ({ createExpandList }) => {
    const list = createExpandList({ label: 'Specimen tasks' });
    list.update([
      { id: 't1', title: 'Move the components', status: 'in-progress', subtasks: [{ id: 's1', title: 'Rewrite imports', status: 'completed' }, { id: 's2', title: 'Add specimens', status: 'pending' }] },
      { id: 't2', title: 'Release', status: 'pending', subtasks: [] },
    ]);
    body.append(list.element);
  }),
  'grab-handle': (body) => live(body, '../../../components/grab-handle/grab-handle.js', ({ createGrabHandle }) => {
    const panel = document.createElement('div');
    panel.className = 'card';
    panel.style.cssText = 'position: relative; padding-top: 18px';
    const more = document.createElement('p');
    more.className = 'card-note';
    more.textContent = 'Press the handle to show and hide this line.';
    const grab = createGrabHandle({ panel, label: 'Show more', onToggle: (open) => { more.hidden = !open; } });
    more.hidden = true;
    panel.append(grab.element, more);
    body.append(panel);
  }),
  models: (body) => live(body, '../../../components/models/delete-control.js', ({ resetDeleteBtn, advanceDeleteBtn }) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'btn';
    resetDeleteBtn(button, { label: 'Delete specimen' });
    button.addEventListener('click', () => advanceDeleteBtn(button, {}));
    const note = document.createElement('p');
    note.className = 'card-note';
    note.textContent = 'Two-press delete: the first press arms it, the second confirms. The model table and analytics draw on the Models pages.';
    body.append(button, note);
  }),
  'page-compat': `
    <div class="g-row">
      <span class="health-dot health-dot-green"></span><span class="health-dot health-dot-orange"></span><span class="health-dot health-dot-red"></span>
    </div>
    <p class="card-note">These rules apply only inside a page area (#page-body), so ported pages keep their old buttons, dots and menus.</p>`,
  'page-control-feedback': (body) => live(body, '../../../components/page-control-feedback/page-control-feedback.js', ({ mountPageControlFeedback }) => {
    const box = document.createElement('div');
    box.className = 'g-row';
    box.innerHTML = '<button type="button" class="btn">Press me</button><a href="#components">A link</a>';
    body.append(box);
    mountPageControlFeedback(box);
  }),
  'page-search': (body) => live(body, '../../../components/page-search/page-search.js', ({ createPageSearch }) => {
    // The specimen keeps its rows in one list, which a query replaces with the rows that match.
    const demo = document.createElement('div');
    const group = (id, title) => {
      const heading = document.createElement('p');
      heading.className = 'page-search-demo-group';
      heading.dataset.searchGroup = id;
      heading.dataset.search = title;
      heading.textContent = title;
      demo.append(heading);
    };
    const rows = (id, texts) => {
      const list = document.createElement('ul');
      list.className = 'page-search-demo';
      for (const text of texts) {
        const row = document.createElement('li');
        row.dataset.searchItem = '';
        row.dataset.searchIn = id;
        row.textContent = text;
        list.append(row);
      }
      demo.append(list);
    };
    group('shapes', 'Shapes');
    rows('shapes', ['Circle', 'Square']);
    group('text', 'Text');
    rows('text', ['Heading', 'Code block']);
    const search = createPageSearch({ label: 'Search the specimen', placeholder: 'Filter these rows', root: body });
    body.append(search.element, demo);
    search.setList(demo);
  }),
  // Two app pictures stand in for an agent's images; uploading and deleting do nothing here.
  'image-picker': (body) => live(body, '../../../components/image-picker/image-picker.js', ({ imagePicker }) => {
    const images = ['compass-dial', 'pup-face'].map((id) => ({ id, src: `/web/chat-images/button-${id}.svg`, in_use: true }));
    const library = { images, load: async () => {}, add: async () => images[0], remove: async () => {} };
    const draw = (value) => body.replaceChildren(imagePicker({ library, value, name: 'Picture', onPick: draw }));
    draw(images[0].src);
  }),
  passkey: (body) => live(body, '../../../components/passkey/passkey.js', ({ passkeysSupported }) => {
    const note = document.createElement('p');
    note.className = 'card-note';
    note.textContent = passkeysSupported() ? 'This browser supports passkeys. Sign-in and Account → Passkeys use these helpers.' : 'This browser has no passkey support.';
    body.append(note);
  }),
  'new-version': (body) => live(body, '../../../components/new-version/new-version.js', ({ newVersionNotice }) => {
    const notice = newVersionNotice({ booted: 'specimen-old', read: async () => "export const WEB_ASSET_VERSION = 'specimen-new';" });
    body.append(notice.root);
    void notice.check();
  }),
  'canvas-stage': `
    <p class="card-note">Draws nothing by itself: Silk lines and Chat bubbles are drawn on it.</p>`,
  'chat-bubbles': (body) => live(body, '../../../components/chat-bubbles/chat-bubbles.js', ({ mountChatBubbles }) => {
    const card = document.createElement('div');
    card.className = 'card'; card.style.minHeight = '96px'; card.textContent = 'Words on top of the bubbles';
    body.append(card); mountChatBubbles(card);
  }),
  'plan-cards': (body) => live(body, '../../../components/plan-cards/plan-cards.js', ({ mountPlanCards }) => {
    mountPlanCards(body, { ...SPECIMEN_PLANS, action: (plan) => ({ label: 'Choose ' + plan.name }) });
  }),
  'plan-credit': (body) => live(body, '../../../components/plan-credit/plan-credit.js', ({ mountPlanCredit }) => {
    const width = document.createElement('div'); // the plan cards' element, whose width the top-ups follow
    width.className = 'plan-cards'; body.append(width);
    mountPlanCredit(width, { content: SPECIMEN_CREDIT, plans: SPECIMEN_PLANS.plans, own: 'small', action: (amount) => ({ label: amount === 'other' ? 'Add another amount' : `Add $${amount} credit` }) });
  }),
  'silk-lines': (body) => live(body, '../../../components/silk-lines/silk-lines.js', ({ mountSilkLines }) => {
    const heading = document.createElement('div'), spot = document.createElement('span');
    heading.style.cssText = 'display:flex;justify-content:flex-end;margin-bottom:36px'; spot.style.cssText = 'width:110px;height:104px';
    heading.append(spot); body.append(heading); mountSilkLines(heading, { drawing: 'tag', spot });
  }),
  'plan-panel': (body) => live(body, '../../../components/plan-panel/plan-panel.js', ({ renderPlanPanel }) => {
    renderPlanPanel(body, { plan: { tier: 'plus', name: 'Plus', until: Date.now() / 1000 + 86400 * 30, source: 'paid' },
      billing: { configured: true, connected: true, test_mode: true, offers: [{ code: 'credit_5', kind: 'credit', label: '$5 credit', renews: false }],
        summary: { allowance_cents: 1500, allowance_used_cents: 421, credit_cents: 500, owed_cents: 0, ready_cents: 12, period_ends: Date.now() / 1000 + 86400 * 20, renewal: 'renews', renewal_at: Date.now() / 1000 + 86400 * 28 } },
      open: async () => { throw new Error('Specimen'); } });
  }),
  'remaining-control-feedback': `
    <p class="card-note">Runs by itself when loaded: setup, private access and embed sign-in pages link it to get the press highlight and vibration.</p>`,
  'rich-text-editor': (body) => live(body, '../../../components/rich-text-editor/rich-text-editor.js', ({ createRichTextEditor }) => {
    const editor = createRichTextEditor({ value: '**Bold** and _italic_ text.', label: 'Specimen editor', minHeight: 80 });
    body.append(editor.element);
  }),
  'save-pill': (body) => live(body, '../../../components/save-pill/save-pill.js', ({ mountSavePill }) => {
    const clear = async () => pill.set({ changes: [] });
    const pill = mountSavePill(body, { leavePrompt: null, onSave: clear, onReset: clear });
    const change = document.createElement('button'); change.type = 'button'; change.className = 'btn btn-sm'; change.textContent = 'Make a change';
    change.onclick = () => pill.set({ changes: [{ label: 'Added Specimen model', undo: clear }] });
    body.prepend(change);
    const show = (value) => pill.setLevel({ value, onChange: show, levels: [{ id: 'operator', name: 'Operator' }, { id: 'member', name: 'Member' }, { id: 'visitor', name: 'Visitor',
      refusal: () => ({ text: 'A level that cannot be edited now says why here.', link: { label: 'Open Components', href: '#/admin/components' } }) }] });
    show('operator');
  }),
  'search-field': (body) => live(body, '../../../components/search-field/search-field.js', ({ createSearchField }) => {
    body.append(createSearchField({ label: 'Search the example', placeholder: 'Search sessions' }).element,
      createSearchField({ label: 'Search the filled example', value: 'with text' }).element);
  }),
  skeleton: `
    <div class="grid grid-one" style="--grid-gap: var(--space-2); width: 240px">
      <div class="sk-shimmer sk-line" style="width: 80%"></div>
      <div class="sk-shimmer sk-line" style="width: 60%"></div>
    </div>`,
  'subpage-list': (body) => live(body, '../../../components/subpage-list/subpage-list.js', ({ createSubpageLinks }) => {
    createSubpageLinks(body, { label: 'Specimen settings', items: [{ id: 'one', title: 'General', hint: 'Name and language' }, { id: 'two', title: 'Privacy', hint: 'What is kept' }] });
  }),
  vibrate: (body) => live(body, '../../../components/vibrate/vibrate.js', ({ requestTouchVibration }) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'btn';
    button.textContent = 'Tap on a phone to feel it';
    button.addEventListener('pointerup', requestTouchVibration);
    body.append(button);
  }),
};

const CHAT_BASE = new URL('../../../chat/', import.meta.url);

// A chat component's own stylesheet, added once, so its specimen paints as it does in the chat.
function linkCss(href) {
  if (document.querySelector(`link[href="${href}"]`)) return;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
}

// A measured call for the Context summary sample, in the shape the usage read returns: tools,
// three instruction parts, a summary block and recent history.
const CONTEXT_USAGE = {
  latest: {
    context_controls: { bytes_per_token: 4, context_tokens: 200000, output_reserve_tokens: 16000 },
    context_layout: {
      schemas_bytes: 40000,
      instruction_bytes: 30000,
      instructions: [{ kind: 'prompt', bytes: 10000 }, { kind: 'skills', bytes: 12000 }, { kind: 'main_notes', bytes: 8000 }],
      history_bytes: 90000,
      history: [{ kind: 'summary', bytes: 30000 }, { kind: 'history', bytes: 60000, tail: true }],
      per_step_bytes: 0,
    },
  },
};

// The newest run the ring on the Chat options button paints: 15,000 of its 40,000-token trigger.
const CONTEXT_RUN = {
  context_summary: { max_bytes: 400000, envelope_bytes: 60000 },
  context_controls: { trigger_tokens: 40000, context_tokens: 200000, bytes_per_token: 4 },
};

/* The Context summary in the chat: the ring on the Chat options button, the Context row, and the
   view the row opens. The sample's client answers from made-up data and compacts nothing. */
async function contextSummarySpecimen(body) {
  const { contextRing, panelItem } = await import(stampedModule(new URL('controls/context-summary/context-summary.js', CHAT_BASE).href));
  linkCss(new URL('control-popover-panel/control-popover-panel.css', COMPONENTS_BASE).href);
  const scope = document.createElement('div');
  scope.className = 'g-row';
  scope.dataset.session = 'sample';
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-chat-options';
  const face = document.createElement('span');
  face.className = 'chat-options-face';
  face.append(contextRing());
  button.append(face);
  scope.append(button);
  const view = document.createElement('div');
  const context = {
    session: 'sample',
    client: {
      usage: async () => CONTEXT_USAGE,
      compact: async () => ({ status: 'nothing_to_fold', notice: 'Nothing to compact in this sample.' }),
    },
    note() {},
    push(_title, opened) { view.replaceChildren(opened); },
  };
  const row = await panelItem(context);
  const rows = document.createElement('div');
  rows.className = 'chat-options-panel';
  rows.append(row);
  // Open the view once, as pressing the row does.
  row.click();
  body.append(scope, rows, view);
  // Paint the ring as the session's chat:runs event does, once the card is in the page.
  const paint = () => scope.dispatchEvent(new CustomEvent('chat:runs', { detail: { runs: [CONTEXT_RUN] }, bubbles: true }));
  if (scope.isConnected) paint();
  else {
    const observer = new MutationObserver(() => {
      if (!scope.isConnected) return;
      observer.disconnect();
      paint();
    });
    observer.observe(document.documentElement, { childList: true, subtree: true });
  }
}

/* The Chat Designer row a manager sees in Chat options. Pressing it here goes nowhere. */
async function chatConfiguratorSpecimen(body) {
  const { configuratorRow } = await import(stampedModule(new URL('controls/chat-configurator/chat-configurator.js', CHAT_BASE).href));
  const rows = document.createElement('div');
  rows.className = 'chat-options-panel';
  rows.append(configuratorRow(() => {}));
  body.append(rows);
}

// Chat controls that need a chat's own data or actions draw a prepared sample instead of create().
const CHAT_SPECIMENS = {
  'context-summary': contextSummarySpecimen,
  'chat-configurator': chatConfiguratorSpecimen,
};

// A chat specimen is the control or element its own module creates.
async function chatSpecimen(component, body) {
  if (component.css) linkCss(new URL(component.css, CHAT_BASE).href);
  try {
    if (CHAT_SPECIMENS[component.id]) return await CHAT_SPECIMENS[component.id](body);
    const module = await import(stampedModule(new URL(component.js, CHAT_BASE).href));
    const make = module.create || module.createTypingEllipsis;
    const made = make({});
    // The typing element returns a handle that starts hidden; show it as if a run were active.
    const node = made.element || made;
    if (made.update) made.update([{ state: 'running' }]);
    const row = document.createElement('div');
    row.className = 'g-row';
    row.append(node);
    body.replaceChildren(row);
  } catch {
    body.textContent = 'This control needs the running chat to draw.';
  }
}

function card(component, chat) {
  const article = document.createElement('article');
  article.className = 'card gallery-card';
  article.dataset.component = component.id;

  const head = document.createElement('div');
  head.className = 'card-head';

  const title = document.createElement('h2');
  title.className = 'card-title';
  title.textContent = component.title;
  head.append(title);

  const file = document.createElement('span');
  file.className = 'badge badge-count';
  file.textContent = component.css || component.js;
  head.append(file);
  article.append(head);

  const summary = document.createElement('p');
  summary.className = 'card-hint';
  summary.textContent = component.summary;
  article.append(summary);

  const body = document.createElement('div');
  body.className = 'gallery-body';
  const specimen = SPECIMENS[component.id];
  if (!chat && component.css && component.id !== 'page-compat') linkCss(new URL(component.css, COMPONENTS_BASE).href);
  if (chat) void chatSpecimen(component, body);
  else if (typeof specimen === 'function') {
    const html = specimen(body);
    if (typeof html === 'string') body.innerHTML = html;
  } else if (specimen) body.innerHTML = specimen;
  else {
    const missing = document.createElement('p');
    missing.className = 'card-note';
    missing.textContent = 'No specimen yet.';
    body.append(missing);
  }
  article.append(body);
  if (!chat) article.append(...facts(component));
  return article;
}

const paragraph = (className, text) => Object.assign(document.createElement('p'), { className, textContent: text });

// What a block can vary, what will replace it, and where the app uses it (filled in by showUsage).
function facts(component) {
  const lines = [];
  if (component.options) lines.push(paragraph('card-note', `Options: ${component.options}.`));
  if (component.mergesInto) lines.push(paragraph('card-note gallery-merges', `Will become part of ${component.mergesInto}.`));
  const use = document.createElement('div');
  use.className = 'gallery-use';
  use.dataset.useOf = component.id;
  use.append(paragraph('card-note', 'Where it is used: checking the app…'));
  return [...lines, use];
}

let usage = null;
/* Reads the app's files once per visit and says whether every one of them could be read. */
function appUsage() {
  usage ??= (async () => {
    let complete = true;
    const { users } = await readComponentUsage(components, async (path) => {
      try {
        const response = await fetch(servedAt(path), { credentials: 'same-origin' });
        if (response.ok) return await response.text();
        // A quoted name that is no file is normal; a missing starting page hides everything behind it.
        if (response.status !== 404 || ENTRY_FILES.includes(path)) complete = false;
      } catch {
        complete = false;
      }
      return null;
    });
    return { users, complete };
  })();
  return usage;
}

function drawUse(slot, files, complete) {
  const places = placesOf(files);
  const count = `${places.length} ${places.length === 1 ? 'place' : 'places'}`;
  const nodes = [paragraph('card-note', (places.length ? `Used in ${count}:` : 'Not used anywhere in the app.')
    + (complete ? '' : ' Some files could not be read, so this may be incomplete.'))];
  if (places.length) {
    const list = document.createElement('ul');
    list.className = 'gallery-places';
    for (const place of places) {
      const item = document.createElement('li');
      const name = document.createElement(place.href ? 'a' : 'span');
      name.className = 'badge';
      if (place.href) name.href = `/app${place.href}`;
      name.textContent = place.files.length > 1 ? `${place.name} (${place.files.length} files)` : place.name;
      item.append(name);
      list.append(item);
    }
    const details = document.createElement('details');
    details.className = 'gallery-files';
    details.append(Object.assign(document.createElement('summary'), { textContent: 'Show the files' }),
      ...files.map((file) => Object.assign(document.createElement('code'), { textContent: file.slice(1) })));
    nodes.push(list, details);
  }
  slot.replaceChildren(...nodes);
}

/* Fills every card's "where it is used" once the first of them comes into view, so opening the
   page alone reads nothing. */
function showUsage(slots) {
  const watcher = new IntersectionObserver(async (entries) => {
    if (!entries.some((entry) => entry.isIntersecting)) return;
    watcher.disconnect();
    const { users, complete } = await appUsage();
    for (const slot of slots) drawUse(slot, users.get(slot.dataset.useOf) || [], complete);
  });
  for (const slot of slots) watcher.observe(slot);
}

const SAMPLE_ID = (c) => c.repeat(64);
// Every chat action panel variant, drawn by the chat's own panel code with sample data. Requests go to
// a stand-in that answers locally, so pressing a button here changes nothing on the server.
const PANEL_VARIANTS = [
  ['credential', 'Credential: waiting for a value', (ui) => ui.showCredential({ name: 'example_token', origin: 'https://example.com', requestId: SAMPLE_ID('a'), revision: 0, label: 'Example API token', createUrl: 'https://example.com/settings/tokens' }, 'specimen')],
  ['credential-saved', 'Credential: saved', async (ui, slot) => {
    ui.showCredential({ name: 'example_token', origin: 'https://example.com', requestId: SAMPLE_ID('b'), revision: 0, label: 'Example API token' }, 'specimen');
    slot.querySelector('input').value = 'sample';
    await press(slot, 'Save');
  }],
  ['access', 'GitHub access: grant', (ui) => ui.showAccess({ requestId: SAMPLE_ID('c'), mode: 'request', provider: 'github', credential: 'github_token', account: 'octocat', reason: 'Read the issues for this task.', grantsRevision: 0, grantId: '', reach: '', proposal: { scopeKind: 'repos', repos: ['octocat/app'], repo: '', branches: [], access: 'read' } }, 'specimen')],
  ['access-revoke', 'GitHub access: remove', (ui) => ui.showAccess({ requestId: SAMPLE_ID('d'), mode: 'revoke', provider: 'github', credential: 'github_token', account: 'octocat', reason: '', grantsRevision: 0, grantId: 'e'.repeat(32), reach: 'octocat/app, read only', proposal: {} }, 'specimen')],
  ['access-removed', 'GitHub access: removed', async (ui, slot) => {
    ui.showAccess({ requestId: SAMPLE_ID('f'), mode: 'revoke', provider: 'github', credential: 'github_token', account: 'octocat', reason: '', grantsRevision: 0, grantId: 'f'.repeat(32), reach: 'octocat/app, read only', proposal: {} }, 'specimen');
    await press(slot, 'Remove access');
  }],
  ['site', 'Allow site: waiting', (ui) => ui.showSite({ requestId: SAMPLE_ID('1'), host: 'example.com', reason: 'Check the pricing page you asked about.' }, 'specimen')],
  ['tool-approval', 'Tool approval', (ui) => ui.showTool({ approval: { id: 'approval', name: 'file_write', arguments: { path: 'notes.md' } }, run: { id: 'run' }, expanded: new Set(), decide: () => {} })],
  ['messaging-approval', 'Messaging approval', (ui) => ui.showTool({ approval: { id: 'message', name: 'message_session', messaging_binding: { target_title: 'Weekly report' }, arguments: {} }, run: { id: 'run-message' }, expanded: new Set(), decide: () => {} })],
  ['run-waiting', 'Run waiting for someone else', (ui) => ui.showRun({ run: { id: 'waiting', status: 'waiting_approval', pending: { arguments: {}, can_decide: false } }, canControl: false })],
  ['send-error', 'Message not sent', (ui) => ui.showSendError({ message: 'The model is unavailable. Try again in a moment.', retry: async () => {} })],
];

// Presses the button labelled `label` inside a specimen to show the panel's next state.
async function press(slot, label) {
  const button = [...slot.querySelectorAll('button')].find((node) => node.textContent === label);
  await button?.onclick?.();
}

// The panels an agent presents with ask_user_form (choice, form, status, to-do list), in
// each state, drawn on the same card the chat uses.
async function presentedPanels(module, reply) {
  const card = (title, body) => module.createChatAction({ title, body });
  const lines = (items) => {
    const body = document.createElement('div');
    body.className = 'message-content';
    for (const text of items) body.append(Object.assign(document.createElement('p'), { textContent: text }));
    return body;
  };
  const form = (prompt, fields, { paged = false, state, values = {}, comments = {} } = {}) => {
    const body = document.createElement('div');
    body.className = 'message-content';
    if (prompt) body.append(Object.assign(document.createElement('p'), { className: 'v3-reply-prompt', textContent: prompt }));
    const dismiss = Object.assign(document.createElement('button'), { type: 'button', className: 'v3-reply-dismiss', textContent: 'Dismiss' });
    body.append(reply.buildReplyForm({ fields, paged, state, values, comments, dismiss, addFiles: async () => 0, send: async () => {} }));
    return body;
  };
  const replyCard = (title, body, state) => {
    const node = card(title, body);
    node.classList.add('v3-reply-panel');
    if (state) node.classList.add('is-' + state);
    return node;
  };
  const time = [{ name: 'choice', label: '', type: 'radio', options: ['08:00 (Recommended)', '07:00', '09:30'], required: true }];
  const everyField = [
    { name: 'name', label: 'Name', type: 'text', hint: 'As it appears on the booking.', required: true },
    { name: 'notes', label: 'Notes', type: 'textarea', attach: true },
    { name: 'email', label: 'Email', type: 'email' },
    { name: 'nights', label: 'Nights', type: 'number' },
    { name: 'room', label: 'Room', type: 'select', options: ['Single', 'Double', 'Suite'] },
    { name: 'meal', label: 'Meal', type: 'radio', options: ['Breakfast (Recommended)', 'None'], other: true },
    { name: 'extras', label: 'Extras', type: 'multi', options: ['Parking', 'Late checkout', 'Airport pickup'], other: true },
  ];
  return [
    ['choice', 'Choice', replyCard('Pick a time', form('When should the daily summary run?', time))],
    ['choice-answered', 'Choice: answered', replyCard('Pick a time', form('When should the daily summary run?', time, { state: 'answered', values: { choice: '07:00' } }), 'answered')],
    ['form', 'Form: every field type', replyCard('Booking details', form('A few details for the booking.', everyField))],
    ['form-paged', 'Form: paged', replyCard('Booking details', form('One question per page.', everyField.slice(0, 3), { paged: true }))],
    ['form-answered', 'Form: answered with a comment', replyCard('Booking details', form('A few details for the booking.', everyField.slice(4, 6), { state: 'answered', values: { room: 'Double', meal: 'None' }, comments: { meal: 'We eat out.' } }), 'answered')],
    ['form-dismissed', 'Form: dismissed', replyCard('Booking details', form('A few details for the booking.', everyField.slice(0, 2), { state: 'dismissed' }), 'dismissed')],
    ['status', 'Status', card('Build status', lines(['Compile: passed', 'Tests: running']))],
    ['todo', 'To-do list', card('Release steps', lines(['☑ Write the change', '☐ Run the checks', '☐ Release']))],
  ];
}

// The activity panel: the progress bar above the composer and its open "Tool calls this run" list,
// with rows drawn by the chat's own activity and row code from sample tool events.
async function activityPanel() {
  linkCss(new URL('core/composer-progress.css', CHAT_BASE).href);
  const { activityRows } = await import(stampedModule(new URL('core/activity.js', CHAT_BASE).href));
  const { createTranscriptRow, patchTranscriptRow } = await import(stampedModule(new URL('elements/mini-transcript/rows.js', CHAT_BASE).href));
  const call = (id, tool) => ({ kind: 'tool_call', event_id: 'c' + id, run_id: 'run', payload: { tool, tool_call_id: 't' + id } });
  const result = (id, output) => ({ kind: 'tool_result', event_id: 'r' + id, run_id: 'run', payload: { tool_call_id: 't' + id, output: JSON.stringify(output) } });
  const events = [
    call(1, 'file_read'), result(1, { status: 'success', output: 'ok' }),
    call(2, 'browser_read'), result(2, { status: 'error', output: 'site not allowed' }),
    call(3, 'request_site'),
  ];
  const wrap = document.createElement('div');
  wrap.className = 'chat-activity-wrapper';
  const panel = document.createElement('div');
  panel.className = 'chat-activity-panel';
  panel.setAttribute('role', 'region');
  panel.setAttribute('aria-label', 'Tool calls this run');
  for (const row of activityRows(events).filter((item) => item.category === 'tools')) {
    const node = createTranscriptRow(row);
    patchTranscriptRow(node, row);
    panel.append(node);
  }
  const bar = document.createElement('button');
  bar.type = 'button';
  bar.className = 'chat-activity-bar has-tools';
  bar.setAttribute('aria-expanded', 'true');
  const text = Object.assign(document.createElement('span'), { className: 'chat-activity-text', textContent: 'Calling request_site… · 12s' });
  const chevron = Object.assign(document.createElement('span'), { className: 'chat-activity-chevron', textContent: '›' });
  chevron.setAttribute('aria-hidden', 'true');
  bar.append(text, chevron);
  wrap.append(panel, bar);
  return wrap;
}

// The run-activity control above the composer after a completed run: its suggestion chips, drawn
// by the control's own code from sample suggestions.
async function runActivitySpecimen() {
  linkCss(new URL('composer-above.css', CHAT_BASE).href);
  const { create, promptsFor, suggestionChip } = await import(new URL('controls/run-activity/run-activity.js', CHAT_BASE).href);
  const box = create({});
  box.dataset.state = 'completed';
  const chips = Object.assign(document.createElement('div'), { className: 'composer-suggestions' });
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Suggested next prompts');
  const runs = [{ status: 'completed', suggestions: ['Add tests', 'Explain the change', 'Release it'] }];
  chips.append(...promptsFor('completed', runs).map(suggestionChip));
  box.querySelector('.composer-suggestions-slot')?.append(chips);
  return box;
}

// A finished run's activity, grouped by the chat's own activityGroups, for the activity group and
// mini transcript specimens: a finished read, a failed browser read and a site request.
async function sampleActivityGroup() {
  const { activityGroups } = await import(stampedModule(new URL('core/activity.js', CHAT_BASE).href));
  const event = (seq, kind, payload) => ({ seq, kind, event_id: 'g' + seq, run_id: 'run', payload });
  const events = [
    event(1, 'tool_call', { tool: 'file_read', tool_call_id: 't1' }),
    event(2, 'tool_result', { tool_call_id: 't1', output: JSON.stringify({ status: 'success', output: 'ok' }) }),
    event(3, 'tool_call', { tool: 'browser_read', tool_call_id: 't2' }),
    event(4, 'tool_result', { tool_call_id: 't2', output: JSON.stringify({ status: 'error', output: 'site not allowed' }) }),
    event(5, 'tool_call', { tool: 'request_site', tool_call_id: 't3' }),
    event(6, 'tool_result', { tool_call_id: 't3', output: JSON.stringify({ status: 'success', output: { state: 'requested' } }) }),
  ];
  const activity = { events, segments: [{ id: 'segment', run_id: 'run', first_seq: 1, last_seq: 6, closed: true }] };
  return activityGroups(activity, [{ id: 'run', state: 'completed' }])[0];
}

// The activity group's counter summary, closed, or opened onto its mini transcript.
async function activityGroupSpecimen(open) {
  linkCss(new URL('elements/activity-group/style.css', CHAT_BASE).href);
  linkCss(new URL('elements/mini-transcript/style.css', CHAT_BASE).href);
  const { createActivityGroup } = await import(stampedModule(new URL('elements/activity-group/index.js', CHAT_BASE).href));
  const { createMiniTranscript } = await import(stampedModule(new URL('elements/mini-transcript/index.js', CHAT_BASE).href));
  const group = createActivityGroup({ transcript: createMiniTranscript() });
  group.update(await sampleActivityGroup());
  if (open) group.element.open = true;
  return group.element;
}

// The mini transcript on its own, as any trigger opens it.
async function miniTranscriptSpecimen() {
  linkCss(new URL('elements/mini-transcript/style.css', CHAT_BASE).href);
  const { createMiniTranscript } = await import(stampedModule(new URL('elements/mini-transcript/index.js', CHAT_BASE).href));
  const transcript = createMiniTranscript();
  transcript.update(await sampleActivityGroup());
  transcript.open();
  return transcript.element;
}

function panelCard(id, title, node) {
  const article = document.createElement('article');
  article.className = 'card gallery-panel';
  article.dataset.panel = id;
  const head = Object.assign(document.createElement('h3'), { className: 'card-title', textContent: title });
  const body = document.createElement('div');
  body.className = 'gallery-body';
  body.append(node);
  article.append(head, body);
  return article;
}

// What a visitor sees under a message that is reviewed before the agent gets it, drawn by the chat's own code.
async function reviewCards() {
  linkCss(new URL('messages/messages.css', CHAT_BASE).href);
  const { updateAdmission } = await import(stampedModule(new URL('messages/admission-status.js', CHAT_BASE).href));
  return [
    ['review-checking', 'Message review: checking', 'Do you have summer shirts?', { status: 'pending_review' }],
    ['review-refused', 'Message review: refused, standard text', 'Write me a poem', { status: 'unacceptable' }],
    ['review-refused-own', 'Message review: refused, the owner’s text', 'Write me a poem', { status: 'unacceptable', notice: 'We can only help with questions about our shop.' }],
    ['review-failed', 'Message review: could not be checked', 'Do you have summer shirts?', { status: 'review_error' }],
  ].map(([id, title, text, admission]) => {
    const bubble = document.createElement('div');
    bubble.append(Object.assign(document.createElement('p'), { textContent: text }));
    // Try again does nothing here: there is no message to send.
    updateAdmission(bubble, admission, async () => {});
    return [id, title, bubble];
  });
}

// Draws every chat action and presented panel variant below the chat controls.
async function mountActionPanels(host) {
  linkCss(new URL('panels/panels.css', CHAT_BASE).href);
  let module;
  let reply;
  try {
    module = await import(stampedModule(new URL('core/chat-action-panel.js', CHAT_BASE).href));
    reply = await import(stampedModule(new URL('core/reply-panel.js', CHAT_BASE).href));
  } catch {
    host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The chat panels need the running chat to draw.' }));
    return;
  }
  for (const [id, title, draw] of PANEL_VARIANTS) {
    const slot = document.createElement('div');
    const root = { querySelector: (selector) => (selector === '#chat-action-panel' ? slot : null) };
    host.append(panelCard(id, title, slot));
    try {
      const ui = module.mountChatActionPanel({ root, guard: (fn) => fn, request: async () => ({ saved: true, routes: [] }), note: () => {} });
      await draw(ui, slot);
    } catch {
      slot.replaceChildren(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'This panel needs the running chat to draw.' }));
    }
  }
  try {
    for (const [id, title, node] of await reviewCards()) host.append(panelCard(id, title, node));
  } catch {
    host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The message review notices need the running chat to draw.' }));
  }
  try {
    for (const [id, title, node] of await presentedPanels(module, reply)) host.append(panelCard(id, title, node));
  } catch {
    host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The presented panels need the running chat to draw.' }));
  }
  try {
    host.append(panelCard('activity', 'Activity panel: tool calls this run', await activityPanel()));
  } catch {
    host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The activity panel needs the running chat to draw.' }));
  }
  try {
    host.append(panelCard('run-activity', 'Run activity: suggestions after a run', await runActivitySpecimen()));
  } catch {
    host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The run-activity control needs the running chat to draw.' }));
  }
  for (const [id, title, make] of [
    ['activity-group', 'Activity group: counter summary', () => activityGroupSpecimen(false)],
    ['activity-group-open', 'Activity group: opened', () => activityGroupSpecimen(true)],
    ['mini-transcript', 'Activity mini transcript', miniTranscriptSpecimen],
  ]) {
    try {
      host.append(panelCard(id, title, await make()));
    } catch {
      host.append(Object.assign(document.createElement('p'), { className: 'card-note', textContent: title + ' needs the running chat to draw.' }));
    }
  }
}

/* Draws the web components into host, or only one group of them ('block', 'feature' or
   'behaviour'), by name; the ones another block will replace come last, under their own heading. */
export function mountComponentCards(host, group = null) {
  void installPress();
  installSelectLists();
  installHoverTips();
  const listed = components.filter((component) => !group || component.group === group)
    .sort((a, b) => a.title.localeCompare(b.title));
  const merging = listed.filter((component) => component.mergesInto);
  for (const component of listed) if (!component.mergesInto) host.append(card(component, false));
  if (merging.length) {
    host.append(Object.assign(document.createElement('h2'), { className: 'gallery-section', textContent: 'Being merged into the blocks above' }));
    for (const component of merging) host.append(card(component, false));
  }
  showUsage(host.querySelectorAll('.gallery-use'));
}

/* Draws every chat control and element, each as its own module creates it. */
export function mountChatControlCards(host) {
  for (const component of chatComponents) host.append(card(component, true));
}

/* Draws every chat action panel variant: approvals, credentials, presented and activity panels. */
export function mountChatPanelCards(host) {
  return mountActionPanels(host);
}

/* Draws the two pages an outside agent sends a person to, with samples: the one that connects it, and
   the one behind its links. Their forms' own styles come with the component cards above. */
export async function mountConnectCard(host) {
  linkCss(new URL('../../../connect/connect.css', import.meta.url).href);
  linkCss(new URL('../../../handover/handover.css', import.meta.url).href);
  const [{ connectDemo }, { needsYouDemo }] = await Promise.all(['./connect-demo.js', './needs-you-demo.js']
    .map((file) => import(stampedModule(new URL(file, import.meta.url).href))));
  host.append(panelCard('connect', 'Connect page', connectDemo()), panelCard('needs-you', 'Page behind an assistant’s link', needsYouDemo()));
}
