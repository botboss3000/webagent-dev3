// What the viewer may do in the open session, from the snapshot's `access` block: someone who
// cannot send gets a read-only input and send button, someone who cannot control cannot Stop,
// and queued-message controls follow can_manage_queue. Only changes are applied, so dictation
// and the composer keep their own states in between.
export function createAccess(composer, surface) {
  let access = null;
  let applied = null;
  const can = (key) => access?.[key] !== false;
  function apply() {
    const state = `${can('can_send')}/${can('can_control')}`;
    if (state === applied) return;
    applied = state;
    const field = composer.querySelector('.composer-input');
    if (field) field.readOnly = !can('can_send');
    for (const button of composer.querySelectorAll('.composer-btn-send')) button.disabled = !can('can_send');
    for (const button of composer.querySelectorAll('.composer-btn-stop')) button.disabled = !can('can_control');
  }
  return {
    update(data) {
      if (!data?.access) return;
      access = data.access;
      surface.chatAccess = access;
      apply();
    },
    /** Re-applies after the composer redraws a control. */
    refresh() { applied = null; apply(); },
    canSend: () => can('can_send'),
    canControl: () => can('can_control'),
    operatorReply: () => access?.operator_reply === true,
    canManageQueue: () => can('can_manage_queue') && can('can_control'),
  };
}
