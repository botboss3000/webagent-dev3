// The live status of incoming-message review: the message is being checked, or the agent never
// received it. A message the agent never received gets a prominent notice, not a quiet hint.
const TEXT = {
  pending_review: 'Checking your message…',
  reviewing: 'Checking your message…',
  unacceptable: 'Not sent: this is outside the topics this assistant can help with. Try asking about its services instead.',
};

/**
 * Adds, updates, or removes the status line under `bubble` for `admission` ({status, error, notice}). An
 * accepted message shows none: its answer follows. `notice` is the owner's text for a refused one. `retry` sends a message whose review failed
 * again; only the newest user message shows the button (messages.css).
 */
export function updateAdmission(bubble, admission, retry = null) {
  let status = bubble.querySelector('.message-admission-status');
  if (!admission || admission.status === 'acceptable') { status?.remove(); delete bubble.dataset.admissionStatus; return; }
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
    : (admission.status === 'unacceptable' && admission.notice) || TEXT[admission.status] || '';
  if (admission.status === 'review_error' && retry) status.append(retryButton(retry));
}

/** The Try again button. It stays pressed out until `retry` ends, so one press sends once. */
export function retryButton(retry) {
  const button = Object.assign(document.createElement('button'), { type: 'button', className: 'message-admission-retry', textContent: 'Try again' });
  button.onclick = async () => {
    if (button.disabled) return;
    button.disabled = true;
    try { await retry(); } finally { button.disabled = false; }
  };
  return button;
}
