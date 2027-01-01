// The content shell: its own header (sidebar button left on phones and tablets and the bell beside it, title centre, chat button right)
// and the body region the router renders pages into. It owns no routing: the host mounts
// the header, then sets the title on the elements it created and renders into #page-body.

import { icon } from '../components/icon/icon.js';
import { createSidebarButton } from '../components/sidebar-button/sidebar-button.js';

/* The bell opens the app's newest notifications (web/shell/pops/corner.js, which also shows it). */
function bellButton() {
  const button = document.createElement('button');
  button.type = 'button';
  button.id = 'bell-button';
  button.className = 'content-head-btn';
  button.hidden = true;
  button.setAttribute('aria-label', 'App notifications');
  button.setAttribute('aria-haspopup', 'dialog');
  button.title = 'App notifications';
  button.innerHTML = icon('bell', 18);
  return button;
}

/* The chat button asks the host to show the chat; it never routes by itself. */
function chatButton() {
  const button = document.createElement('button');
  button.type = 'button';
  button.id = 'chat-button';
  button.className = 'content-head-btn';
  button.setAttribute('aria-label', 'Open chat');
  button.title = 'Open chat';
  button.innerHTML = icon('message', 18);
  button.addEventListener('click', () => {
    document.dispatchEvent(new CustomEvent('shell:chat', { bubbles: true }));
  });
  return button;
}

function slot(className, ...children) {
  const element = document.createElement('div');
  element.className = className;
  element.append(...children);
  return element;
}

/* Names the open page in the header; of a page that belongs to something, both: "Garden planner > Abilities".
   Where they don't fit, `owner` shortens and then goes; the page's name stays (content.css). */
export function showPageName(page, owner = '') {
  const title = document.getElementById('page-title');
  if (!title) return;
  if (!owner || !page) { title.textContent = page || owner; return; }
  const part = (className, text) => {
    const element = document.createElement('span');
    element.className = className;
    element.textContent = text;
    return element;
  };
  const from = part('content-head-from', '');
  from.append(part('content-head-owner', owner), part('content-head-into', ' > '));
  title.replaceChildren(from, part('content-head-page', page));
}

/* Renders the content header once and returns it; re-calls reuse the existing element. */
export function mountContentHeader(host) {
  if (!host) return null;
  const existing = host.querySelector('.content-head');
  if (existing) return existing;

  const title = document.createElement('h1');
  title.id = 'page-title';
  title.textContent = 'Sessions';

  const note = document.createElement('span');
  note.id = 'page-note';
  note.className = 'content-head-note';

  const sidebar = createSidebarButton();
  sidebar.id = 'sidebar-button';

  const header = document.createElement('header');
  header.className = 'content-head';
  header.append(
    slot('content-head-left', sidebar, bellButton()),
    slot('content-head-centre', title, note),
    slot('content-head-right', chatButton()),
  );

  host.prepend(header);
  return header;
}
