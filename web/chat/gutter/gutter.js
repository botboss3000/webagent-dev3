// The gutter under a message: a row of small actions, in the order chat-messages.json lists for
// that side (user or agent). It starts hidden and a press on the bubble shows it
// (gutter-visibility.js). Each action lives in its own file under actions/; the More menu in
// more-menu.js. Read-aloud is not part of the web chat.
import { isAdministrator } from '../core/administrator.js';
import { iconButton } from './controls.js';
import { timeControl } from './actions/time.js';
import { copyAction, fullViewAction, collapseAction } from './actions/basic.js';
import { historyAction } from './actions/history.js';
import { moreRows, openMoreMenu } from './more-menu.js';
import { bindGutterVisibility } from './gutter-visibility.js';

const DEFAULT_ORDER = {
  user: ['time', 'full_view', 'copy', 'undo', 'more'],
  agent: ['time', 'full_view', 'collapse', 'copy', 'fork', 'more'],
};

/**
 * Builds the gutter for `message` under `bubble`, or null when gutters are off for this side.
 * `config` is the gutters block of chat-messages.json. `ctx` is { getText, history, canWrite,
 * getRun, refresh } from the session the transcript belongs to.
 */
export function createGutter({ message, role, bubble, config, ctx }) {
  const side = config[role] || {};
  if (config.enabled === false || side.enabled === false) return null;
  const gutter = document.createElement('div');
  gutter.className = 'turn-gutter';
  gutter.id = `message-gutter-${message.id || Math.random().toString(36).slice(2)}`;
  for (const name of side.order || DEFAULT_ORDER[role]) {
    const entry = side.controls?.[name];
    if (entry === false || entry?.enabled === false) continue;
    let control = null;
    if (name === 'time') control = timeControl(message.created_at);
    else if (name === 'full_view') control = fullViewAction(bubble);
    else if (name === 'copy') control = copyAction(ctx.getText);
    else if (name === 'collapse') control = collapseAction(bubble);
    else if (name === 'undo' && role === 'user' && ctx.own !== false) control = historyAction('undo', message, ctx.history, ctx);
    else if (name === 'fork' && role === 'agent') control = historyAction('fork', message, ctx.history, ctx);
    else if (name === 'more') {
      // This side's own More list, else the one both sides share.
      const more = side.more ? { order: side.more } : config.more_menu || {};
      if (!moreRows(role, more).length && !isAdministrator()) continue;
      control = iconButton('More', 'ellipsis', (button) => openMoreMenu(button, message, role, more, ctx));
      control.setAttribute('aria-haspopup', 'menu');
      control.setAttribute('aria-expanded', 'false');
    }
    if (!control) continue;
    if (entry?.locked) { control.disabled = true; control.title = entry.locked_message || 'Unavailable'; }
    control.dataset.gutterControl = name;
    gutter.append(control);
  }
  if (!gutter.childElementCount) return null;
  bindGutterVisibility(bubble, gutter, config);
  return gutter;
}
