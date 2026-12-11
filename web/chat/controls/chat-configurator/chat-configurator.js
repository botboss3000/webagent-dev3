// Chat configurator: the Chat options row that opens the surface levers (control-popover-panel)
// on the open chat itself. Tick what to restyle — the composer bar, the composer's controls, the
// other controls (the header's), any combination — and every lever move repaints them at once.
// The draft lives in memory only: a reload or Reset brings back the saved look. Save writes the
// levers into the `common` layer of the agent's `web` overlay (PATCH /agents/{id}/chat-config/web,
// docs/web-chat-config.md), and the look push then remounts every open chat with it.
// Administrators also see "Save to JSON" where chat-session.json's configurator.save_to_json is on:
// Save then starts a new chat with the agent, asking it to edit the app's own chat-*.json files
// and release them through the broker; this chat stays open and the agent's overlay is untouched.

import { paintSurface } from '../../../components/appearance/appearance.js';
import { createControlPanel, createSurfaceLevers, panelActions, specLevers } from '../../../components/control-popover-panel/control-popover-panel.js';
import { icon } from '../../../components/icon/icon.js';
import { startAgentChat } from '../../../components/agent-chat/agent-chat.js';
import { api } from '../../../shell/api.js';
import { loadSessionConfig } from '../../session/session-config.js';
import { optionList, optionRow } from '../chat-options/panel.js';

const CSS = new URL('./chat-configurator.css', import.meta.url).href;

/* What each choice restyles: the overlay component it saves into, where the saved surface sits in
   that component's `common` layer, and the chat elements it paints. Control ids come from the
   element, so a save covers exactly the controls this chat shows. */
const TARGETS = [
  {
    id: 'composer',
    label: 'Composer',
    elements: (host) => [...host.querySelectorAll('.composer-surface')].map((element) => ({ element, id: '' })),
    saved: (common) => common?.surface,
    patch: (spec) => ({ composer: { common: { surface: spec } } }),
    files: () => [['chat-footer.json', '/common/surface']],
  },
  {
    id: 'controls',
    label: 'Composer controls',
    elements: (host) => [...host.querySelectorAll('.composer-surface .composer-btn, .composer-surface .composer-input')].map((element) => ({
      element,
      id: element.classList.contains('composer-input')
        ? 'input'
        : [...element.classList].find((name) => name.startsWith('composer-btn-'))?.slice('composer-btn-'.length) || '',
    })),
    saved: (common, ids) => common?.controls?.[ids.find((id) => common?.controls?.[id]?.surface) || '']?.surface,
    patch: (spec, ids) => ({ controls: { common: { controls: Object.fromEntries(ids.map((id) => [id, { surface: spec }])) } } }),
    files: (ids) => ids.map((id) => ['chat-footer.json', `/common/controls/${id}/surface`]),
  },
  {
    id: 'header',
    label: 'Misc controls',
    // The header's controls, and the chips in the band above the composer (chips.surface).
    elements: (host) => [
      ...[...host.querySelectorAll('.chat-panel-head [data-chat-control]')].map((element) => ({ element, id: element.dataset.chatControl })),
      ...[...host.querySelectorAll('.chat-above-pill button')].map((element) => ({ element, id: '' })),
    ],
    saved: (common, ids) => common?.controls?.[ids.find((id) => common?.controls?.[id]?.surface) || '']?.surface,
    patch: (spec, ids) => ({
      header: { common: { controls: Object.fromEntries(ids.map((id) => [id, { surface: spec }])) } },
      chips: { common: { chips: { surface: spec } } },
    }),
    files: (ids) => [...ids.map((id) => ['chat-header.json', `/common/controls/${id}/surface`]), ['chat-footer.json', '/common/chips/surface']],
  },
];

/* The Save to JSON message: the app-file locations each ticked target owns, the exact surface,
   and how the agent releases it. The app files take a bare null for "paint nothing". */
export function saveToJsonPrompt(locations, spec) {
  const surface = JSON.stringify(spec);
  return ['Save this chat look into the app\'s own chat files and release it.',
    'Open a broker task (build_work begin, broker_id new). In each file below, merge these keys into the surface',
    'object at the JSON pointer (create it if it is missing): ' + surface,
    'Set each listed key to exactly that value (null means paint nothing) and leave every other key there as it is.',
    '',
    ...locations.map(([file, pointer]) => `- config/web/chat/${file} ${pointer}`),
    '',
    'Edit the files by hand and keep their existing formatting (compact one-line objects stay one line; do not',
    're-indent or reorder anything else). Run the checks the release needs, finish, and report the commit.',
    'In the report, show each changed key\'s value before and after, file by file.'].join('\n');
}

