// Builds the chat header: three rows of three cells filled from
// config/web/chat/chat-header.json. A control the config does not name is not rendered,
// and a row with no controls takes no space. Profiles are the same four blocks as the
// composer, so a control can appear in one view and not in another.

import { paintSurface } from '../../components/appearance/appearance.js';
import { applyControlBoxes } from '../../components/control-box/control-box.js';

const CONFIG = '/config/web/chat/chat-header.json';

// What a header control without its own surface block looks like: a solid circle in the page
// background colour, no border, with the theme's text colour (black in light, white in dark).
const CONTROL_DEFAULT = { style: 'plain', fill: 'page', ink: 'theme', radius_px: 'pill' };

const CONTROLS = {
  sidebar: () => import('../controls/sidebar/sidebar.js'),
  'session-title': () => import('../controls/session-title/session-title.js'),
  more: () => import('../controls/more/more.js'),
};

const ROWS = 3;
const CELLS = ['left', 'center', 'right'];

/* Objects merge, arrays replace, null inherits — the rule the config documents. */
function merge(base, override) {
  if (override === null || override === undefined) return base;
  if (Array.isArray(override)) return override;
  if (typeof override !== 'object') return override;
  const merged = { ...(base || {}) };
  for (const [key, value] of Object.entries(override)) {
    merged[key] = merge(base?.[key], value);
  }
  return merged;
}

async function loadConfig() {
  try {
    const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
    if (!response.ok) return null;
    return await response.json();
  } catch {
    return null;
  }
}

function headerProfile(config) {
  const common = config?.common || {};
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  return merge(common, config?.[narrow ? 'mobile' : 'desktop'] || {});
}

async function control(id) {
  const load = CONTROLS[id];
  if (!load) return null;
  try {
    const module = await load();
    return module.create ? module.create() : null;
  } catch {
    return null;
  }
}

// A row with a surface block but no fill or radius of its own: transparent, pill ends (CSS).
const ROW_DEFAULT = { style: 'plain', fill: null, ink: 'inherit' };

/* Mounts the header into the region the chat partial provides (.chat-panel-head). */
export async function mountChatHeader(host) {
  if (!host || host.dataset.mounted === 'yes') return host;
  const profile = headerProfile(await loadConfig());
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
  return host;
}
