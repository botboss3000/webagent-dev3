'use strict';
// Adapted shared reference icon refresh; no v2 auth imports.
// Refreshes Lucide icons for newly rendered chat content Config: config/ui/chat/chat.json -> chat_common.message_bubbles, chat_common.message_gutters, chat_common.user_message_truncation.
/** Draws Lucide placeholders when a host (or the document) has any; renderer errors are contained. Drawn icons are never drawn again (components/icon/lucide-new-only.js). */
export function _refreshLucideIcons(host) {
  if (window.lucide && typeof window.lucide.createIcons === 'function') {
    try {
      const scope = host || document;
      if (scope.querySelector('[data-lucide]:not(.lucide)')) window.lucide.createIcons();
    } catch (_) {}
  }
}
