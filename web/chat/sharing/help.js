// What the Request help panel, the cards above the composer (staff-notices.js) and the People panel
// say alike about the team behind the agent, from GET /sessions/{sid}/sharing. "Reviewable" means
// staff may join at any time; a private chat, or one its owner closed to them, lets them in only for
// a request. The server decides all of it; here it only becomes words.

/** The reader's row among the people in the chat. */
export const reader = (data) => (data?.participants || []).find((person) => person.you);
export const readerIsStaff = (data) => reader(data)?.role === 'staff';
export const readerIsOwner = (data) => reader(data)?.role === 'owner';
export const ownerName = (data) => (data?.participants || []).find((person) => person.role === 'owner')?.display_name || "the chat's owner";
/** The mounted chat's agent, by name. */
export const agentName = (surface) => surface.chatAgentMeta?.name || 'this agent';

/** Whether somebody from the team can join this reader's chat at any time. */
export const staffMayCome = (data) => data?.staff?.available === true && data.staff.private !== true && data.staff.closed !== true && Boolean(reader(data)) && !readerIsStaff(data);
/** The lasting copy of the line that shows when the chat is opened. */
export const teamLine = (agent) => `The team behind ${agent} can join this chat at any time. You'll see it when someone does.`;

/** Why asking, answering or closing did not work; `stale` when the page showed an older state. */
export function helpError(error) {
  if (error.code === 'no_staff') return { text: 'Nobody from the team can be reached right now.' };
  if (error.code === 'too_many_help_requests') return { text: 'You\'ve asked many times today. Try again tomorrow.' };
  if (error.status === 409 || error.status === 403) return { text: 'This request changed. Here is how it stands now.', stale: true };
  if (error.status === 429) return { text: 'You\'re asking too fast. Wait a moment.' };
  return { text: 'That didn\'t work. Try again.' };
}
