// Links the WebAgent browser extension to the signed-in account without a prompt. Once per page:
// the exchange is between this window and the extension's content script (ui/chat/core/browser-link.js).
import { mountBrowserLink } from '../../../ui/chat/core/browser-link.js';

let mounted = false;

export function linkBrowserExtension(request) {
  if (mounted) return;
  mounted = true;
  mountBrowserLink({ request });
}