/* A lever spec as the overlay stores it: a key the levers turned off paints nothing, which the
   store's merge patch writes as {"$none": true} (a bare null would delete the key). */
export function overlaySpec(spec) {
  return Object.fromEntries(Object.entries(spec).map(([key, value]) => [key, value === null ? { $none: true } : value]));
}

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/* The draft painter: paints elements from a spec and puts each back exactly as the chat drew it.
   The inline geometry the chat set itself (padding, radius, height) is kept through the paint. */
function draftPainter() {
  const before = new Map(); // element -> { style, surface }
  return {
    async paint(items, spec, styles) {
      await Promise.all(items.map(async ({ element }) => {
        if (!before.has(element)) before.set(element, { style: element.getAttribute('style'), surface: element.dataset.surface });
        const keep = { padding: element.style.padding, borderRadius: element.style.borderRadius, height: element.style.height };
        await paintSurface(element, spec, styles);
        Object.assign(element.style, keep);
      }));
    },
    // Puts back the given elements, or every painted one.
    restore(items = null) {
      const elements = items ? items.map((item) => item.element) : [...before.keys()];
      for (const element of elements) {
        const was = before.get(element);
        if (!was) continue;
        if (was.style === null) element.removeAttribute('style');
        else element.setAttribute('style', was.style);
        if (was.surface === undefined) delete element.dataset.surface;
        else element.dataset.surface = was.surface;
        before.delete(element);
      }
    },
    // After a save the painted look is the saved one: nothing to put back.
    keep() { before.clear(); },
  };
}

/* The configurator view: a checkbox per target (any combination, at least one), the levers that
   restyle every ticked target at once, then Save to JSON (administrators), Reset and Save pinned
   in the footer. */
