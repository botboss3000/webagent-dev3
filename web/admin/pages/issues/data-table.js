// A sortable, filterable table for admin pages, modelled on the v2 database viewer: each
// column header opens a menu to sort, pick the values to show (searchable checklist) or hide
// the column; a search box matches any shown cell. Rows are filtered and sorted here, in the
// browser. State (sort, value filters, hidden columns) is kept per `storageKey` in
// localStorage, read and written inside try/catch so a blocked store changes nothing.
const el = (tag, cls = '', text = '') => { const n = document.createElement(tag); if (cls) n.className = cls; if (text) n.textContent = text; return n; };
const PAGE = 50;

/** The text a cell shows and filters on. */
export function cellText(column, row) {
  const value = column.value ? column.value(row) : row[column.key];
  return value == null ? '' : String(value);
}

/** `rows` after `state`'s search, value filters and sort, for `columns`. Pure. */
export function viewRows(rows, columns, state) {
  const query = (state.query || '').trim().toLowerCase();
  const shown = columns.filter((column) => !state.hidden.includes(column.key));
  let out = rows.filter((row) => columns.every((column) => {
    const excluded = state.excluded[column.key];
    return !excluded || !excluded.includes(cellText(column, row));
  }));
  if (query) out = out.filter((row) => shown.some((column) => cellText(column, row).toLowerCase().includes(query)));
  const column = columns.find((item) => item.key === state.sort?.key);
  if (column) {
    const dir = state.sort.dir === 'desc' ? -1 : 1;
    const key = (row) => (column.sortValue ? column.sortValue(row) : cellText(column, row));
    out = [...out].sort((a, b) => {
      const x = key(a), y = key(b);
      return (typeof x === 'number' && typeof y === 'number' ? x - y : String(x).localeCompare(String(y), undefined, {numeric: true})) * dir;
    });
  }
  return out;
}

function load(key) {
  try { const raw = localStorage.getItem(key); if (raw) return JSON.parse(raw); } catch { /* defaults */ }
  return null;
}
function save(key, state) {
  try { localStorage.setItem(key, JSON.stringify({sort: state.sort, excluded: state.excluded, hidden: state.hidden})); } catch { /* not kept */ }
}

/**
 * Mount a table in `host`. `columns`: [{key, label, value?(row), sortValue?(row), render?(row)}];
 * `onRow(row)` runs when a row is chosen. Returns {setRows(rows)}.
 */
