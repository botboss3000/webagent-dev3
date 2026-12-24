// An agent the safety check stopped (#519): what happened, how it is repaired and, for
// administrators, Check again. Its own pages stay closed: they would need its database. There is
// no way to start it anyway.

const date = (seconds) => new Date(seconds * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });

// Looks an agent up that is missing from the loaded roster. Returns {stopped} with the row its
// owner and administrators get, {unavailable: true} when the caller has no such agent, or {}.
export async function findMissing(request, agentId) {
  const lists = await Promise.all(['/models/agents', '/models/agents?archived=true'].map((path) => request(path)));
  const stopped = lists[0].stopped?.find((row) => row.id === agentId);
  if (stopped) return { stopped };
  return { unavailable: !lists.some((list) => (list.agents || []).some((agent) => agent.id === agentId)) };
}

export function renderStopped(host, request, row, reload) {
  const card = document.createElement('section');
  card.className = 'agent-stopped';
  const title = document.createElement('h2');
  title.textContent = 'Stopped by the safety check';
  const text = (value) => {
    const line = document.createElement('p');
    line.textContent = value;
    return line;
  };
  const facts = document.createElement('dl');
  const fact = (label, value) => {
    if (!value) return;
    const term = document.createElement('dt');
    term.textContent = label;
    const detail = document.createElement('dd');
    detail.textContent = value;
    facts.append(term, detail);
  };
  fact('Reason', row.reason);
  fact('Stopped', row.stopped_at && date(row.stopped_at));
  fact('Agent', row.name);
  fact('Agent ID', row.id);
  fact('Folder created', row.folder_created_at && date(row.folder_created_at));
  card.append(title,
    text('This agent does not run and its settings can’t be opened, because its database did not pass the check. Other agents are not affected.'),
    facts);
  if (row.can_check) {
    card.append(text('To repair it, stop the app on its server, replace the agent’s database together with its -wal and -shm files with a good copy, start the app and check again. The agent returns only if it passes.'));
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ac-btn ac-btn-ghost';
    button.textContent = 'Check again';
    const status = document.createElement('p');
    status.setAttribute('role', 'status');
    button.addEventListener('click', async () => {
      button.disabled = true;
      status.textContent = 'Checking…';
      try {
        const result = await request(`/admin/access/agents/${encodeURIComponent(row.id)}/safety-check`, 'POST', {});
        if (result.open) {
          status.textContent = 'Passed. The agent is back.';
          reload();
          return;
        }
        status.textContent = 'Still stopped: ' + result.reason;
      } catch (error) {
        status.textContent = 'The check could not run: ' + error.message;
      }
      button.disabled = false;
    });
    card.append(button, status);
  } else {
    card.append(text('An administrator can repair it and have it checked again.'));
  }
  host.append(card);
}
