// Models: the chat's model and effort. As a Chat options row (panelItem) it shows the current
// model and opens the agent's model list with Back, plus an Effort row when the chosen model
// has effort levels. As a bar button (create) it shows the model name and opens the same rows.
// It reads GET /sessions/{id}/controls and saves with PUT /sessions/{id}/model (client.model).

import { icon } from '../../../components/icon/icon.js';
import { openOptionsPanel, optionList, optionRow } from '../chat-options/panel.js';

const CSS = new URL('./models.css', import.meta.url).href;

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

/* Saves a model and effort for the session, then repaints every Models bar button. */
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
  await context.back();
}

/** The panel rows: Model, and Effort when the current model has effort levels. */
export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  if (!state?.models?.length || !context.client?.model) return null;
  const model = current(state);
  const rows = [optionRow({
    glyph: icon('cpu', 18),
    label: 'Model',
    value: model?.display || '',
    chevron: true,
    onClick: () => context.push('Model', optionList(state.models.map((entry) => ({
      id: entry.entry_id ?? '',
      name: entry.label,
      note: entry.connected ? entry.model : 'Not connected',
      disabled: !entry.connected,
      selected: entry === model,
    })), (choice) => {
      const entry = state.models.find((item) => (item.entry_id ?? '') === choice.id);
      const effort = entry?.efforts?.includes(state.model?.effort) ? state.model.effort : null;
      void save(context, state, entry?.entry_id ?? null, effort);
    })),
  })];
  if (model?.efforts?.length) {
    rows.push(optionRow({
      glyph: icon('gauge', 18),
      label: 'Effort',
      value: effortOf(state, model),
      chevron: true,
      onClick: () => context.push('Effort', optionList(model.efforts.map((level) => ({
        id: level,
        name: level,
        note: level === model.default_effort ? 'Default' : '',
        selected: level === effortOf(state, model),
      })), (choice) => void save(context, state, model.entry_id ?? null, choice.id))),
    }));
  }
  return rows;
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
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-models';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = '<span class="models-label">Model</span><span class="models-chevron">' + icon('chevron', 14) + '</span>';
  let panel = null;
  button.addEventListener('click', async () => {
    if (panel) return panel.close();
    panel = await openOptionsPanel({ anchor: button, label: 'Model', build: panelItem, onClose: () => { panel = null; } })
      .catch(() => null);
  });
  // The button is not in the page yet, so its first paint waits a tick to find its chat.
  setTimeout(() => void paint(button), 0);
  return button;
}
