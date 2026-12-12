// Builds the chat header: three rows of three cells filled from
// config/web/chat/chat-header.json, resolved for the mount's profile and agent
// (components/chat-config). A control the config does not name is not rendered, and a row with
// no controls takes no space. Each profile has its own block, so a control can appear in one
// view and not in another.

import { paintSurface as paintWithStyles } from '../../components/appearance/appearance.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';
import { applyControlBoxes } from '../../components/control-box/control-box.js';
import { createControl } from '../controls/registry.js';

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

const ROWS = 3;
const CELLS = ['left', 'center', 'right'];

// The rows when chat-header.json cannot be read: the header keeps its session title.
const BUILT_IN = { rows: [{ left: [], center: [], right: ['session-title'] }] };

async function control(id, settings = {}) {
  return createControl(id, settings);
}

// A row with a surface block but no fill or radius of its own: transparent, pill ends (CSS).
const ROW_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

/* Mounts the header into the region the chat partial provides (.chat-panel-head). */
export async function mountChatHeader(host, profileName = 'desktop', agent = '') {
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
        const settings = profile?.controls?.[id] || {};
        const element = await control(id, settings);
        if (element) {
          element.dataset.chatControl = id;
          cell.append(element);
        }
      }
      row.append(cell);
    }
    if (!row.querySelector('button')) continue;
    grid.append(row);
    // An optional row surface paints the row as a pill behind its controls; none is transparent.
    if (spec.surface) void paintSurface(row, { ...ROW_DEFAULT, ...spec.surface });
  }

  // Size, space and touch target for every control (see control-box.js).
  applyControlBoxes(
    grid,
    profile?.controls || {},
    [...grid.querySelectorAll('[data-chat-control]')],
    (id) => grid.querySelector(`[data-chat-control="${id}"]`),
  );
  host.replaceChildren(grid);
  // Every placed control is painted: its own surface block, else the solid default.
  for (const element of grid.querySelectorAll('[data-chat-control]')) {
    void paintSurface(element, profile?.controls?.[element.dataset.chatControl]?.surface || CONTROL_DEFAULT);
  }
  host.dataset.mounted = 'yes';
  // A header carrying window buttons replaces the corner window's own bar (chat/widget/window.js).
  const windowControls = !!grid.querySelector('.chat-window-btn');
  host.dispatchEvent(new CustomEvent('chat:window', { bubbles: true, detail: { action: 'controls', present: windowControls } }));
  return host;
}
