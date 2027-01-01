// The live preview's bar (docs/live-preview.md). The app adds this file to /app only for an
// administrator who sees a preview, always from the release, and it imports nothing: an
// unreleased page edit that breaks the page must not take the way out along.
//
// The bar shows only when there is something to say: the page did not start, the copy is out of
// date, tasks clash, one of several versions is shown, or a file's draft no longer fits the release. On Builds it also stands in for the page's own switch
// when that is missing (web/admin/pages/builds/live-preview.js).

const POLL_MS = 15000;
const START_MS = 20000; // a page that has not started by then counts as broken
const BUILDS = '#/admin/builds';
const PRESS_MS = 2000; // the panel opens at once; the switch answers within seconds
const OFF_MS = 8000;
const PANEL = '.lp-panel .lp-switch';
const CONTROLS = '.qstrip[data-lane="live-preview"]'; // the Live preview lane on Builds

/** What the bar says for a state: `{text, link}`, `{versions}` or `{broken}`; null hides it. */
export function message(state, started = true, controls = true) {
  if (!started) return { broken: true, text: 'This page did not start with the preview on.' };
  if (!state || !state.on) return null;
  if (!controls) return { broken: true, text: 'Builds did not load fully with the preview on.' };
  if (state.outdated_minutes) {
    return { text: `Preview out of date (${state.outdated_minutes} min)`, link: true };
  }
  const groups = state.groups || [];
  const clashes = groups.filter((group) => group.kind === 'conflict');
  if (clashes.length) {
    const out = clashes.flatMap((group) => group.members.filter((member) => !member.shown));
    const names = [...new Set(out.map((member) => member.task_id))];
    const more = names.length > 1 ? ` +${names.length - 1} more` : '';
    return { text: `Conflict with ${names[0]}${more}`, link: true };
  }
  const versions = groups.filter((group) => group.kind === 'versions');
  if (versions.length) return { versions };
  const unfit = state.misfits || [];
  const files = unfit.flatMap((task) => task.files);
  if (!files.length) return null;
  const more = files.length > 1 ? ` +${files.length - 1} more` : '';
  return { text: `Shows the release, not the draft of ${unfit[0].task_id}: ${files[0]}${more}`, link: true };
}

/** Whether Builds has stood without its Live preview lane since `since` for too long; `[missing, since]`. */
export function missingControls(onBuilds, found, since, now) {
  if (!onBuilds || found) return [false, null];
  const from = since === null ? now : since;
  return [now - from >= START_MS, from];
}

/** What "Turn preview off" asks for: a browser with one task's own view closes that view; the switch is the account's. */
export function offRequest(state) {
  return state && state.own ? { action: 'close' } : { action: 'switch', on: false };
}

const element = (tag, text, props = {}) => Object.assign(document.createElement(tag), { textContent: text }, props);

async function json(path, body) {
  const headers = {};
  if (body) {
    const me = await fetch('/api/v3/auth/me', { cache: 'no-store' }).then((r) => r.json());
    Object.assign(headers, { 'content-type': 'application/json', 'x-csrf-token': me.csrf_token || '' });
  }
  const response = await fetch('/api/v3/admin/live-preview' + path, {
    method: body ? 'POST' : 'GET', cache: 'no-store', headers, body: body && JSON.stringify(body),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(data.error || 'Request failed (' + response.status + ')'), { status: response.status });
  return data;
}

function install() {
  const bar = element('div', '', { id: 'live-preview-bar', hidden: true });
  bar.setAttribute('role', 'status');
  document.body.append(bar);
  let state = null;
  let shown = '';
  let started = true;
  let controls = true;
  let since = null;
  let stuck = null; // which of the page's own controls did nothing: 'panel' or 'off'
  let pressed = 0;
  let busy = false;

  const fit = () => {
    document.documentElement.style.setProperty('--live-preview-bar', bar.hidden ? '0px' : bar.offsetHeight + 'px');
  };
  const failed = (error) => {
    busy = false;
    shown = '';
    draw();
    bar.append(element('span', error.message, { className: 'lp-error' }));
    fit();
  };

  /** Wait for the copy made after this one, then load the page from it. */
  async function reloadWhenMade(before) {
    for (let tries = 0; tries < 40; tries += 1) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const next = await json('/bar').catch(() => null);
      if (next && (!next.on || (next.build && next.build !== before))) break;
    }
    location.reload();
  }

  async function act(body, wait) {
    if (busy) return;
    busy = true;
    bar.querySelectorAll('button, select').forEach((control) => { control.disabled = true; });
    try {
      const before = state && state.build;
      await json('', body);
      if (wait) await reloadWhenMade(before);
      else location.reload();
    } catch (error) { failed(error); }
  }

  function draw() {
    const say = message(state, started, controls);
    const key = JSON.stringify(say);
    if (busy || key === shown) return;
    shown = key;
    bar.hidden = !say;
    bar.replaceChildren();
    if (say && say.versions) {
      for (const group of say.versions) {
        const label = element('label', '');
        const select = element('select', '', { className: 'ac-input' });
        for (const member of group.members) {
          select.append(element('option', 'version ' + (member.version || member.task_id), { value: member.key, selected: member.shown }));
        }
        select.addEventListener('change', () => act({ action: 'pick', group: group.id, task: select.value }, true));
        label.append(element('span', 'Showing'), select, element('span', 'of ' + group.name));
        bar.append(label);
      }
    } else if (say) {
      bar.append(element('span', say.text));
      if (say.link) bar.append(element('a', 'Open Builds', { href: BUILDS }));
      if (say.broken) {
        const off = element('button', 'Turn preview off', { type: 'button' });
        off.addEventListener('click', () => act(offRequest(state), false));
        bar.append(off);
      }
    }
    fit();
  }

  async function look() {
    if (document.hidden) return;
    try { state = await json('/bar'); } catch (error) {
      if (error.status === 401 || error.status === 403) state = null;
    }
    draw();
  }

  const booting = () => document.body.classList.contains('is-booting');
  setTimeout(() => {
    started = !booting();
    draw();
    const watch = setInterval(() => {
      if (booting()) return;
      clearInterval(watch);
      started = true;
      draw();
    }, 1000);
  }, START_MS);
  setInterval(() => {
    if (document.hidden || booting()) return;
    let missing;
    const onBuilds = location.hash.startsWith(BUILDS);
    [missing, since] = missingControls(onBuilds, document.querySelector(CONTROLS), since, Date.now());
    if (!onBuilds || (stuck === 'panel' && document.querySelector(PANEL))) stuck = null;
    if (controls === !(missing || stuck)) return;
    controls = !controls;
    draw();
  }, 1000);
  // A broken edit may leave the lane but no panel behind it, or a switch that does nothing.
  document.addEventListener('click', (event) => {
    const target = event.target.closest ? event.target : null;
    clearTimeout(pressed); // whatever was pressed next may have closed the panel again
    if (!target) return;
    if (target.closest(CONTROLS + ' button')) {
      if (document.querySelector(PANEL)) return;
      pressed = setTimeout(() => { if (!document.querySelector(PANEL)) stuck = 'panel'; }, PRESS_MS);
    } else if (target.closest('.lp-panel .lp-switch, .lp-panel .lp-off')) {
      setTimeout(async () => {
        await look();
        if (state && state.on) stuck = 'off';
      }, OFF_MS);
    }
  }, true);
  window.addEventListener('resize', fit);
  document.addEventListener('visibilitychange', look);
  setInterval(look, POLL_MS);
  look();
}

if (typeof document !== 'undefined') install();
