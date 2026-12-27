// Request help and the sharing status line of the open chat, drawn from the people state
// (people-state.js). The button comes back in `controls`, which the session shelf places;
// `statusHost` is the visible line the status text goes in. The header's Share and People buttons
// have their own panels (open-panels.js). A button never grants permission: the server decides.
export function mountSharedChat({ statusHost, client, people, guard }) {
  let state = people.data;
  let busy = false;
  const help = document.createElement('button');
  help.type = 'button';
  help.className = 'ac-btn chat-shared-control';
  help.dataset.headerControl = 'request_help';
  help.textContent = 'Request help';
  help.disabled = true;
  const status = document.createElement('p');
  status.className = 'ac-hint v3-shared-chat-status';
  status.setAttribute('role', 'status');
  statusHost.prepend(status);
  function paint() {
    const access = state?.access || {};
    const policy = state?.policy || {};
    const pending = state?.help?.status === 'pending';
    help.disabled = busy || !access.can_send || !policy.help;
    help.textContent = pending ? 'Cancel help request' : 'Request help';
    status.textContent = state ? [access.observer ? 'Administrative observation · read only' : '', policy.admin_view ? 'Administrative review enabled' : '',
      pending ? 'Waiting for user to join' : ''].filter(Boolean).join(' · ') : '';
  }
  help.onclick = guard(async () => {
    if (help.disabled) return;
    busy = true;
    paint();
    try {
      const body = { client_request_id: crypto.randomUUID() };
      await (state.help?.status === 'pending' ? client.cancelHelp(people.session, body) : client.help(people.session, body));
      await people.refresh();
    } finally { busy = false; paint(); }
  });
  const unsubscribe = people.subscribe((data) => { state = data; paint(); });
  return { destroy() { unsubscribe(); status.remove(); help.remove(); }, controls: { request_help: help } };
}
