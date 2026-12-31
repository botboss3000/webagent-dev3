// The agent's short name on its Dashboard profile card: the unique name its own links are made from
// (docs/outside-agents.md). While typing, the server says whether a name is free; saving another one
// asks first, because the links with the old name stop at once.

const CHECK_MS = 350;

/**
 * Checks typed names against the server, the last one only: say({}) when the name is empty, then
 * say({text: 'Checking…'}) and, after a pause in typing, say({free, reason, text}).
 */
export function createShortNameCheck(request, agentId, say) {
  let timer = null;
  let asked = 0;
  return (name) => {
    clearTimeout(timer);
    const turn = ++asked;
    if (!name) { say({}); return; }
    say({text: 'Checking…'});
    timer = setTimeout(async () => {
      let answer;
      try {
        const {free, reason} = await request('/models/agents/' + encodeURIComponent(agentId) + '/short-name/check', 'POST', {short_name: name});
        answer = {free: !!free, reason, text: free ? '“' + name + '” is free.' : reason || '“' + name + '” is taken.'};
      } catch (error) {
        answer = {text: 'Could not check this name: ' + error.message};
      }
      if (turn === asked) say(answer);
    }, CHECK_MS);
  };
}

/** The confirm dialog before a short name changes from `from` to `to`. */
export const shortNameQuestion = (from, to) => ({
  title: 'Change the short name to “' + to + '”?',
  approveLabel: 'Change name',
  danger: true,
  text: 'Links with “' + from + '” stop working at once: the address for assistants and the shared chat link. Everyone who connected an assistant through the old address has to connect again.\n\nNo other agent can ever take the old name.',
});
