// The "Open auditor chat" link for an audit card, or null when the broker has not recorded the auditor's chat yet.
export function auditorLink(data, doc = document) {
  const sid = data?.auditor_session_id;
  if (typeof sid !== 'string' || !/^[A-Za-z0-9-]{1,128}$/.test(sid)) return null;
  const link = doc.createElement('a');
  link.className = 'v3-audit-open';
  link.href = '/app?session_id=' + encodeURIComponent(sid);
  link.textContent = 'Open auditor chat';
  return link;
}
