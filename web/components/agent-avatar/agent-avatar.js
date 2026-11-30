// The default agent identity mark: the first letter of the agent's name on the colour stored
// with that agent. Custom avatars will replace this placeholder later.
const SAFE_COLOR = /^#[0-9a-fA-F]{6}$/;
const FALLBACK_COLOR = 'var(--bg-tint-2)';

/** The first letter or digit of an agent's name, uppercased. */
export function agentInitial(name) {
  for (const char of String(name ?? '').trim()) {
    if (/[\p{L}\p{N}]/u.test(char)) return char.toUpperCase();
  }
  return '?';
}

/** A stored agent colour when it is a plain six-digit hex value. */
export function agentColor(value) {
  const color = String(value ?? '').trim();
  return SAFE_COLOR.test(color) ? color : '';
}

/** Inline geometry shared by the DOM and markup forms of the placeholder. */
function styleFor(size, color) {
  const px = Math.max(8, Math.round(Number(size) || 18));
  return [
    `width:${px}px`,
    `height:${px}px`,
    'border-radius:50%',
    'display:inline-flex',
    'align-items:center',
    'justify-content:center',
    `flex:0 0 ${px}px`,
    `background:${color || FALLBACK_COLOR}`,
    'color:#fff',
    `font-size:${px >= 32 ? Math.round(px * 0.4) : Math.max(8, Math.round(px * 0.55))}px`,
    'font-weight:600',
    'line-height:1',
    'text-transform:uppercase',
    'letter-spacing:0',
    'user-select:none',
  ].join(';');
}

/** The placeholder avatar as an element, for a DOM row or menu item. */
export function agentAvatarElement(agent, size = 18) {
  const element = document.createElement('span');
  element.className = 'agent-placeholder-avatar';
  element.setAttribute('aria-hidden', 'true');
  element.style.cssText = styleFor(size, agentColor(agent?.avatar_color));
  element.textContent = agentInitial(agent?.name);
  return element;
}

/** The placeholder avatar as markup, for the Sessions table's HTML rows. */
export function agentAvatarHtml(agent, size = 18) {
  return `<span class="agent-placeholder-avatar" aria-hidden="true" style="${styleFor(
    size,
    agentColor(agent?.avatar_color),
  )}">${agentInitial(agent?.name)}</span>`;
}
