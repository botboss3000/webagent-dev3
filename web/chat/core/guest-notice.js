// The line a visitor sees before chatting as a guest, in the app's signed-out chat and the website
// widget (docs/guest-accounts.md, "Guest archive"). `notice` is the server's
// {keep_days, archive_days}; archive_days 0 means expired guest chats are simply deleted.
export function guestNoticeText(notice, agent) {
  if (!notice || !(notice.keep_days > 0)) return '';
  const kept = `Guest chats are kept for ${notice.keep_days} days after their last use.`;
  if (!(notice.archive_days > 0)) return `${kept} Then they are deleted.`;
  const years = notice.archive_days / 365;
  const span = Number.isInteger(years) ? (years === 1 ? '1 year' : `${years} years`) : `${notice.archive_days} days`;
  return `${kept} After that, the owner of ${agent} keeps a copy for ${span} and can read it.`;
}

// Whether the website widget shows the notice: to visitors who would chat as guests (no live
// sign-in, or signed in as a guest), never to a signed-in member. `now` is in seconds.
export function widgetShowsGuestNotice({ credential, expires, identity, now }) {
  return !(credential && now < expires) || Boolean(identity?.is_guest);
}
