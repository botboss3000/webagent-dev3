// The session shelf's agent lists: the heading's list (choose whose sessions show, star, reorder) and
// the + button's (start a session). Both follow the sidebar: starred agents in its order, the others
// under Show more. A star or a new order made here is the sidebar's own (web/shell/agent-sidebar.js).

import { icon } from '../../components/icon/icon.js';
import { agentAvatarElement } from '../../components/agent-avatar/agent-avatar.js';
import { arrange, moveBy, moveTo, toggleStar } from '../../shell/agent-sidebar-state.js';

/**
 * The agents a person can use, as the sidebar sorts them: `starred` and `rest`. `saved` is the
 * sidebar's state (order, starred, mine); without it every agent counts as starred.
 */
export function sortAgents(choices, saved) {
  const mine = new Set(saved?.mine || []);
  const usable = choices.filter((agent) => !mine.has(agent.id));
  const { order, starred } = arrange(usable, saved || {});
  const byId = new Map(usable.map((agent) => [agent.id, agent]));
  const stars = new Set(starred);
  const agents = order.map((id) => byId.get(id));
  return { usable: agents, starred: agents.filter((agent) => stars.has(agent.id)), rest: agents.filter((agent) => !stars.has(agent.id)) };
}

/** The agents whose sessions the shelf leaves out, known before the agents' names are read. */
export function hiddenAgents(saved) {
  if (!saved) return [];
  const mine = saved.mine || [];
  const usable = saved.order.filter((id) => !mine.includes(id));
  // With one agent there is nothing to choose: its sessions show, starred or not.
  return usable.length <= 1 ? [...mine] : [...mine, ...usable.filter((id) => !saved.starred.includes(id))];
}

function control(className, label, glyph) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-shelf-agent-control ' + className;
  button.setAttribute('aria-label', label);
  button.title = label;
  button.innerHTML = icon(glyph, 16);
  return button;
}

function nameButton(agent, { role, hint, current, onPick }) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-shelf-agent';
  if (role) button.setAttribute('role', role);
  if (agent.id) button.dataset.agent = agent.id;
  if (current) button.setAttribute('aria-current', 'true');
  const glyph = document.createElement('span');
  glyph.className = 'chat-shelf-agent-icon';
  glyph.setAttribute('aria-hidden', 'true');
  if (agent.id) glyph.append(agentAvatarElement(agent, 16));
  else glyph.innerHTML = icon('star', 16);
  const text = document.createElement('span');
  text.className = 'chat-shelf-agent-text';
  text.append(Object.assign(document.createElement('span'), { className: 'chat-shelf-agent-name', textContent: agent.name || agent.id }));
  if (hint && agent.description) text.append(Object.assign(document.createElement('span'), { className: 'chat-shelf-agent-hint', textContent: agent.description }));
  button.append(glyph, text);
  button.addEventListener('click', () => onPick(agent.id));
  return button;
}

/** The Show more button and the agents behind it; `state.more` keeps it open across a redraw. */
function showMore(rest, state, role, draw) {
  if (!rest.length) return [];
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-shelf-agent chat-shelf-agents-more';
  if (role) button.setAttribute('role', role);
  button.setAttribute('aria-expanded', String(state.more));
  button.innerHTML = `<span class="chat-shelf-agent-icon" aria-hidden="true">${icon('chevron', 16)}</span><span class="chat-shelf-agent-name">${state.more ? 'Show less' : 'Show more'}</span>`;
  button.addEventListener('click', () => { state.more = !state.more; draw(); });
  return [button];
}

/** The + button's rows. `state` is kept by the caller between redraws. */
export function newSessionRows({ starred, rest }, { current, state, onPick, redraw }) {
  const row = (agent) => nameButton(agent, { role: 'menuitem', hint: true, current: agent.id === current, onPick });
  return [...starred.map(row), ...showMore(rest, state, 'menuitem', redraw), ...(state.more ? rest.map(row) : [])];
}

/** The heading's rows: Starred agents, then each agent with its handle and star. `stars` are the agents starred
    now, which can differ from the rows they stand in until the list is opened again. */
export function filterRows({ starred, rest }, { chosen, saved, stars, state, onPick, onChange, redraw }) {
  const shown = [...starred, ...(state.more ? rest : [])].map((agent) => agent.id);
  const row = (agent) => {
    const line = document.createElement('div');
    line.className = 'chat-shelf-agent-row';
    line.dataset.agentRow = agent.id;
    const name = agent.name || agent.id;
    const handle = control('is-handle', `Reorder ${name}`, 'menu');
    handle.title = 'Drag, or press the up and down arrow keys, to reorder';
    handle.addEventListener('keydown', (event) => {
      if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
      event.preventDefault();
      const order = moveBy(saved().order, shown, agent.id, event.key === 'ArrowUp' ? -1 : 1);
      if (order.join() !== saved().order.join()) onChange({ order });
    });
    bindDrag(handle, line, (target, after) => {
      const order = moveTo(saved().order, agent.id, target, after);
      if (order.join() !== saved().order.join()) onChange({ order });
    });
    const starredNow = stars.has(agent.id);
    const star = control('is-star', `${starredNow ? 'Unstar' : 'Star'} ${name}`, 'star');
    star.setAttribute('aria-pressed', String(starredNow));
    star.addEventListener('click', () => onChange({ starred: toggleStar(saved(), agent.id) }));
    line.append(handle, nameButton(agent, { current: chosen === agent.id, onPick }), star);
    return line;
  };
  return [
    nameButton({ id: null, name: 'Starred agents' }, { current: chosen === null, onPick }),
    ...starred.map(row),
    ...showMore(rest, state, '', redraw),
    ...(state.more ? rest.map(row) : []),
  ];
}

/** Drags `line` by `handle` with a mouse, pen or finger; a line marks where it will land. */
function bindDrag(handle, line, drop) {
  handle.addEventListener('pointerdown', (event) => {
    if (event.button > 0) return;
    const startY = event.clientY;
    const others = [...line.parentElement.querySelectorAll('.chat-shelf-agent-row')].filter((row) => row !== line);
    let target = null;
    let after = false;
    const clear = () => { for (const row of others) row.classList.remove('is-drop-before', 'is-drop-after'); };
    const move = (moved) => {
      line.classList.add('is-dragging');
      line.style.transform = `translateY(${moved.clientY - startY}px)`;
      clear();
      target = null;
      for (const row of others) {
        const box = row.getBoundingClientRect();
        if (moved.clientY < box.top || moved.clientY > box.bottom) continue;
        target = row;
        after = moved.clientY > box.top + box.height / 2;
        row.classList.add(after ? 'is-drop-after' : 'is-drop-before');
      }
    };
    const end = (ended) => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
      line.classList.remove('is-dragging');
      line.style.transform = '';
      clear();
      if (ended.type === 'pointerup' && target) drop(target.dataset.agentRow, after);
    };
    handle.setPointerCapture(event.pointerId);
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
  });
}
