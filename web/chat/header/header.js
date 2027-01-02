// Builds the chat header: three rows of three cells filled from
// config/web/chat/chat-header.json, resolved for the mount's profile and agent
// (components/chat-config). A control the config does not name is not rendered, and a row with
// no controls takes no space. Each profile has its own block, so a control can appear in one
// view and not in another.

import { paintSurface as paintWithStyles } from '../../components/appearance/appearance.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';
import { applyControlBoxes } from '../../components/control-box/control-box.js';
import { createControl } from '../controls/registry.js';
import { fontStack } from '../../components/appearance/fonts.js';

// What a header control without its own surface block looks like: the shared floating tinted
// glass treatment, with the theme's text colour.
const CONTROL_DEFAULT = {
  style: 'floating',
  fill: 'tint',
  fill_alpha: 0.5,
  backdrop: { blur_px: 10, saturate: 1 },
  elevation: 4,
  highlight: 'top',
  ink: 'theme',
  radius_px: 'pill',
};

// buttons.style: one look for every header control (chat-header.json). Plain and outline take
// the header's ink, so they read on a coloured band (band.surface.ink).
const BUTTON_STYLES = {
  plain: () => ({ style: 'plain', fill: null, border: null, elevation: 0, ink: 'inherit' }),
  chip: () => CONTROL_DEFAULT,
  outline: (buttons) => ({ style: 'plain', fill: null, border: 'line', elevation: 0, ink: 'inherit', radius_px: buttons.radius_px ?? 'pill' }),
};

const number = (value, min, max) => (typeof value === 'number' && Number.isFinite(value) ? Math.min(max, Math.max(min, value)) : null);

/* The header's own look: band (surface and row gap), the divider line under it, and the title
   type that agent-name and session-title read through custom properties (header.css). */
function applyHeaderStyle(host, grid, profile, paintSurface) {
  const band = profile?.band || {};
  if (band.surface) {
    host.dataset.headerBand = 'yes';
    // The band's padding goes on its rows, so the divider under them spans the band.
    const { padding_px: room, ...paint } = band.surface;
    const sides = [room].flat();
    if (sides.length && sides.every((side) => typeof side === 'number')) grid.style.padding = sides.map((side) => `${side}px`).join(' ');
    void paintSurface(host, { style: 'plain', ...paint });
  }
  const gap = number(band.gap_px, 0, 32);
  if (gap !== null) grid.style.gap = gap + 'px';
  const divider = profile?.divider || {};
  if (divider.surface) {
    const line = document.createElement('div');
    line.className = 'chat-head-divider';
    line.setAttribute('aria-hidden', 'true');
    const inset = number(divider.inset_px, 0, 200) ?? 0;
    line.style.marginInline = inset + 'px';
    // Placed once the grid is in the host (mountChatHeader replaces the host's children).
    queueMicrotask(() => grid.after(line));
    // Only the top border draws: the line is a zero-height box.
    void paintSurface(line, { style: 'plain', fill: null, ...divider.surface }).then(() => {
      line.style.borderBottom = line.style.borderLeft = line.style.borderRight = 'none';
      line.style.borderRadius = '0';
    });
  }
  const title = profile?.title || {};
  const set = (name, value) => (value === null || value === undefined ? host.style.removeProperty(name) : host.style.setProperty(name, value));
  const weight = number(title.weight, 100, 900);
  const size = number(title.size_px, 10, 40);
  const spacing = number(title.letter_spacing_em, -0.1, 0.5);
  set('--chat-head-title-weight', weight === null ? null : String(Math.round(weight / 100) * 100));
  set('--chat-head-title-size', size === null ? null : size + 'px');
  set('--chat-head-title-spacing', spacing === null ? null : spacing + 'em');
  set('--chat-head-title-case', title.uppercase === true ? 'uppercase' : null);
  set('--chat-head-title-font', fontStack(title.font));
  host.dataset.headerAlign = title.align === 'center' ? 'center' : 'start';
}

const ROWS = 3;
const CELLS = ['left', 'center', 'right'];
// Not loaded in a chat without sharing (chat.js, `transport.sharing`).
const SHARING = ['share', 'request-help', 'people'];

// The rows when chat-header.json cannot be read: the header keeps its session title.
const BUILT_IN = { rows: [{ left: [], center: [], right: ['session-title'] }] };

async function control(id, settings = {}) {
  return createControl(id, settings);
}

// A row with a surface block but no fill or radius of its own: transparent, pill ends (CSS).
const ROW_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

/* Mounts the header into the region the chat partial provides (.chat-panel-head); `unshared` marks
   a chat that has no sharing. */
export async function mountChatHeader(host, profileName = 'desktop', agent = '', unshared = false) {
  if (!host || host.dataset.mounted === 'yes') return host;
  const profile = await loadChatConfig('chat-header.json', { agent, profile: profileName, fallback: BUILT_IN });
  const paintSurface = (element, surface) => paintWithStyles(element, surface, agentStylesOf(profile));
  const rows = profile.rows || [];

  const grid = document.createElement('div');
  grid.className = 'chat-head-grid';

  for (let index = 0; index < ROWS; index += 1) {
    const spec = rows[index] || {};
    const row = document.createElement('div');
    row.className = 'chat-head-row';
    row.dataset.chatHeadRow = String(index);
    for (const cellName of CELLS) {
      const cell = document.createElement('div');
      cell.className = `chat-head-cell chat-head-cell-${cellName}`;
      cell.dataset.chatHeadCell = cellName;
      for (const id of spec[cellName] || []) {
        if (unshared && SHARING.includes(id)) continue;
        const settings = profile?.controls?.[id] || {};
        const element = await control(id, settings);
        if (element && ['agent-details', 'agent-name', 'agent-avatar'].includes(id)) element.dataset.chatPlain = 'yes';
        if (element) {
          element.dataset.chatControl = id;
          cell.append(element);
        }
      }
      row.append(cell);
    }
    if (!row.querySelector('[data-chat-control]')) continue;
    grid.append(row);
    // An optional row surface paints the row as a pill behind its controls; none is transparent.
    if (spec.surface) void paintSurface(row, { ...ROW_DEFAULT, ...spec.surface });
  }

  applyHeaderStyle(host, grid, profile, paintSurface);
  // Size, space and touch target for every control (see control-box.js).
  applyControlBoxes(
    grid,
    profile?.controls || {},
    [...grid.querySelectorAll('[data-chat-control]:not([data-chat-plain])')],
    (id) => grid.querySelector(`[data-chat-control="${id}"]`),
  );
  host.replaceChildren(grid);
  // Every placed control is painted: the header's buttons.style when set, else its own surface
  // block, else the floating default. The agent's details, name and avatar are not buttons: only the avatar's own surface paints.
  const shared = BUTTON_STYLES[profile?.buttons?.style]?.(profile.buttons);
  for (const element of grid.querySelectorAll('[data-chat-control]')) {
    if (element.dataset.chatPlain === 'yes') {
      const id = element.dataset.chatControl;
      const avatar = id === 'agent-avatar' ? element : id === 'agent-details' ? element.querySelector('.chat-agent-avatar') : null;
      const own = avatar && profile.controls?.[id]?.surface;
      if (own) void paintSurface(avatar, own);
      continue;
    }
    void paintSurface(element, shared || profile?.controls?.[element.dataset.chatControl]?.surface || CONTROL_DEFAULT);
  }
  host.dataset.mounted = 'yes';
  return host;
}
