// Requests an agent can make of the app itself, carried by the snapshot's `app_view` (only the
// authenticated snapshot can ask; tool text cannot): a private credential form in the chat, the
// registration dialog, or opening another app page. The checks and routes are the old chat's
// (web/chat/core/app-control.js). A page navigation never discards a draft in the composer.
import { createAppViewDispatcher, appViewUrl, credentialRequest, accessRequest, siteRequest } from '../core/app-control.js';
import { openRegistrationDialog } from '../core/registration.js';

export function createAppView({ me, sessionId, panels, composer, request, note, navigate = true }) {
  const dispatch = createAppViewDispatcher();
  return {
    handle(view) {
      if (!view) return;
      // A credential form is session state: it shows, keeps what is typed, or clears with the snapshot.
      panels.credential(credentialRequest(view, me), sessionId);
      panels.access(accessRequest(view, me), sessionId);
      panels.site(siteRequest(view, me), sessionId);
      if (!navigate) return;
      dispatch(view, me, (detail) => {
        if (detail.destination === 'credential' || detail.destination === 'chat') return;
        if (detail.destination === 'registration') { openRegistrationDialog({ request }); return; }
        if (composer.querySelector('.composer-input')?.value?.trim()) {
          note('Your draft was preserved. Request navigation again when ready.');
          return;
        }
        const url = appViewUrl(detail.destination, detail.agent_id, location.href, detail.target_session_id);
        if (url) location.assign(url);
      });
    },
  };
}
