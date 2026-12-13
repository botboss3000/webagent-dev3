// Run progress, ported as is from the old chat: the progress bar above the composer
// (web/chat/core/composer-progress.js, with this run's tool calls under it) and the activity
// groups and typing ellipsis in the transcript (web/chat/elements). Both keep their old markup;
// this file gives them the markup and run lists they expect.

import { mountComposerProgress } from '../core/composer-progress.js';
import { createChatElements } from '../elements/index.js';
import { idlePaused } from '../core/idle-pause.js';
import { isLive } from '../controls/session-dropdown/row.js';
import { paintSurface } from '../../components/appearance/appearance.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';
import { fontStack } from '../../components/appearance/fonts.js';

// Run states as the activity view names them (the old panel's paintActivity mapping).
const STATE = { completed: 'completed', failed: 'failed', stopped: 'cancelled', waiting_gate: 'finalizing' };
/* Paints the buttons in the band above the composer (the activity bar and any chip placed there)
   with chat-footer.json's chips.surface, the mount's resolved value; without one they keep their
   own look. A chip added later is painted when it arrives. */
function paintChips(surface, band) {
  const mount = surface.closest('[data-chat-mount]');
  const [profile = 'desktop'] = (mount?.dataset.chatMount || '').split('|');
  const agent = mount?.dataset.chatAgent || 'shared_default';
  void loadChatConfig('chat-footer.json', { agent, profile }).then((config) => {
    const spec = config?.chips?.surface;
    const font = fontStack(config?.chips?.font);
    const weight = Number(config?.chips?.weight);
    if ((!spec && !font && !weight) || !band.isConnected) return;
    // chips.font and chips.weight set the chips' type; chips.surface their paint.
    const paint = (button) => {
      if (spec) void paintSurface(button, spec, agentStylesOf(config));
      if (font) button.style.fontFamily = font;
      if (weight >= 100 && weight <= 900) button.style.fontWeight = String(Math.round(weight / 100) * 100);
    };
    band.querySelectorAll('button').forEach(paint);
    new MutationObserver((changes) => {
      for (const change of changes) {
        for (const node of change.addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.matches('button')) paint(node);
          node.querySelectorAll('button').forEach(paint);
        }
      }
    }).observe(band, { childList: true, subtree: true });
  });
}

// The old footer profile the progress control reads: the activity control centred above the pill.
const PROFILE = { idle_footer: { above_pill: { rows: [{ center: ['activity'] }] } } };

/**
 * Mounts progress for `sessionId` on a chat surface. `runs(items)` takes run snapshots,
 * `paint()` redraws activity after new transcript rows, `note(text)` shows a label until the
 * next run update. Runs are polled like the old shell's status poll: every 3 s while one is
 * busy, every 15 s otherwise. Each poll asks only for what changed since the drawn transcript
 * (client.poll); the 15 s poll stays as the catch-up path for a missed stream event.
 */
export function mountProgress(surface, sessionId, me, client, onSnapshot = () => {}) {
  const composer = surface.querySelector('#composer');
  const list = surface.querySelector('#chat-messages-inner');
  // The old control looks for these regions; above-pill is visible, the other two only carry
  // the classes it reads and writes.
  const root = document.createElement('div');
  root.className = 'chat-progress-root';
  root.innerHTML = '<div id="chat-above-pill" class="chat-above-pill"></div>'
    + '<div id="chat-input-area" hidden><div id="chat-input-row"></div></div>';
  composer.before(root);
  // The composer is absolute at the bottom and rebuilds its children, so the progress band
  // sits outside it and follows its height.
  const follow = new ResizeObserver(() => { root.style.bottom = composer.offsetHeight + 'px'; });
  follow.observe(composer);

  const isAdmin = () => me.is_admin === true;
  const progress = mountComposerProgress({ root, getProfile: () => PROFILE, isAdmin });
  paintChips(surface, root.querySelector('.chat-above-pill'));
  const elements = createChatElements({
    app: { get currentSessionId() { return sessionId; } },
    isAdmin,
    chatUiFlag: (key, fallback) => (key === 'show_activity_groups' ? true : fallback),
    cacheUser: () => me.user_id || '',
  });
  let latest = [];
  const paint = () => {
    try {
      elements.render({ sessionId, runs: latest.map((run) => ({ ...run, state: STATE[run.status] || run.status })) }, list);
    } catch (error) { console.warn('chat: activity unavailable', error); }
  };
  progress.open(sessionId);

  let timer = 0, stopped = false;
  const busy = () => latest.some((run) => isLive({ run_status: run.status }));
  const schedule = () => {
    clearTimeout(timer);
    if (!stopped) timer = setTimeout(poll, busy() ? 3000 : 15000);
  };
  async function poll() {
    // An unused tab asks the server for nothing; it polls again after the next input.
    if (idlePaused()) { schedule(); return; }
    try {
      const data = await client.poll(sessionId);
      runs(data.runs || []);
      onSnapshot(data);
    } catch { schedule(); }
  }
  function runs(items) {
    latest = items.filter((run) => !run.session_id || run.session_id === sessionId);
    client.updateRuns(latest.map((run) => ({ session_id: sessionId, ...run })));
    progress.update(latest);
    paint();
    schedule();
  }
  return {
    runs,
    paint,
    poll,
    band: root.querySelector('#chat-above-pill'),
    /** Stops the activity view's own refreshing while the tab is unused. */
    pause() { elements.disconnect(); },
    /** Polls again at once after the tab wakes. */
    resume() { void poll(); },
    note: (text) => { progress.note(text); if (text) { clearTimeout(timer); timer = setTimeout(poll, 1000); } },
    destroy() {
      stopped = true;
      clearTimeout(timer);
      follow.disconnect();
      progress.destroy();
      elements.disconnect();
      root.remove();
    },
  };
}
