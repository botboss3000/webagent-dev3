// A long message of the user's folds to a few lines with a "See more" toggle beneath it, so one
// long paste does not push the conversation out of view. Settings: the user_clamp block of
// chat-messages.json ({enabled, max_lines, expand_label, collapse_label}).

const UNFOLDED = '.chat-attachments, .message-admission-status, .message-not-reviewed, .notice-label, .bubble-pointed';

// Bubbles waiting to be measured in the next frame.
let waiting = [];

/** Measures once the row is on screen; adds the toggle after the bubble only when text is hidden. */
export function applyUserClamp(row, bubble, config) {
  if (!config || config.enabled === false) return;
  const lines = Math.max(1, Math.min(100, Number(config.max_lines) || 3));
  if (!waiting.length) requestAnimationFrame(clampWaiting);
  waiting.push({ bubble, config, lines });
}

/** Folds the long bubbles of one batch: every bubble is measured before any is changed, so a batch
 *  of rows costs one layout, not one per row. */
function clampWaiting() {
  const batch = waiting;
  waiting = [];
  batch.filter(isLong).forEach(fold);
}

/** True when the bubble's text is taller than its allowed lines. */
function isLong({ bubble, lines }) {
  if (!bubble.isConnected) return false;
  const style = getComputedStyle(bubble);
  const lineHeight = parseFloat(style.lineHeight) || 20;
  const padding = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom);
  // Files and the review status stand under the text and never fold.
  const under = [...(bubble.children || [])].filter((node) => node.matches(UNFOLDED)).reduce((sum, node) => {
    const { marginTop, marginBottom } = getComputedStyle(node);
    return sum + node.offsetHeight + (parseFloat(marginTop) || 0) + (parseFloat(marginBottom) || 0);
  }, 0);
  return bubble.scrollHeight - padding - under > lineHeight * lines + 1;
}

/** Clamps the bubble's text and adds its "See more" toggle. */
function fold({ bubble, config, lines }) {
  // Only the text is clamped, so the bubble's own padding never shows a clipped extra line, and
  // the toggle sits inside the bubble under it. Files and the admission status stay outside the text.
  const text = document.createElement('div');
  text.className = 'bubble-clamp-text';
  text.style.setProperty('--user-clamp-lines', String(lines));
  const lineHeight = parseFloat(getComputedStyle(bubble).lineHeight);
  text.style.setProperty('--user-clamp-line-height', (lineHeight > 0 ? lineHeight : 20) + 'px');
  for (const node of [...bubble.childNodes]) {
    if (node.nodeType === Node.ELEMENT_NODE && node.matches(UNFOLDED)) continue;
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
}