function configuratorView(context, { agentId, doc: firstDoc, saveToJson }) {
  attachStyles();
  const host = context.surface?.closest('[data-chat-mount]') || context.surface || document;
  let doc = firstDoc;
  const ticked = new Set([TARGETS[0].id]);
  let draft = false; // whether the levers moved since the last save or reset
  const painter = draftPainter();
  const panel = createControlPanel({ className: 'chat-configurator' });

  const picker = document.createElement('fieldset');
  picker.className = 'chat-configurator-targets';
  picker.innerHTML = '<legend class="cpp-control-name">Configure</legend>';
  const boxes = new Map();
  for (const choice of TARGETS) {
    const line = document.createElement('label');
    line.className = 'cpp-option';
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.dataset.target = choice.id;
    box.checked = ticked.has(choice.id);
    line.append(box, document.createTextNode(choice.label));
    picker.append(line);
    boxes.set(choice.id, box);
  }
  panel.head.append(picker);

  const status = document.createElement('p');
  status.className = 'chat-configurator-status';
  status.setAttribute('role', 'status');
  status.hidden = true;
  const say = (text, link = null) => {
    status.textContent = text || '';
    if (link) status.append(' ', Object.assign(document.createElement('a'), { href: link.url, textContent: link.label }));
    status.hidden = !text;
  };

  const common = (choice) => doc?.effective?.components?.[choice.id]?.common || {};
  const items = (choice) => choice.elements(host).filter((item) => item.element.isConnected);
  const ids = (choice) => [...new Set(items(choice).map((item) => item.id).filter(Boolean))];
  const styles = () => doc?.effective?.styles;
  const chosen = () => TARGETS.filter((choice) => ticked.has(choice.id));
  // The levers start from the first ticked target's saved surface.
  const savedLevers = () => specLevers(chosen()[0]?.saved(common(chosen()[0]), ids(chosen()[0])));
  const paintTicked = () => Promise.all(chosen().map((choice) => painter.paint(items(choice), levers.spec(), styles())));

  // A choice lever drills into its list inside this view, under a Back to the configurator; a pick
  // comes back with the draft applied.
  const chooser = ({ title, choices, pick }) => {
    const parts = [...panel.element.children];
    const back = () => panel.element.replaceChildren(...parts);
    const head = document.createElement('div');
    head.className = 'chat-options-head';
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'chat-options-back';
    button.setAttribute('aria-label', 'Back');
    button.innerHTML = icon('chevron', 16);
    button.addEventListener('click', back);
    const name = document.createElement('span');
    name.textContent = title;
    head.append(button, name);
    const list = optionList(choices, (choice) => { back(); pick(choice.id); });
    list.classList.add('chat-configurator-choices');
    panel.element.replaceChildren(head, list);
    list.querySelector('[aria-selected="true"]')?.focus({ preventScroll: true });
  };

  const levers = createSurfaceLevers({
    styles: styles() || {},
    chooser,
    state: savedLevers(),
    onChange: () => {
      draft = true;
      say('');
      void paintTicked();
    },
  });
  panel.body.append(levers.element);

  const refreshTicks = () => {
    // The last ticked box stays ticked: the levers always have something to restyle.
    for (const [id, box] of boxes) box.disabled = ticked.size === 1 && ticked.has(id);
    const shown = chosen().some((choice) => items(choice).length);
    say(shown ? '' : 'This chat shows none of these right now.');
  };
  for (const [id, box] of boxes) {
    box.addEventListener('change', () => {
      const choice = TARGETS.find((candidate) => candidate.id === id);
      if (box.checked) {
        ticked.add(id);
        if (draft) void painter.paint(items(choice), levers.spec(), styles());
        else levers.set(savedLevers());
      } else {
        ticked.delete(id);
        painter.restore(items(choice));
        if (!draft) levers.set(savedLevers());
      }
      refreshTicks();
    });
  }

  const actions = panelActions({
    option: saveToJson ? { label: 'Save to JSON' } : null,
    onReset() {
      draft = false;
      painter.restore();
      levers.set(savedLevers());
      say('Back to the saved look.');
    },
    async onSave() {
      if (!draft) { say('Nothing to save yet.'); return; }
      actions.setBusy(true);
      if (actions.checked()) {
        // The app's files: a new chat with the agent does the edit through a broker release.
        // This chat stays open and the agent's own overlay is left as it is.
        try {
          const locations = chosen().flatMap((choice) => choice.files(ids(choice)));
          const chat = await startAgentChat(api, saveToJsonPrompt(locations, levers.spec()));
          say('Sent to a new chat, which releases it.', { url: chat.url, label: 'Open the chat' });
        } catch (error) {
          say(`Could not start the chat: ${error.message}`);
        } finally {
          actions.setBusy(false);
        }
        return;
      }
      // One merge patch: the same surface into the common layer of every ticked target.
      const spec = overlaySpec(levers.spec());
      const patch = {};
      for (const choice of chosen()) Object.assign(patch, choice.patch(spec, ids(choice)));
      try {
        doc = await api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`, 'PATCH', { patch, expected_revision: doc.revision });
        draft = false;
        painter.keep();
        levers.set(levers.values());
        say((doc.warnings || []).length ? `Saved. ${doc.warnings.join(' ')}` : 'Saved for this agent.');
      } catch (error) {
        if (error.status === 409) {
          try { doc = await api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`); } catch {}
          say('The look changed somewhere else, so this save was not applied. Your draft is still shown: save again to apply it.');
        } else {
          say(error.message);
        }
      } finally {
        actions.setBusy(false);
      }
    },
  });
  panel.foot.append(status, actions.element);
  refreshTicks();
  return panel.element;
}

/** The Chat options row; shown only to someone who can manage the open chat's agent. */
export async function panelItem(context) {
  const mount = context.surface?.closest('[data-chat-mount]') || document.querySelector('[data-chat-mount]');
  const agentId = mount?.dataset.chatAgent || 'shared_default';
  const [profile = 'desktop'] = (mount?.dataset.chatMount || '').split('|');
  const [doc, me, session] = await Promise.all([
    api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`).catch(() => null),
    api('/auth/me').catch(() => null),
    loadSessionConfig(profile).catch(() => null),
  ]);
  if (!doc) return null;
  // Save to JSON: administrators only, and only where chat-session.json turns it on.
  const saveToJson = me?.is_admin === true && session?.configurator?.save_to_json === true;
  return optionRow({
    glyph: icon('layers', 18),
    label: 'Chat configurator',
    chevron: true,
    onClick: () => context.push('Chat configurator', configuratorView(context, { agentId, doc, saveToJson })),
  });
}
