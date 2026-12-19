// Details: Chat options rows for the open session's details (chat/session/details.js): its
// sub-agents, tasks, improvement reports, builds, artifacts, actions and Main Notes. Only sections with items get a
// row; pressing one closes the panel and opens that section in its own popover, or on the phone's
// sheet shows the section in place under Back, so the whole session stays in one sheet.

import { icon } from '../../../components/icon/icon.js';
import { optionRow } from '../chat-options/panel.js';
import { openSection, pushSection } from '../../session/details.js';

const GLYPHS = { subagents: 'fork', tasks: 'list', improvements: 'gauge', builds: 'hammer', artifacts: 'box', actions: 'zap', notes: 'book' };

export function panelItem(context) {
  const details = context.surface?.chatDetails;
  if (!details) return null;
  return details.sections.filter((section) => section.has()).map((section) => optionRow({
    glyph: icon(GLYPHS[section.id] || 'list', 18),
    label: section.title,
    value: section.summary() || '',
    onClick: () => {
      if (context.kind === 'sheet') return pushSection(section, context);
      context.close();
      openSection(section, context.anchor);
    },
  }));
}
