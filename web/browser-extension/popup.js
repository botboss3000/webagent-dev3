const $ = id => document.getElementById(id);
// Builds that read pages with content scripts (Firefox) need access to all websites, which the
// user may withhold at install time; the debugger build (Chrome) does not ask for it.
const SITES = {origins: ['<all_urls>']};
const wantsSites = chrome.runtime.getManifest().host_permissions.includes('<all_urls>');
async function render() {
  const state = await chrome.runtime.sendMessage({type: 'link-state'});
  $('status').textContent = !state?.user_id
    ? 'Not linked. Open WebAgent in this browser and sign in; it links automatically.'
    : `Linked to ${state.username || state.user_id} on ${new URL(state.origin).host}.` + (state.paused ? ' You have control; the agent is waiting.' : '');
  $('outdated').textContent = state?.outdated || '';
  $('outdated').hidden = !state?.outdated;
  $('unlink').hidden = !state?.user_id;
  $('hand-back').hidden = !state?.paused;
  $('sites').hidden = !wantsSites || await chrome.permissions.contains(SITES);
}
$('unlink').onclick = async () => { await chrome.runtime.sendMessage({type: 'unlink'}); await render(); };
$('hand-back').onclick = async () => { await chrome.runtime.sendMessage({type: 'hand-back'}); await render(); };
$('sites').onclick = async () => { await chrome.permissions.request(SITES).catch(() => false); await render(); };
render();