export function createDataTable({host, columns, storageKey, onRow = () => {}, defaults = {}}) {
  const stored = load(storageKey);
  const state = {query: '', page: 0, sort: defaults.sort || null, excluded: defaults.excluded || {}, hidden: defaults.hidden || [], ...(stored || {})};
  state.query = ''; state.page = 0;
  let rows = [], menu = null;
  const bar = el('div', 'dt-bar');
  const search = el('input', 'ac-input dt-search');
  search.type = 'search'; search.placeholder = 'Search'; search.setAttribute('aria-label', 'Search the table');
  const count = el('span', 'dt-count');
  const restore = el('button', 'members-btn dt-restore', 'Show hidden columns');
  restore.type = 'button';
  const clear = el('button', 'members-btn dt-clear', 'Clear filters');
  clear.type = 'button';
  bar.append(search, count, clear, restore);
  const wrap = el('div', 'dt-wrap');
  const table = el('table', 'dt-table');
  wrap.append(table);
  const pager = el('div', 'dt-pager');
  host.replaceChildren(bar, wrap, pager);

  const changed = () => { state.page = 0; save(storageKey, state); draw(); };
  search.oninput = () => { state.query = search.value; state.page = 0; draw(); };
  restore.onclick = () => { state.hidden = []; changed(); };
  clear.onclick = () => { state.excluded = {}; state.query = ''; search.value = ''; changed(); };

  function closeMenu() { menu?.remove(); menu = null; document.removeEventListener('pointerdown', outside, true); }
  function outside(event) { if (menu && !menu.contains(event.target)) closeMenu(); }

  function openMenu(column, anchor) {
    closeMenu();
    menu = el('div', 'dt-menu');
    menu.setAttribute('role', 'dialog');
    menu.setAttribute('aria-label', column.label + ' column');
    const actions = el('div', 'dt-menu-actions');
    for (const [label, dir] of [['Sort A → Z', 'asc'], ['Sort Z → A', 'desc']]) {
      const b = el('button', 'members-btn', label); b.type = 'button';
      b.onclick = () => { state.sort = {key: column.key, dir}; closeMenu(); changed(); };
      actions.append(b);
    }
    const hide = el('button', 'members-btn', 'Hide column'); hide.type = 'button';
    hide.onclick = () => { state.hidden = [...new Set([...state.hidden, column.key])]; closeMenu(); changed(); };
    actions.append(hide);
    const find = el('input', 'ac-input dt-menu-search');
    find.type = 'search'; find.placeholder = 'Search values'; find.setAttribute('aria-label', 'Search ' + column.label + ' values');
    const values = [...new Set(rows.map((row) => cellText(column, row)))].sort((a, b) => a.localeCompare(b, undefined, {numeric: true}));
    const excluded = new Set(state.excluded[column.key] || []);
    const list = el('div', 'dt-menu-values');
    const all = el('label', 'dt-menu-value');
    const allBox = el('input'); allBox.type = 'checkbox';
    all.append(allBox, document.createTextNode('Select all'));
    function drawValues() {
      const term = find.value.trim().toLowerCase();
      list.replaceChildren(all);
      allBox.checked = excluded.size === 0;
      for (const value of values.filter((v) => !term || v.toLowerCase().includes(term))) {
        const item = el('label', 'dt-menu-value');
        const box = el('input'); box.type = 'checkbox'; box.checked = !excluded.has(value);
        box.onchange = () => { if (box.checked) excluded.delete(value); else excluded.add(value); allBox.checked = excluded.size === 0; };
        item.append(box, document.createTextNode(value || '(blank)'));
        list.append(item);
      }
    }
    allBox.onchange = () => { if (allBox.checked) excluded.clear(); else values.forEach((v) => excluded.add(v)); drawValues(); };
    find.oninput = drawValues;
    drawValues();
    const apply = el('button', 'members-btn dt-apply', 'Apply'); apply.type = 'button';
    apply.onclick = () => {
      if (excluded.size) state.excluded = {...state.excluded, [column.key]: [...excluded]};
      else { const next = {...state.excluded}; delete next[column.key]; state.excluded = next; }
      closeMenu(); changed();
    };
    menu.append(actions, find, list, apply);
    document.body.append(menu);
    const box = anchor.getBoundingClientRect();
    const width = Math.min(280, window.innerWidth - 32);
    menu.style.width = width + 'px';
    menu.style.left = Math.max(16, Math.min(box.left, window.innerWidth - width - 16)) + 'px';
    menu.style.top = Math.min(box.bottom + 4, window.innerHeight - 120) + 'px';
    setTimeout(() => document.addEventListener('pointerdown', outside, true));
    find.focus();
  }

  function draw() {
    const shown = columns.filter((column) => !state.hidden.includes(column.key));
    const view = viewRows(rows, columns, state);
    const pages = Math.max(1, Math.ceil(view.length / PAGE));
    state.page = Math.min(state.page, pages - 1);
    count.textContent = view.length === rows.length ? rows.length + ' entries' : view.length + ' of ' + rows.length + ' entries';
    restore.hidden = state.hidden.length === 0;
    clear.hidden = Object.keys(state.excluded).length === 0 && !state.query;
    const head = el('thead'), tr = el('tr');
    for (const column of shown) {
      const th = el('th');
      const b = el('button', 'dt-head', column.label); b.type = 'button';
      if (state.sort?.key === column.key) b.append(el('span', 'dt-sort', state.sort.dir === 'desc' ? ' ▼' : ' ▲'));
      if (state.excluded[column.key]) { b.append(el('span', 'dt-filtered', ' ●')); b.setAttribute('aria-label', column.label + ' (filtered)'); }
      b.onclick = () => openMenu(column, b);
      th.append(b); tr.append(th);
    }
    head.append(tr);
    const body = el('tbody');
    for (const row of view.slice(state.page * PAGE, (state.page + 1) * PAGE)) {
      const line = el('tr', 'dt-row');
      line.tabIndex = 0;
      line.onclick = () => onRow(row);
      line.onkeydown = (event) => { if (event.key === 'Enter') onRow(row); };
      for (const column of shown) {
        const td = el('td');
        if (column.render) td.append(column.render(row)); else td.textContent = cellText(column, row);
        line.append(td);
      }
      body.append(line);
    }
    if (!view.length) { const empty = el('tr'); const td = el('td', 'dt-empty', rows.length ? 'No entries match.' : 'No entries yet.'); td.colSpan = shown.length || 1; empty.append(td); body.append(empty); }
    table.replaceChildren(head, body);
    pager.replaceChildren();
    if (pages > 1) {
      const prev = el('button', 'members-btn', 'Previous'), next = el('button', 'members-btn', 'Next');
      prev.type = next.type = 'button';
      prev.disabled = state.page === 0; next.disabled = state.page >= pages - 1;
      prev.onclick = () => { state.page--; draw(); }; next.onclick = () => { state.page++; draw(); };
      pager.append(prev, el('span', 'dt-count', 'Page ' + (state.page + 1) + ' of ' + pages), next);
    }
  }
  return { setRows(next) { rows = next; draw(); } };
}
