// The agent's short name, the unique part of its own links (docs/outside-agents.md). The app makes it from the
// agent's name and a random ending, so nobody can guess a link; another name makes another short name.

/** The confirm dialog before an agent whose short name is `short` is renamed to `name`. */
export const renameQuestion = (short, name) => ({
  title: 'Rename this agent to “' + name + '”?',
  approveLabel: 'Rename',
  danger: true,
  text: 'It gets a new short name, and every link with “' + short + '” stops working at once: its shared chat link, bookmarks, and the addresses outside assistants connected to. Everyone who uses one needs the new link.\n\nChats and website widgets keep working.',
});

/** Whether renaming this agent ends its links. The app's own agent keeps its short name. */
export const renameEndsLinks = (agentId, short) => !!short && agentId !== 'shared_default';
