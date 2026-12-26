// What a person answers in a chat's panels, over the caller's `request(path, method, body)`: the
// chat's client uses them, and so does the page that shows only the panels (web/handover/).
export const decisions = (request) => ({
  /** Submits a decision for a pending approval. */
  decide: (id, body) => request('/approvals/' + id + '/decision', 'POST', body),
  /** Requests cancellation of a run. */
  cancel: (id, body) => request('/runs/' + id + '/cancel', 'POST', body),
  /** Resolves an uncertain run through its recovery endpoint. */
  recover: (id, body) => request('/runs/' + id + '/recovery', 'POST', body),
  answerComponent: (id, cid, body) => request('/sessions/' + encodeURIComponent(id) + '/components/' + encodeURIComponent(cid) + '/answer', 'POST', body),
  dismissComponent: (id, cid) => request('/sessions/' + encodeURIComponent(id) + '/components/' + encodeURIComponent(cid) + '/dismiss', 'POST', { answer: null }),
});
