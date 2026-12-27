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
import { makeCarousel } from '../../components/carousel/carousel.js';
import { activityState, promptsFor, suggestionChip } from '../controls/run-activity/run-activity.js';
import { looking } from '../../push/looking.js';

// Run states as the activity view names them (the old panel's paintActivity mapping).
const STATE = { completed: 'completed', failed: 'failed', stopped: 'cancelled', waiting_gate: 'finalizing' };
/* Paints the buttons in the progress note (the activity bar)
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
  // The strip at the top of the composer for approval cards, notices and staged files. The
  // composer keeps it across rebuilds (data-composer-keep), so the transcript's bottom gap counts it.
  const band = Object.assign(document.createElement('div'), { id: 'chat-footer-notices', className: 'chat-footer-notices' });
  band.dataset.composerKeep = '';
  composer.prepend(band);
  // The progress note sits wherever chat-footer.json places the progress control: it moves back
  // into that control after each composer rebuild and is off the page when no stage places it.
  const holder = Object.assign(document.createElement('div'), { className: 'chat-progress' });
  // The run-activity control's suggestions: one-click next prompts (session.js sends them), a
  // wrapping row that scrolls sideways as a carousel on narrow screens.
  const chips = Object.assign(document.createElement('div'), { className: 'composer-suggestions' });
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Suggested next prompts');
  const stopCarousel = makeCarousel(chips);
  let latest = [], noting = false, shown = '', statusRead = '';
  // Sets the run-activity control's state from the newest run and redraws its suggestions.
  const paintActivity = () => {
    const box = composer.querySelector('.composer-run-activity');
    if (!box) return;
    const live = (run) => !run.parked && isLive({ run_status: run.status });
    const state = activityState(latest, live, noting);
    box.dataset.state = state;
    let failed = null;
    try { failed = JSON.parse(box.dataset.failedPrompts || 'null'); } catch { /* the default prompts */ }
    // A reader who cannot send, or a joined staff member (whose reply starts no run), is offered none.
    const { can_send: canSend, operator_reply: operator } = surface.chatAccess || {};
    const list = canSend === false || operator === true ? [] : promptsFor(state, latest, failed || undefined);
    const key = list.join('\n');
    if (key === shown) return;
    shown = key;
    chips.replaceChildren(...list.map(suggestionChip));
  };
  const place = () => {
    const slot = composer.querySelector('.composer-progress-slot');
    if (!slot) holder.remove();
    else if (holder.parentElement !== slot) slot.append(holder);
    const tray = composer.querySelector('.composer-suggestions-slot');
    if (!tray) chips.remove();
    else if (chips.parentElement !== tray) tray.append(chips);
    paintActivity();
  };
  const follow = new MutationObserver(place);
  follow.observe(composer, { childList: true, subtree: true });
  place();

  const isAdmin = () => me.is_admin === true;
  const progress = mountComposerProgress({ host: holder, isAdmin });
  paintChips(surface, holder);
  paintChips(surface, chips);
  const elements = createChatElements({
    app: { get currentSessionId() { return sessionId; } },
    isAdmin,
    chatUiFlag: (key, fallback) => (key === 'show_activity_groups' ? true : fallback),
    cacheUser: () => me.user_id || '',
  });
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
    if (stopped) return;
    if (idlePaused()) { schedule(); return; }
    try {
      // A queued run of this tab asks for the reader's place in the agent's people line.
      const data = await client.poll(sessionId, {
        line: latest.some((run) => run.status === 'queued'),
        // A push notification about this chat waits or stays quiet while the person looks.
        looking: looking(surface, me),
      });
      progress.line?.(Number.isInteger(data.line_place) ? data.line_place : null);
      runs(data.runs || []);
      onSnapshot(data);
    } catch { schedule(); }
  }
  function runs(items) {
    latest = items.filter((run) => !run.session_id || run.session_id === sessionId);
    client.updateRuns(latest.map((run) => ({ session_id: sessionId, ...run })));
    progress.update(latest);
    noting = false;
    paintActivity();
    paint();
    schedule();
  }
  return {
    runs,
    paint,
    poll,
    band,
    /** Stops the activity view's own refreshing while the tab is unused. */
    pause() { elements.disconnect(); },
    /** Ends the reading for good: the chat is no longer open to this reader. */
    stop() { stopped = true; clearTimeout(timer); elements.disconnect(); runs([]); },
    /** Reads the runs once more when the session row shows a finished run's saved status: its
     * suggestions are saved with it, a moment after the run's last poll. */
    statusSaved(row) {
      if (!row?.flag_run_id || row.notification_pending || row.flag_run_id === statusRead) return;
      statusRead = row.flag_run_id;
      if (composer.querySelector('.composer-run-activity')) void poll();
    },
    /** Polls again at once after the tab wakes. */
    resume() { void poll(); },
    note: (text) => { progress.note(text); noting = Boolean(text); paintActivity(); if (text) { clearTimeout(timer); timer = setTimeout(poll, 1000); } },
    destroy() {
      stopped = true;
      clearTimeout(timer);
      follow.disconnect();
      progress.destroy();
      elements.disconnect();
      holder.remove();
      stopCarousel();
      chips.remove();
      band.remove();
    },
  };
}
