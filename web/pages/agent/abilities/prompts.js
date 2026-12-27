// Ported from v2 legacy main-panel/agents/js/tab-abilities.js: Prompts group and viewer.
import { makeRowExpandable, rowSection, readOnlyText } from './rows.js';

const chevronSvg = () => '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="9 18 15 12 9 6"/></svg>';
const iconHtml = (name, size = '18px') => `<i data-lucide="${name}" style="width:${size};height:${size}"></i>`;
const _PROMPT_ICON_MAP = {
  system: 'terminal', agent: 'bot', user: 'user', skills: 'book', tasks: 'list-todo',
  misc: 'file-text', automation: 'clock', bootstrap_tools: 'wrench',
};

// The agent's own profile leads its prompt. The server makes it from the name, short name and
// description, so it is edited there and not saved as a prompt.
export const PROFILE = '__profile__';
export const promptsOf = data => [
  ...(data.profile ? [{ slot_name: PROFILE, content: data.profile }] : []), ...(data.slots || [])];
const LABELS = { [PROFILE]: 'Profile', identity: 'Main instructions' };

export async function buildPromptsGroup(request, agentId, { figureFor, onDrawn } = {}) {
  const groupEl = document.createElement('div');
  groupEl.className = 'ac-row ac-group ac-group-prompts';
  groupEl.id = 'ac-group-prompts';

  const head = document.createElement('div');
  head.className = 'ac-ability-row ac-group-head';

  const chevron = document.createElement('span');
  chevron.className = 'ac-row-chevron ac-row-chevron--left';
  chevron.innerHTML = chevronSvg();
  head.appendChild(chevron);

  const iconWrap = document.createElement('div');
  iconWrap.className = 'ac-ability-icon';
  iconWrap.style.color = 'var(--brand)';
  iconWrap.innerHTML = iconHtml('file-text', '18px');
  head.appendChild(iconWrap);

  const label = document.createElement('div');
  label.className = 'ac-ability-label';
  label.innerHTML = '<div class="ac-ability-name">Prompts</div><div class="ac-ability-desc">Prompt slots configured for this agent</div>';
  head.appendChild(label);

  const countEl = document.createElement('span');
  countEl.className = 'ac-group-prompts-count';
  countEl.style.cssText = 'margin-left:auto;font-size:11px;color:var(--fg-3);padding-right:10px;';
  head.appendChild(countEl);

  groupEl.appendChild(head);

  const bodyEl = document.createElement('div');
  bodyEl.className = 'ac-group-body';
  bodyEl.id = 'ac-group-body-prompts';
  bodyEl.innerHTML = '<div class="conn-loading" style="padding:12px;color:var(--fg-3);">Loading prompts…</div>';
  groupEl.appendChild(bodyEl);

  let built = false;
  const ensureBody = async () => {
    if (built) return;
    built = true;
    try {
      const data = await request('/agents/' + encodeURIComponent(agentId) + '/slots');
      const slots = promptsOf(data);
      const overrides = {};
      bodyEl.innerHTML = '';
      if (!slots.length) {
        const empty = document.createElement('div');
        empty.style.cssText = 'padding:14px;color:var(--fg-3);font-size:12px;';
        empty.textContent = 'No prompts configured for this agent.';
        bodyEl.appendChild(empty);
      } else {
        slots.forEach(slot => bodyEl.appendChild(_buildPromptItem(slot, overrides, figureFor, agentId)));
        countEl.textContent = `${slots.length} prompt${slots.length === 1 ? '' : 's'}`;
        window.lucide?.createIcons({ nodes: [...bodyEl.querySelectorAll('[data-lucide]:not(.lucide)')] });
        onDrawn?.(bodyEl);
      }
    } catch (_) {
      bodyEl.innerHTML = '<div style="padding:12px;color:var(--danger);font-size:12px;">Prompts could not be loaded.</div>';
    }
  };

  head.addEventListener('click', (e) => {
    if (e.target.closest('.ac-tri, button')) return;
    const willExpand = !groupEl.classList.contains('expanded');
    groupEl.classList.toggle('expanded');
    if (willExpand) ensureBody();
  });

  // Opens the group and loads its slots without a head click (the Prompts subpage uses this).
  groupEl._setExpanded = (on) => {
    groupEl.classList.toggle('expanded', !!on);
    if (on) ensureBody();
  };

  return groupEl;
}

function profileNote(agentId) {
  const note = document.createElement('p');
  note.className = 'ac-hint';
  const link = document.createElement('a');
  link.href = '/app?tab=agents&agent=' + encodeURIComponent(agentId) + '&agentView=identity&identitySection=profile';
  link.textContent = 'Identity, Profile';
  note.append('Made from this agent\u2019s name, short name and description. Change them under ', link, '.');
  return note;
}

function _buildPromptItem(slot, overrides, figureFor, agentId) {
  const slotId = slot.slot_name || slot.id || 'prompt';
  const title = LABELS[slotId] || slotId.replace(/_/g, ' ');
  const isOverridden = overrides && slotId in overrides;
  const content = slot.override_content != null ? slot.override_content : (slot.content || '');

  // The same row as a skill or tool: icon, name, figure and badges on the title line,
  // the start of the prompt below, and a click anywhere opens the full prompt under it.
  const head = document.createElement('div');
  head.className = 'ac-ability-row prompt-item';
  head.dataset.promptSlot = slotId;
  head.dataset.searchItem = '';
  head.dataset.searchIn = 'prompts';
  head.dataset.search = title + ' ' + content;

  const label = document.createElement('div');
  label.className = 'ac-ability-label';
  const name = document.createElement('div');
  name.className = 'ac-ability-name';
  name.textContent = title;
  label.appendChild(name);
  const preview = document.createElement('div');
  preview.className = 'ac-ability-desc';
  preview.textContent = (content || '').trim().replace(/\s+/g, ' ').slice(0, 160) || '—';
  label.appendChild(preview);
  head.appendChild(label);
  // The slot's share of the prompt, at the row's right edge before its badges.
  const figure = figureFor ? figureFor(slotId) : null;
  if (figure) head.appendChild(figure);

  const badges = document.createElement('div');
  badges.className = 'prompt-badges';
  if (slot.locked) {
    const b = document.createElement('span');
    b.className = 'prompt-badge';
    b.textContent = 'Admin lock';
    badges.appendChild(b);
  }
  if (isOverridden) {
    const b = document.createElement('span');
    b.className = 'prompt-badge';
    b.textContent = 'Override';
    badges.appendChild(b);
  }
  if (badges.childNodes.length) head.appendChild(badges);

  makeRowExpandable(head, { icon: iconHtml(_PROMPT_ICON_MAP[slotId] || 'file-text', '16px'),
    load: () => [rowSection('Prompt', readOnlyText(title + ' prompt', content || '(empty prompt)', 420)),
      ...(slotId === PROFILE ? [profileNote(agentId)] : [])] });
  return head;
}
