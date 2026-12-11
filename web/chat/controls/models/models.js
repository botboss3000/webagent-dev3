// Models: the chat's model and effort. As a Chat options row (panelItem) it shows the current
// model and opens the agent's model list with Back; under the list an effort slider shows the
// chosen model's levels. As a bar button (create) it shows the model name and opens the same row.
// It reads GET /sessions/{id}/controls and saves with PUT /sessions/{id}/model (client.model).

import { createControlPanel } from '../../../components/control-popover-panel/control-popover-panel.js';
import { icon } from '../../../components/icon/icon.js';
import { openOptionsPanel, optionList, optionRow } from '../chat-options/panel.js';

const CSS = new URL('./models.css', import.meta.url).href;
if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));

/* The model entry the session uses now: its saved entry, else the mode default (entry_id null). */
function current(state) {
  const id = state?.model?.entry_id ?? null;
  return state?.models?.find((model) => (model.entry_id ?? null) === id) || state?.models?.find((model) => model.entry_id == null) || null;
}

/* The effort shown for a model: the saved one when it applies, else the model's default. */
function effortOf(state, model) {
  const saved = state?.model?.effort;
  return model?.efforts?.includes(saved) ? saved : model?.default_effort || '';
}

function requestId() {
  return globalThis.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

/* Saves a model and effort for the session, repaints every Models bar button and returns the fresh controls. */
async function save(context, state, entryId, effort) {
  const body = { entry_id: entryId, expected_revision: state.model?.revision ?? 0, client_request_id: requestId() };
  if (effort) body.effort = effort;
  try {
    await context.client.model(context.session, body);
  } catch (error) {
    context.note(error.message);
  }
  context.invalidate();
  repaint(context.surface);
  return context.state().catch(() => state);
}

/* The effort slider: a horizontal track with one circle per level of the model, the chosen level
   filled and the model's default level marked Default. */
function effortSlider(model, chosen, pick) {
  const wrap = document.createElement('div');
  wrap.className = 'chat-options-effort';
  const head = document.createElement('div');
  head.className = 'chat-options-effort-head';
  head.innerHTML = `<span class="chat-options-effort-icon">${icon('gauge', 16)}</span><span class="chat-options-effort-title">Effort</span><span class="chat-options-effort-value"></span>`;
  head.querySelector('.chat-options-effort-value').textContent = chosen === model.default_effort ? `${chosen} · Default` : chosen;
  const track = document.createElement('div');
  track.className = 'chat-options-effort-track';
  track.setAttribute('role', 'radiogroup');
  track.setAttribute('aria-label', 'Effort');
  track.style.setProperty('--levels', String(model.efforts.length));
  track.style.setProperty('--chosen', String(Math.max(0, model.efforts.indexOf(chosen))));
  model.efforts.forEach((level, index) => {
    const stop = document.createElement('button');
    stop.type = 'button';
    stop.className = 'chat-options-effort-stop';
    stop.setAttribute('role', 'radio');
    stop.setAttribute('aria-checked', String(level === chosen));
    stop.tabIndex = level === chosen ? 0 : -1;
    stop.innerHTML = '<span class="chat-options-effort-dot"></span><span class="chat-options-effort-name"></span><span class="chat-options-effort-default"></span>';
    stop.querySelector('.chat-options-effort-name').textContent = level;
    if (level === model.default_effort) stop.querySelector('.chat-options-effort-default').textContent = 'Default';
    stop.addEventListener('click', () => { if (level !== chosen) pick(level); });
    // Arrow keys move along the levels, as a slider does.
    stop.addEventListener('keydown', (event) => {
      const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[event.key];
      if (!step) return;
      event.preventDefault();
      const next = model.efforts[index + step];
      if (next) pick(next);
    });
    track.append(stop);
  });
  wrap.append(head, track);
  return wrap;
}

/* The Model view: the agent's models, and under them the chosen model's effort slider. Picking a
   model saves it at that model's default effort and stays in the view; the list keeps its nodes
   and scroll, and only the ticks and the slider are redrawn. */
function modelView(context, initial) {
  let state = initial;
  let busy = false;
  // The shared panel shell: the list scrolls in the body, the effort slider stays in the footer.
  const panel = createControlPanel({ className: 'chat-options-models' });
  const slot = document.createElement('div');
  async function apply(entryId, effort) {
    if (busy) return;
    busy = true;
    try {
      state = await save(context, state, entryId, effort);
      paint();
    } finally {
      busy = false;
    }
  }
  const list = optionList(state.models.map((entry) => ({
    id: entry.entry_id ?? '',
    name: entry.label,
    note: entry.connected ? entry.model : 'Not connected',
    disabled: !entry.connected,
    selected: entry === current(state),
  })), (choice) => {
    const entry = state.models.find((item) => (item.entry_id ?? '') === choice.id);
    if (!entry || entry === current(state)) return;
    void apply(entry.entry_id ?? null, null);
  });
  function paint() {
    const model = current(state);
    const refocus = slot.contains(document.activeElement);
    for (const button of list.querySelectorAll('[data-choice]')) {
      button.setAttribute('aria-selected', String(button.dataset.choice === (model?.entry_id ?? '')));
    }
    slot.replaceChildren(...(model?.efforts?.length
      ? [effortSlider(model, effortOf(state, model), (level) => void apply(model.entry_id ?? null, level))]
      : []));
    if (refocus) slot.querySelector('[aria-checked="true"]')?.focus();
  }
  panel.body.append(list);
  panel.foot.append(slot);
  paint();
  return panel.element;
}

/** The panel row: the current model (and its effort); a tap opens the model list and effort slider. */
export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  if (!state?.models?.length || !context.client?.model) return null;
  const model = current(state);
  const effort = model?.efforts?.length ? effortOf(state, model) : '';
  return optionRow({
    glyph: icon('cpu', 18),
    label: 'Model',
    value: [model?.display, effort].filter(Boolean).join(' · '),
    chevron: true,
    onClick: () => context.push('Model', modelView(context, state)),
  });
}

/* Paints one bar button with the session's current model name. */
async function paint(button) {
  const surface = button.closest('[data-session]');
  if (!surface?.chatClient || !surface.dataset.session) return;
  const state = await surface.chatClient.controls(surface.dataset.session).catch(() => null);
  const name = current(state)?.display || 'Model';
  button.querySelector('.models-label').textContent = name;
  button.title = name;
}

function repaint(root) {
  for (const button of (root || document).querySelectorAll('.composer-btn-models')) void paint(button);
}

// A newly attached session repaints its Models buttons.
document.addEventListener('chat:session', (event) => repaint(event.target));

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-models';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = '<span class="models-label">Model</span><span class="models-chevron">' + icon('chevron', 14) + '</span>';
  let panel = null;
  button.addEventListener('click', async () => {
    if (panel) return panel.close();
    panel = await openOptionsPanel({ anchor: button, label: 'Model', build: async (context) => [await panelItem(context)], onClose: () => { panel = null; } })
      .catch(() => null);
  });
  // The button is not in the page yet, so its first paint waits a tick to find its chat.
  setTimeout(() => void paint(button), 0);
  return button;
}
