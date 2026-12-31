// The names prompts go by, without anything to draw, so the page's draft (draft.js) can use them too.

// The agent's own profile leads its prompt. The server makes it from the name, short name and
// description, so it is edited there and not saved as a prompt.
export const PROFILE = '__profile__';
// The agent's main instructions (formerly Identity → Instructions): always listed, written or not.
export const MAIN = 'identity';
const LABELS = { [PROFILE]: 'Profile', [MAIN]: 'Main instructions' };
/** The name a prompt goes by on the page. */
export const promptTitle = id => LABELS[id] || String(id || 'prompt').replace(/_/g, ' ');
export const promptsOf = data => {
  const slots = data.slots || [];
  return [...(data.profile ? [{ slot_name: PROFILE, content: data.profile }] : []),
    ...slots.filter(slot => slot.slot_name === MAIN), ...slots.filter(slot => slot.slot_name !== MAIN)];
};
