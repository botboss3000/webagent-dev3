const $ = id => document.getElementById(id);
// Builds that read pages with content scripts (Firefox) need access to all websites, which the
// user may withhold at install time; the debugger build (Chrome) does not ask for it.
const SITES = {origins: ['<all_urls>']};
const wantsSites = chrome.runtime.getManifest().host_permissions.includes('<all_urls>');
let state = null, windowId = null;
async function render() {
  state = await chrome.runtime.sendMessage({type: 'link-state'});
  $('chat').hidden = !state?.user_id;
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
// Browsers open a side panel only straight from a click, so nothing is awaited before it. Where
// there is none (Firefox for Android) the chat opens as a tab.
$('chat').onclick = async () => {
  try {
    if (chrome.sidePanel) await chrome.sidePanel.open({windowId});
    else if (chrome.sidebarAction?.open) await chrome.sidebarAction.open();
    else {
      const session = state.chat?.session;
      await chrome.tabs.create({url: state.origin + '/app' + (session ? '?session_id=' + encodeURIComponent(session) : '')});
    }
    window.close();
  } catch (error) { $('status').textContent = 'The chat could not open: ' + (error.message || error); }
};
chrome.windows?.getCurrent().then(current => { windowId = current.id; });
render();
