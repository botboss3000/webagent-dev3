// The open session's details (chat/session/details.js), each its own control: sub-agents, tasks,
// issues, builds, artifacts, recorded actions and Main Notes. As a Chat options row it shows only
// while the section has items; pressing it closes the panel and opens the section in its own
// popover, or on the phone's sheet shows it in place under Back. As a button it opens the same
// popover and hides while the section is empty. `details` lists every section the person has.

import { icon } from '../../../components/icon/icon.js';
import { optionRow } from '../chat-options/panel.js';
import { holds } from '../../core/held.js';
import { openSection, pushSection } from '../../session/details.js';

const GLYPHS = { subagents: 'fork', tasks: 'list', issues: 'gauge', builds: 'hammer', artifacts: 'box', actions: 'zap', notes: 'book' };
/** Control id -> section id. */
const SECTIONS = { 'sub-agents': 'subagents', tasks: 'tasks', issues: 'issues', builds: 'builds', artifacts: 'artifacts', actions: 'actions', 'main-notes': 'notes' };

const rowFor = (section, context) => optionRow({
  glyph: icon(GLYPHS[section.id] || 'list', 18),
  label: section.title,
  value: section.summary() || '',
  onClick: () => {
    if (context.kind === 'sheet') return pushSection(section, context);
    context.close();
    openSection(section, context.anchor);
  },
});

export function panelItem(context) {
  const details = context.surface?.chatDetails;
  if (!details) return null;
  const mine = Object.entries(SECTIONS).filter(([id]) => holds(context.surface, 'chat.' + id)).map(([, section]) => section);
  return details.sections.filter((section) => mine.includes(section.id) && section.has()).map((section) => rowFor(section, context));
}

/** One section as a control of its own. */
export function sectionControl(id) {
  const find = (surface) => surface?.chatDetails?.sections.find((section) => section.id === SECTIONS[id]);
  return {
    panelItem(context) {
      const section = find(context.surface);
      return section?.has() ? rowFor(section, context) : null;
    },
    create() {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'composer-btn composer-btn-section';
      button.innerHTML = icon(GLYPHS[SECTIONS[id]], 18);
      button.setAttribute('aria-haspopup', 'dialog');
      button.hidden = true;
      const surface = () => button.closest('[data-chat-mount]');
      button.addEventListener('click', () => { const section = find(surface()); if (section) openSection(section, button); });
      button.showSection = () => {
        const section = find(surface());
        button.hidden = !section?.has();
        if (!section) return;
        button.title = [section.title, section.summary()].filter(Boolean).join(': ');
        button.setAttribute('aria-label', section.title);
      };
      setTimeout(() => button.showSection(), 0);
      return button;
    },
  };
}
