// The live status of admission review on a message: whether a manager reviewed it and whether the
// agent received it. A message the agent never received gets a prominent notice, not a quiet hint.
const TEXT = {
  pending_review: 'Awaiting manager review…',
  reviewing: 'Manager is reviewing this message…',
  acceptable: 'Accepted by the manager',
  unacceptable: 'Not sent: this is outside the topics this assistant can help with. Try asking about its services instead.',
};

/** Adds, updates, or removes the status line under `bubble` for `admission` ({status, error}). */
export function updateAdmission(bubble, admission) {
  let status = bubble.querySelector('.message-admission-status');
  if (!admission) { status?.remove(); delete bubble.dataset.admissionStatus; return; }
  if (!status) {
    status = Object.assign(document.createElement('p'), { className: 'message-admission-status' });
    status.setAttribute('role', 'status');
    status.setAttribute('aria-live', 'polite');
    bubble.append(status);
  }
  bubble.dataset.admissionStatus = admission.status;
  status.classList.toggle('is-blocked', ['unacceptable', 'review_error'].includes(admission.status));
  status.textContent = admission.status === 'review_error'
    ? admission.error || 'Review failed. This message was not sent to the agent.'
    : TEXT[admission.status] || '';
}
