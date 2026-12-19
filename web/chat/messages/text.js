// Message text: Markdown when the page has marked and DOMPurify (chat/session/session.js loads
// them), else plain text with its line breaks. Agent replies also get maths, code-block Copy,
// and syntax colours (rich.js).
import { enrichMarkdown, fitTables, parseMarkdown } from './rich.js';

/* Fills `target` with Markdown when the page has marked and DOMPurify, else plain text. */
export function fillText(target, text) {
  if (window.marked?.parse && window.DOMPurify?.sanitize) {
    target.innerHTML = window.DOMPurify.sanitize(window.marked.parse(String(text), { gfm: true, breaks: true }), { FORBID_ATTR: ['style'] });
    for (const link of target.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    fitTables(target);
  } else target.textContent = String(text);
}

/* Agent text is Markdown when the page has marked and DOMPurify (chat/session/session.js loads
   them); everything else, and Markdown without them, is plain text with its line breaks. */
export function fillBubble(bubble, role, text) {
  if (role === 'agent' && window.marked?.parse && window.DOMPurify?.sanitize) {
    bubble.classList.add('bubble-md');
    bubble.innerHTML = window.DOMPurify.sanitize(parseMarkdown(text), { FORBID_ATTR: ['style'] });
    for (const link of bubble.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    enrichMarkdown(bubble);
    return;
  }
  bubble.textContent = String(text);
}
