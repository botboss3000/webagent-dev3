// The component inventory. The gallery and the pages both read this list, and a
// fixture checks it against the folders on disk, so it cannot drift silently.
//
// These are the frame primitives. The chat components were removed with the
// chat panel; they come back one at a time, each added here when it lands.

export const components = [
  {
    id: 'agent-avatar',
    title: 'Agent avatar',
    summary: 'The default identity mark: the first letter of an agent name on the colour stored with that agent.',
    js: 'agent-avatar/agent-avatar.js',
  },
  {
    id: 'appearance',
    title: 'Appearance',
    summary: 'Resolves a surface block into paint: fill, border, elevation, blur and ink.',
    js: 'appearance/appearance.js',
  },
  {
    id: 'chat-config',
    title: 'Chat configuration',
    summary: 'The one browser reader of the chat\'s config files: asks the server for a file resolved for an agent and a mount profile, revalidates by ETag, keeps the last few in memory, and settles { light, dark } pairs by theme.',
    js: 'chat-config/chat-config.js',
  },
  {
    id: 'control-box',
    title: 'Control box',
    summary: 'Size, surrounding space and touch target shared by every chat control (size_px, space_px, hit_px).',
    css: 'control-box/control-box.css',
    js: 'control-box/control-box.js',
  },
  {
    id: 'popover',
    title: 'Popover',
    summary: 'A floating panel anchored to its trigger: placement kept on screen, outside press and Escape to dismiss, blur-and-rise motion.',
    css: 'popover/popover.css',
    js: 'popover/popover.js',
  },
  {
    id: 'session-menu',
    title: 'Session menu',
    summary: 'The session options (pin, rename, flag, archive, ids) in a popover, opened by right-click or long-press on a row.',
    css: 'session-menu/session-menu.css',
    js: 'session-menu/session-menu.js',
  },
  {
    id: 'badge',
    title: 'Badge and avatar',
    summary: 'Small status pill and the identity circle it sits beside.',
    css: 'badge/badge.css',
  },
  {
    id: 'button',
    title: 'Button',
    summary: 'The one clickable primitive: default, primary, quiet, danger, small.',
    css: 'button/button.css',
  },
  {
    id: 'card',
    title: 'Card',
    summary: 'Bordered surface holding one idea; every other block composes it.',
    css: 'card/card.css',
  },
  {
    id: 'elevation',
    title: 'Elevation',
    summary: 'Shadow levels for surfaces above the backdrop: ambient plus contact.',
    css: 'elevation/elevation.css',
  },
  {
    id: 'grid',
    title: 'Grid',
    summary: 'Wrapping columns for cards and tiles; the gap comes from the spacing scale.',
    css: 'grid/grid.css',
  },
  {
    id: 'icon',
    title: 'Icon',
    summary: 'Inline SVG icon set; no icon library and no external files.',
    js: 'icon/icon.js',
  },
  {
    id: 'list',
    title: 'List',
    summary: 'Rows of one thing each, with an optional hint and trailing slot.',
    css: 'list/list.css',
  },
  {
    id: 'scrollbars',
    title: 'Scrollbars',
    summary: 'The shared rounded accent scrollbar on every scroller and device, no arrows, transparent track; it shows while its scroller moves or the pointer nears its edge, and each scroller keeps the bar\'s room before it needs the bar.',
    css: 'scrollbars/scrollbars.css',
    js: 'scrollbars/scrollbars.js',
  },
  {
    id: 'press',
    title: 'Press',
    summary: 'Android-style press: shrink and a fading tint on down, spring back and fade out on release, vibration on touch, cancel on drag-off.',
    css: 'press/press.css',
    js: 'press/press.js',
  },
  {
    id: 'refresh',
    title: 'Refresh',
    summary: 'Two-stage pull to refresh or hard refresh, plus the header hard-refresh button.',
    css: 'refresh/refresh.css',
    js: 'refresh/refresh.js',
  },
  {
    id: 'sidebar-button',
    title: 'Sidebar button',
    summary: 'Round icon button that asks the host to open the sidebar via shell:sidebar.',
    js: 'sidebar-button/sidebar-button.js',
  },
  {
    id: 'stack',
    title: 'Stack',
    summary: 'Vertical rhythm between a page\'s blocks; the gap comes from the spacing scale.',
    css: 'stack/stack.css',
  },
  {
    id: 'stat',
    title: 'Stat',
    summary: 'One number with its label, for dashboards.',
    css: 'stat/stat.css',
  },
  {
    id: 'tile',
    title: 'Tile',
    summary: 'Compact clickable card for dashboard and settings areas.',
    css: 'tile/tile.css',
  },
];

export function componentById(id) {
  return components.find((component) => component.id === id) || null;
}
