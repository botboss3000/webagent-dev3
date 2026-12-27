// How long an action's result waits for the page, and what it says changed. Free of browser
// APIs, so node --test can check it (settle.test.mjs); core.js feeds it the page driver.
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

// After an input the page may answer late (a saved notice, a new page). While a document is
// loading the result waits for it, up to LOAD_MS. Once loaded: wait for a first change up to
// FIRST_MS, then until the page has been quiet for QUIET_MS, at most CAP_MS from the load. A new
// document (the click navigated) counts as a change and is watched once it has loaded, only
// where `probe.allowed()` says the extension's script may run there.
const LOAD_MS = 15000, FIRST_MS = 1500, QUIET_MS = 400, CAP_MS = 3000, STEP_MS = 100;

export async function settleByChange(probe, now = () => Date.now(), wait = sleep) {
  const start = now();
  let changed = false, loadedAt = null;
  for (;;) {
    const state = await probe.changes().catch(() => null);
    if (!state) changed = true;
    // Both the document and the tab: a tab loading its next page still shows the old, complete one.
    const loaded = (!state || state.ready === 'complete') && await probe.loaded().catch(() => false);
    if (!loaded) {
      loadedAt = null;
      if (now() - start >= LOAD_MS) return {changed: true, still_loading: true};
    } else {
      loadedAt ??= now();
      if (!state) {
        // A new page: watch it only where the extension may run its script.
        if (!await probe.allowed().catch(() => false)) return {changed: true};
        await probe.watch().catch(() => {});
      } else {
        if (state.count > 0) changed = true;
        if (!changed && now() - loadedAt >= FIRST_MS) return {changed: false};
        if (changed && state.quiet >= QUIET_MS) return {changed: true};
      }
      if (now() - loadedAt >= CAP_MS) return {changed, still_changing: changed};
    }
    await wait(STEP_MS);
  }
}

// What an action changed, short: address, title, controls that came and went (as `role "name"`,
// never a field's value), from the read before and the read after. The new read becomes the
// tab's latest, so refs in it can be used next.
const CHANGE_LIMIT = 10;
export function changeSummary(before, after, settled) {
  const out = {};
  // A tab that left the site list shows its host only.
  if (after.host) out.host = after.host;
  else {
    if (before.url !== after.url) out.url = after.url;
    if (before.title !== after.title) out.title = after.title;
  }
  const count = list => list.reduce((m, x) => m.set(x, (m.get(x) || 0) + 1), new Map());
  const diff = (a, b) => {
    const left = count(b), out = [];
    for (const [ref, label] of a) {
      if (left.get(label) > 0) left.set(label, left.get(label) - 1); else out.push([ref, label]);
    }
    return out;
  };
  // With no earlier read there is nothing to compare controls with.
  const known = Array.isArray(before.controls) && Array.isArray(after.controls);
  const added = known ? diff(after.controls, before.controls.map(c => c[1])) : [];
  const removed = known ? diff(before.controls, after.controls.map(c => c[1])) : [];
  const shown = list => list.slice(0, CHANGE_LIMIT).map(([ref, label]) => ref == null ? label : `[${ref}] ${label}`);
  if (added.length) out.added = shown(added);
  if (removed.length) out.removed = shown(removed.map(([, label]) => [null, label]));
  if (added.length > CHANGE_LIMIT || removed.length > CHANGE_LIMIT) {
    out.more = Math.max(0, added.length - CHANGE_LIMIT) + Math.max(0, removed.length - CHANGE_LIMIT);
  }
  if (settled.still_loading) out.still_loading = 'The page was still loading after 15 s; read it again in a moment';
  if (settled.still_changing) out.still_changing = 'The page kept changing for 3 s (an animation or ticker); read it to see where it stands';
  const visible = Object.keys(out).some(key => !['still_changing', 'still_loading'].includes(key)) || settled.changed;
  if (!visible) out.no_visible_change = 'No visible change was seen; this does not mean the action failed: read the page to check';
  return out;
}
