'use strict';
// The agent's chat files as the draft makes them: the Chat designer's sample and its message box
// read every chat file through draftFiles, so a waiting edit shows before it is saved.

// The chat file that owns each component (docs/web-chat-config.md).
const FILE_OF = {composer: 'chat-footer.json', controls: 'chat-footer.json', chips: 'chat-footer.json', header: 'chat-header.json',
  'bubble.user': 'chat-messages.json', 'bubble.agent': 'chat-messages.json', gutters: 'chat-messages.json', sessions: 'chat-sessions.json', frame: 'chat-shell.json', theme: 'chat-shell.json',
  appearance: 'chat-shell.json', 'widget.layout': 'chat-widget.json', 'widget.window': 'chat-widget.json', 'widget.launcher': 'chat-widget.json'};

/** `saved` ({file: document}) for `profile` with the draft's resolved values (`effective`) laid over it. */
export function draftFiles(saved, effective, overlay, profile) {
  const docs = {};
  for (const [file, doc] of Object.entries(saved)) docs[file] = structuredClone(doc);
  for (const [component, file] of Object.entries(FILE_OF)) {
    const tree = effective.components?.[component]?.[profile];
    if (!tree || !docs[file]) continue;
    Object.assign(docs[file], structuredClone(tree));
  }
  if (overlay.styles) for (const doc of Object.values(docs)) doc.styles = {...(doc.styles || {}), ...overlay.styles};
  return docs;
}
