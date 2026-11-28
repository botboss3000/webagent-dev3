// A long message of the user's folds to a few lines with a "See more" toggle beneath it, so one
// long paste does not push the conversation out of view. Settings: the user_clamp block of
// chat-messages.json ({enabled, max_lines, expand_label, collapse_label}).

/** Measures once the row is on screen; adds the toggle after the bubble only when text is hidden. */
export function applyUserClamp(row, bubble, config) {
  if (!config || config.enabled === false) return;
  const lines = Math.max(1, Math.min(100, Number(config.max_lines) || 3));
  requestAnimationFrame(() => {
    if (!bubble.isConnected) return;
    const style = getComputedStyle(bubble);
    const lineHeight = parseFloat(style.lineHeight) || 20;
    const padding = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom);
    if (bubble.scrollHeight - padding <= lineHeight * lines + 1) return;
    // Only the text is clamped, so the bubble's own padding never shows a clipped extra line, and
    // the toggle sits inside the bubble under it. Files and the admission status stay outside the text.
    const text = document.createElement('div');
    text.className = 'bubble-clamp-text';
    text.style.setProperty('--user-clamp-lines', String(lines));
    for (const node of [...bubble.childNodes]) {
      if (node.nodeType === Node.ELEMENT_NODE && node.matches('.chat-attachments, .message-admission-status, .notice-label')) continue;
      text.append(node);
    }
    bubble.prepend(text);
    const label = bubble.querySelector(':scope > .notice-label');
    if (label) bubble.prepend(label);
    const toggle = Object.assign(document.createElement('button'), {
      type: 'button', className: 'user-clamp-toggle', textContent: config.expand_label || 'See more',
    });
    toggle.setAttribute('aria-expanded', 'false');
    toggle.addEventListener('click', () => {
      const open = text.classList.toggle('is-expanded');
      toggle.textContent = open ? config.collapse_label || 'Show less' : config.expand_label || 'See more';
      toggle.setAttribute('aria-expanded', String(open));
    });
    text.after(toggle);
  });
}
