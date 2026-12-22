// The browser's side panel: WebAgent's own chat page in a frame, on the conversation that drives
// this browser. The person's app sign-in is used; the extension's secret never goes into the page.
const $ = id => document.getElementById(id);
const OWN = chrome.runtime.getURL('').replace(/\/$/, '');
const WAIT_MS = 15000;
let frame = null, timer = null, shown = null, app = null;

function say(text, {open = false, retry = false} = {}) {
  $('note').hidden = false;
  $('note').querySelector('p').textContent = text;
  $('open-app').hidden = !open;
  $('retry').hidden = !retry;
}

async function load() {
  clearTimeout(timer);
  frame?.remove();
  frame = null;
  $('moved').hidden = true;
  const state = await chrome.runtime.sendMessage({type: 'link-state'});
  app = state?.origin || chrome.runtime.getManifest().homepage_url;
  if (!state?.user_id) return say('Sign in to WebAgent in this browser, then try again.', {open: true, retry: true});
  shown = state.chat?.session || null;
  say('Opening the chat…');
  frame = document.createElement('iframe');
  frame.title = 'WebAgent chat';
  frame.hidden = true;
  frame.allow = `microphone ${app}; clipboard-write ${app}`;
  frame.src = `${app}/panel?` + new URLSearchParams({origin: OWN, ...(shown && {session_id: shown})});
  document.body.append(frame);
  // The server refuses the frame when the person is signed out or this browser was unlinked.
  timer = setTimeout(() => {
    frame?.remove();
    frame = null;
    say('The chat did not open. Check that you are signed in to WebAgent in this browser.', {open: true, retry: true});
  }, WAIT_MS);
}

addEventListener('message', event => {
  if (!frame || event.source !== frame.contentWindow || event.origin !== app) return;
  if (event.data?.source !== 'webagent-panel' || event.data.type !== 'ready') return;
  clearTimeout(timer);
  $('note').hidden = true;
  frame.hidden = false;
});

// Another conversation started driving the browser: offered, never switched to by itself, so a
// message being written is not lost.
chrome.storage.session.onChanged.addListener(changes => {
  const next = changes.chat?.newValue;
  if (!frame || !next?.session || next.session === shown) return;
  $('moved').querySelector('span').textContent = `${next.name} is working from another chat`;
  $('moved').hidden = false;
});
$('switch').onclick = load;
$('retry').onclick = load;
$('open-app').onclick = () => chrome.tabs.create({url: app + '/app'});
load();
