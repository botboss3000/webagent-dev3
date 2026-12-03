// Component gallery: lists every component in components.js and shows it live.
// Administrators only — this page lives under web/admin/, which the server gates.
//
// The chat components were removed with the chat panel, so the specimens here are
// the frame primitives; a ported component adds its specimen when it lands.

import { makeCarousel } from '../../components/carousel/carousel.js';
import { stretchable } from '../../components/rubber-band/rubber-band.js';
import { components, chatComponents } from '../../components/components.js';
import { agentAvatarHtml } from '../../components/agent-avatar/agent-avatar.js';
import { icon, iconNames } from '../../components/icon/icon.js';
import { installPress } from '../../components/press/press.js';
import { applySurface, loadSharedStyles, resolveSurface } from '../../components/appearance/appearance.js';

// One specimen per component id. A component without a specimen is still listed,
// with a note saying so, so the gallery can never quietly skip a component.
const SPECIMENS = {
  'agent-avatar': `
    <div class="g-row">
      ${agentAvatarHtml({ name: 'WebAgent', avatar_color: '#1D4ED8' }, 24)}
      ${agentAvatarHtml({ name: 'Builds', avatar_color: '#15803D' }, 24)}
      ${agentAvatarHtml({ name: 'Notes', avatar_color: '#B91C1C' }, 24)}
    </div>`,
  // Every recipe in config/web/styles.json, painted by the appearance resolver itself, with the
  // keys it sets. A new recipe or key shows up here without editing the gallery.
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
  popover: `
    <div class="popover is-open" style="position: static; width: 240px;" role="listbox" aria-label="Specimen">
      <div style="padding: 10px 12px;"><b>Ask</b><br><small>Investigate and recommend.</small></div>
      <div style="padding: 10px 12px;"><b>Plan</b><br><small>Agree the plan first.</small></div>
    </div>`,
  'session-menu': `
    <div class="popover is-open" style="position: static; width: max-content;" role="menu" aria-label="Specimen">
      <div class="session-menu">
        <button type="button" class="session-menu-item"><span>Pin session</span></button>
        <button type="button" class="session-menu-item"><span>Rename session</span></button>
        <button type="button" class="session-menu-item is-danger"><span>Archive session</span></button>
      </div>
    </div>`,
  badge: `
    <div class="g-row">
      <span class="badge">Default</span>
      <span class="badge badge-live">Live</span>
      <span class="badge badge-count">3 sessions</span>
      <span class="avatar avatar-sm">W</span>
      <span class="avatar avatar-accent">A</span>
    </div>`,
  button: `
    <div class="g-row">
      <button type="button" class="btn">Default</button>
      <button type="button" class="btn btn-primary">Primary</button>
      <button type="button" class="btn btn-quiet">Quiet</button>
      <button type="button" class="btn btn-danger">Danger</button>
      <button type="button" class="btn btn-sm">Small</button>
      <button type="button" class="btn" disabled>Disabled</button>
    </div>`,
  card: `
    <div class="card">
      <div class="card-head"><h3 class="card-title">Card title</h3></div>
      <p class="card-hint">One idea, one bordered surface.</p>
    </div>`,
  elevation: `
    <div class="g-row">
      <div class="card elevation-1">1</div>
      <div class="card elevation-2">2</div>
      <div class="card elevation-3">3</div>
      <div class="card elevation-4">4</div>
    </div>`,
  grid: `
    <div class="grid grid-narrow">
      <div class="card">One</div>
      <div class="card">Two</div>
      <div class="card">Three</div>
    </div>`,
  stack: `
    <div class="stack stack-tight">
      <div class="card">First block</div>
      <div class="card">Second block</div>
    </div>`,
  'control-box': `
    <div class="g-row" style="background: var(--bg-tint); border-radius: var(--r-pill); --control-space: 4px; gap: 0; width: max-content">
      ${['plus', 'sidebar', 'message']
        .map((name) => `<button type="button" class="sidebar-button" data-control-box aria-label="${name}" style="background: var(--bg-0)">${icon(name, 18)}</button>`)
        .join('')}
    </div>`,
  press: `
    <div class="g-row">
      <button type="button" class="sidebar-button" aria-label="Round press">${icon('plus', 18)}</button>
      <button type="button" class="btn">Wide press</button>
    </div>`,
  'sidebar-button': `
    <button type="button" class="sidebar-button" aria-label="Menu" title="Menu">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3.5"/><path d="M9.5 3v18"/></svg>
    </button>`,
  list: `
    <div class="list">
      <button type="button" class="list-row">
        <span class="list-text"><span class="list-title">First row</span><span class="list-hint">With a hint line</span></span>
        <span class="list-trailing">2m</span>
      </button>
      <button type="button" class="list-row">
        <span class="list-text"><span class="list-title">Second row</span></span>
        <span class="list-trailing">1h</span>
      </button>
    </div>`,
  stat: `
    <div class="stat-row">
      <div class="stat"><span class="stat-label">Sessions</span><span class="stat-value">128</span><span class="stat-note">last 7 days</span></div>
      <div class="stat"><span class="stat-label">Tokens</span><span class="stat-value">1.2M</span><span class="stat-note">in and out</span></div>
    </div>`,
  tile: `
    <div class="tiles">
      <button type="button" class="tile"><span class="tile-head"><span class="tile-title">Identity</span></span><span class="tile-hint">Name, avatar and chat modes</span></button>
      <button type="button" class="tile"><span class="tile-head"><span class="tile-title">Models</span></span><span class="tile-hint">Assignments and connections</span></button>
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
  refresh: `
    <div class="g-row">
      <svg viewBox="0 0 48 48" width="44" height="44" aria-hidden="true">
        <path class="ptr-arc ptr-arc-soft" d="M24,7 A17,17 0 1,1 10.3,15.3 L15.5,10.5" stroke-dasharray="98" stroke-dashoffset="40"/>
        <path class="ptr-arc ptr-arc-hard" d="M24,7 A17,17 0 1,1 10.3,15.3 L15.5,10.5" stroke-dasharray="98" stroke-dashoffset="98"/>
      </svg>
      <span class="ptr-hint show">Hard refresh</span>
    </div>`,
};

const CHAT_BASE = new URL('../../chat/', import.meta.url);

// A chat component's own stylesheet, added once, so its specimen paints as it does in the chat.
function linkCss(href) {
  if (document.querySelector(`link[href="${href}"]`)) return;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
}

// A chat specimen is the control or element its own module creates.
async function chatSpecimen(component, body) {
  if (component.css) linkCss(new URL(component.css, CHAT_BASE).href);
  try {
    const module = await import(new URL(component.js, CHAT_BASE).href);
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
  return article;
}

/* Draws one card per component in the inventory into host: the one renderer behind both the
   standalone gallery page and the Components page inside the app's panel. */
export function mountGallery(host) {
  void installPress();
  for (const component of components) host.append(card(component, false));
  const heading = document.createElement('h2');
  heading.className = 'gallery-section';
  heading.textContent = 'Chat controls and elements';
  host.append(heading);
  for (const component of chatComponents) host.append(card(component, true));
}

function boot() {
  const host = document.getElementById('gallery-grid');
  if (!host) return;
  mountGallery(host);
  const count = document.getElementById('gallery-count');
  if (count) count.textContent = String(components.length + chatComponents.length);
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', boot, { once: true });
} else {
  boot();
}
