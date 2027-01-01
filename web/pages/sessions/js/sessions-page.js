'use strict';

/**
 * 🤖 AI CODING AGENT — for column layout changes, edit column-config.js, NOT this file.
 *    This file is a GENERIC RENDERER — every column, breakpoint, sort key, and
 *    data source is read from the config objects in column-config.js.
 *
 * Sessions Table panel.
 *
 * Renders a table of all the user's sessions with per-session stats:
 * agent, title, status, message count, input/output tokens, cost, duration.
 * Clicking a row switches the main chat to that session.
 *
 * Lazy init: first call to startSessions() lazily initializes; subsequent
 * calls re-render the data.
 */

import { blockHTML,bindNotes,flagToggle,isLive,liveRingHTML,rowFlag,setFlagCatalog,tickTimes } from '../../../chat/controls/session-dropdown/row.js';
import { _esc,_escAttr,_fmtTime,_formatRelativeTime,positionKebabPopup,icon,claudeMark,codexMark,ICON_PICKER_ICONS,compareSessionsByPinnedOrder,createSessionAdapter } from './adapter.js';
import { advanceDeleteBtn,resetDeleteBtn } from './delete-control.js';
import { openStoragePanel,usedPercent } from './storage-panel.js';
import { bindSessionMenu,openSessionMenu } from '../../../components/session-menu/session-menu.js';
import { leaveChat } from '../../../chat/sharing/leave-chat.js';
import { NARROW } from '../../../components/narrow/narrow.js';
import { agentAvatarHtml } from '../../../components/agent-avatar/agent-avatar.js';
import { loadViewerConfig,getColumns,getGutterConfig,getDataSources,getBreakpointRules,getHiddenColumns,getStickyTotalWidth,respHideClass } from './column-config.js';
import { SECTION_KEYS,SECTION_LABELS,canMark,disarmMark,goToSection,isArchived,isMainChat,keepHeaderInView,layoutStickySections,markButtonsHTML,readMode,readOpenSections,sessionSection,toggleOpenSection,writeMode } from '../../../chat/session/sections.js';
import { changeSection,sectionActions } from '../../../chat/session/section-changes.js';
import { watchPlaces } from '../../../chat/session/row-motion.js';
import { icon as svgIcon } from '../../../components/icon/icon.js';

export function mountSessions(host, options) {
  const abort=new AbortController(), timers=new Set(), intervals=new Set(), observers=[];
  let disposed=false, loadGeneration=0, searchGeneration=0, batchBusy=false;
  const setTimeout=(fn,ms)=>{const id=window.setTimeout(()=>{timers.delete(id);if(!disposed)fn();},ms);timers.add(id);return id;};
  const clearTimeout=id=>{window.clearTimeout(id);timers.delete(id);};
  const setInterval=(fn,ms)=>{const id=window.setInterval(()=>{if(!disposed)fn();},ms);intervals.add(id);return id;};
  const clearInterval=id=>{window.clearInterval(id);intervals.delete(id);};
  const _listen=(target,type,fn,opts={})=>target.addEventListener(type,fn,{...(typeof opts==='boolean'?{capture:opts}:opts),signal:abort.signal});
  const ResizeObserver=class extends window.ResizeObserver { constructor(fn){super(fn);observers.push(this);} };
  const app={currentUserId:options.userId,get currentSessionId(){return options.getSessionId();}};
  const adapter=createSessionAdapter({...options,isAlive:()=>!disposed,changed:()=>options.changed()});
  const cache=new Map();
  const readAgentCache=key=>cache.get(key),writeAgentCache=(key,value)=>cache.set(key,value);
  const ensureAgentCacheHydrated=()=>Promise.resolve();
  const kvRead=key=>adapter.loadState(key),kvWrite=(key,legacy,value)=>adapter.saveState(key,value);
  const primeSessionMetadataCache=()=>{},enrichSessions=async rows=>rows;
  const hydrateAgentDisplay=async()=>[];
  const populateSessionSelect=()=>options.changed();
  const switchToSession=id=>options.open(id);
  const togglePin=id=>adapter.mutate(id,'patch',{pinned:!adapter.rows.get(id)?.pinned});
  const autoRenameSession=()=>Promise.reject(Error('On-demand automatic naming is pending in V3'));
  const startRename=(id,row)=>{
    const label=row.querySelector('.session-row-title-label');if(!label||label.querySelector('input'))return;
    const input=document.createElement('input');input.className='ac-input';input.value=adapter.rows.get(id)?.title||'';input.setAttribute('aria-label','Rename session');
    label.replaceChildren(input);input.focus();input.select();
    _listen(input,'keydown',async e=>{if(e.key==='Escape'){label.replaceChildren(document.createTextNode(adapter.rows.get(id)?.title||''));_renderTable(_sessionsData);return;}if(e.key!=='Enter'||input.disabled)return;e.preventDefault();input.disabled=true;try{await adapter.mutate(id,'patch',{title:input.value});label.replaceChildren(document.createTextNode(input.value));await _loadAndRender('mutation');}catch(error){_toast(error.message);input.disabled=false;input.focus();}});
    _listen(input,'click',e=>e.stopPropagation());
  };
  const onSessionsChanged=fn=>_listen(window,'v3:sessions-changed',fn);
  const onActiveSessionChanged=fn=>_listen(document,'v3:session-open',()=>fn({detail:{sessionId:options.getSessionId()}}));

// ── Helpers ────────────────────────────────────────────────────────

function _qs(id) { return document.getElementById(id); }

function _renderAccessDeniedState() {
  const section = _qs('sessions-section');
  if (section) {
    section.classList.remove('agents-phantom');
    section.dataset.accessBlocked = 'denied';
  }
  const tbody = _qs('sessions-table-body');
  if (tbody) tbody.innerHTML = '';
  const loading = _qs('sessions-loading');
  if (loading) loading.style.display = 'none';
  const spinner = _qs('sessions-loading-spinner');
  if (spinner) spinner.style.display = 'none';
  const empty = _qs('sessions-empty');
  if (empty) {
    const text = empty.querySelector('.sessions-empty-text');
    const hint = empty.querySelector('.sessions-empty-hint');
    if (text) text.textContent = 'Session history is unavailable';
    if (hint) hint.textContent = 'Refresh the page or sign in again to view your sessions';
    empty.style.display = 'flex';
  }
}

// A failed catalog request is not evidence of an empty agent. Keep this distinct
// from the successful-empty state in _renderTable so a weak connection never
// tells someone that their agent has no sessions.
function _renderConnectionFaultState() {
  const tbody = _qs('sessions-table-body');
  if (tbody) tbody.innerHTML = '';
  const loading = _qs('sessions-loading');
  if (loading) loading.style.display = 'none';
  const empty = _qs('sessions-empty');
  if (empty) {
    const text = empty.querySelector('.sessions-empty-text');
    const hint = empty.querySelector('.sessions-empty-hint');
    if (text) text.textContent = 'Couldn’t load sessions';
    if (hint) hint.textContent = 'Check your connection — we’ll keep retrying automatically';
    empty.style.display = 'flex';
  }
  _setLoadStatus('Connection issue — retrying…', false);
}

/**
 * Render an agent icon from inline fields (Lucide name, engine, emoji).
 * Matches _agentIconHtml in session-agent.js.
 */
function _agentIconHtml(iconName, engine, size) {
  const n = parseFloat(size) || 14;
  const unit = String(size).replace(/[\d.]/g, '') || 'px';
  const big = `${n * 1.5}${unit}`;
  if (engine === 'claude_code' && (!iconName || iconName === 'sparkles')) {
    return claudeMark({ size: big });
  }
  if (engine === 'codex' && (!iconName || iconName === 'code-2')) {
    return codexMark({ size: big });
  }
  if (!iconName) return icon('bot', { size: big });
  if (ICON_PICKER_ICONS.includes(iconName)) return icon(iconName, { size: big });
  return `<span style="font-size:${big};line-height:1;display:inline-flex;align-items:center;justify-content:center">${iconName.replace(/</g, '&lt;')}</span>`;
}

function _fmtDuration(ms) {
  if (ms == null || ms === 0) return '—';
  const secs = Math.floor(ms / 1000);
  if (secs < 60) return secs + 's';
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  if (m < 60) return m + 'm ' + s + 's';
  const h = Math.floor(m / 60);
  const mr = m % 60;
  return h + 'h ' + mr + 'm';
}

function _fmtCost(cost) {
  if (cost == null) return '—';
  if (cost < 0.001) return '$' + cost.toFixed(6);
  return '$' + cost.toFixed(4);
}

function _fmtTokens(n) {
  if (n == null) return '—';
  if (n < 1000) return String(n);
  return (n / 1000).toFixed(1) + 'K';
}

/** Compact byte size for the footer storage meter (1024-based, 1 decimal). */
function _fmtBytes(n) {
  const v = Number(n);
  if (!isFinite(v) || v < 0) return '—';
  if (v < 1024) return v + ' B';
  const units = ['KB', 'MB', 'GB', 'TB'];
  let val = v / 1024;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) { val /= 1024; i++; }
  return (val >= 100 ? Math.round(val) : val.toFixed(1)) + ' ' + units[i];
}

function _statusBadge(status) {
  if (!status) return '<span class="sess-status unknown">Unknown</span>';
  const cls = status.replace(/\s+/g, '_');
  return `<span class="sess-status ${_esc(cls)}">${_esc(status)}</span>`;
}

// One 1s pass: refresh every visible row time (row.js formats since/run clocks).
function _tickRelativeTimes() {
  const table = document.getElementById('sessions-table');
  if (table) tickTimes(table);
}

// Small icon badge marking sessions that drove the live web browser
// (has_browser), derived server-side from the tool_executions log. Renders an
// em-dash when it does not apply. The badge is clickable: a click switches the
// chat to that session and opens the Browser tab. (Handled by the delegated
// tbody click in _wireDom.)
function _linkBadges(s) {
  const sid = _esc(s.session_id);
  const aid = _esc(s.agent_id || '');
  let html = '';
  if (s.has_browser) {
    html += `<span class="sess-link-badge browser" role="button" tabindex="0"
      data-link-kind="browser" data-session-id="${sid}" data-agent-id="${aid}"
      title="Open this session in the browser page">
      <i data-lucide="globe" style="width:12px;height:12px;"></i></span>`;
  }
  return html || '<span class="sess-link-none">—</span>';
}

// Which device ran this session (stamped at creation; see app/devices/). Shown
// as a compact badge beside the agent so a multi-device fleet is legible at a
// glance. Rendered only when the session carries a device label.
function _deviceBadge(s) {
  if (!s.device_label) return '';
  return `<span class="sess-device-badge" title="Ran on device: ${_esc(s.device_label)}">
    <i data-lucide="monitor" style="width:11px;height:11px;"></i>${_esc(s.device_label)}</span>`;
}

// ── State & wiring guard ───────────────────────────────────────────

let _initialized = false;
let _sessionsData = [];
let _sessionsDataViewId = '';
let _sessionsDataAgentId = null; // which agent the _sessionsData buffer belongs to (null = account-wide / Sessions)
let _agentFilterId = null; // null = the Sessions catalog
let _nativeCodexContext = null; // agent metadata when its card owns the native Codex catalog
let _sourceAccessDenied = false;
let _tickTimer = null;   // 1s interval that re-renders the live time-ago labels
let _onKsChanged = null; // kill-switch-changed listener while the tab is active
let _agentContextName = 'Sessions';
let _viewId = 'sessions';  // 'sessions' | 'archived' | 'both' (chip switcher)
let _selectionPanelMode = 'selected';
// Successful archiving removes active rows from the current projection. Keep this
// short-lived action context so Unarchive/Delete stays available even when
// those archived rows no longer have DOM checkboxes in the active-only view.
let _postArchiveSessionIds = [];
let _activeConfig = null;
let _searchQuery = '';
let _searchMode = 'content';  // 'title' | 'content' — persisted in IDB-backed UI state
// FLAG chip in the footer (beside the search field): when on, the table keeps
// only rows carrying a status flag, so idle sessions drop out. Shares the
// row-chip predicate `rowFlag` (row.js), so filter and chips always agree;
// the fallback `unflagged` does not count.
let _flagFilterOn = false;
// Section mode (shared with the shelf and the header bar, session/sections.js) groups rows under
// six status headers and always lists active and archived sessions together.
const _isSectionMode = () => readMode() === 'section';
const _effectiveViewId = () => (_isSectionMode() ? 'both' : _viewId);
let _renderedMode = '';
let _sectionPx = 0;            // measured height of one section header row
const _contextCollapsed = new Set(); // context parents the person collapsed in this search
// Sections the person collapsed while a search or FLAG filter is active; the saved open state is untouched.
const _filterCollapsed = new Set();
let _filterCollapsedKey = null;
let _lastTheadConfigId = null; // only rebuild thead when config/view actually changes
let _contextLoadToken = 0;   // supersedes a queued context load on a newer click
let _ctxSeq = 0;             // supersedes a paint deferred by a transient null context
let _loadStatusTimer = null;
let _activityChart = null;     // Sessions activity chart instance (mounted above the table)
let _activityChartScope = '';  // scope key the chart is currently showing

function _cacheKey(viewId, agentId, nativeContext) {
  if (nativeContext && agentId) {
    return `sessions:codex:${app.currentUserId || 'anonymous'}:${agentId}`;
  }
  return agentId ? null : `sessions:${viewId}`;
}

function _setLoadStatus(text = '', spinning = false, clearAfter = 0) {
  if (_loadStatusTimer) clearTimeout(_loadStatusTimer);
  _loadStatusTimer = null;
  const spinner = _qs('sessions-loading-spinner');
  const status = _qs('sessions-loading-status');
  if (spinner) spinner.style.display = spinning ? 'inline-block' : 'none';
  if (status) {
    status.textContent = text;
    status.classList.toggle('active', !!text);
  }
  if (clearAfter && text) {
    _loadStatusTimer = setTimeout(() => _setLoadStatus(), clearAfter);
  }
}

function _markSessionsPaint(source) {
  const section = _qs('sessions-section');
  if (!section || typeof performance === 'undefined') return;
  const at = performance.now().toFixed(1);
  section.dataset.lastPaintAt = at;
  section.dataset.lastPaintSource = source;
  if (!section.dataset.firstPaintAt) {
    section.dataset.firstPaintAt = at;
    section.dataset.firstPaintSource = source;
  }
}

// ── Canonical account-wide session snapshot ─────────────────────────
// SESSIONS-SHARED-SNAPSHOT: the common Sessions page keeps one account-wide
// snapshot, refreshed by the background pass and explicit session mutations.
// Individual agent configuration pages do not mount this renderer.
let _sharedSnapshotViewId = '';
let _sharedSnapshotRows = null;
let _sharedSnapshotAt = 0;
const _SHARED_SNAPSHOT_TTL_MS = 30000;
// Signature of the row set last painted into tbody. A background refresh that
// returns the same signature leaves the resolved table completely untouched.
let _lastRenderedSignature = '';

function _rowsSignature(rows) { return JSON.stringify(rows); /* reference signature retained below */
  if (!Array.isArray(rows) || !rows.length) return '';
  let out = '';
  for (const r of rows) {
    if (!r) continue;
    out += (r.session_id || r.id || '') + '\u0001'
      + (r.run_status || '') + '\u0001'
      + (r.message_count == null ? '' : r.message_count) + '\u0001'
      + (r.total_cost == null ? '' : r.total_cost) + '\u0001'
      + (r.title || '') + '\u0002';
  }
  return out;
}

function _writeSharedSnapshot(viewId, rows) {
  if (!viewId || !Array.isArray(rows)) return;
  _sharedSnapshotViewId = viewId;
  _sharedSnapshotRows = rows;
  _sharedSnapshotAt = Date.now();
}

function _readSharedSnapshot(viewId) {
  if (_sharedSnapshotViewId !== viewId || !Array.isArray(_sharedSnapshotRows)) return null;
  return _sharedSnapshotRows;
}

function _sharedSnapshotIsStale(viewId) {
  if (_sharedSnapshotViewId !== viewId || !Array.isArray(_sharedSnapshotRows)) return true;
  return (Date.now() - _sharedSnapshotAt) > _SHARED_SNAPSHOT_TTL_MS;
}

// The account-wide Sessions catalog. The shared _sessionsData buffer can be
// narrowed to the last-loaded context, so the authoritative account-wide set
// lives in (in order) the in-memory snapshot, the buffer when it already holds
// Sessions rows, or the sessions:{view} IDB cache. Read-only — never narrows.
function _accountWideRows() {
  const snapshot = _readSharedSnapshot(_viewId);
  if (snapshot && snapshot.length) return snapshot;
  if (_sessionsDataAgentId === null && _sessionsDataViewId === _viewId) {
    if (Array.isArray(_sessionsData)) return _sessionsData;
  }
  const cached = readAgentCache('sessions:' + _viewId);
  return Array.isArray(cached) ? cached : null;
}

// The agent context to scope rendering to. Set when the shared table is shown
// for an agent card: prefer the module _agentFilterId, but fall back to the
// section's own context stamps so the table is ALWAYS scoped to the displayed
// agent's sessions even if the module state and DOM get out of sync.
function _activeAgentFilter() {
  if (_agentFilterId) return _agentFilterId;
  const section = _qs('sessions-section');
  if (section && section.classList.contains('sessions-agent-filtered')) {
    return section.dataset.agentId || null;
  }
  return null;
}

// Paint the clicked agent's rows from the shared account-wide snapshot on the
// next render frame — strictly AFTER the skeleton has been committed, so the
// switch reads as "skeleton, then this agent's list" without any server wait.
// Falls back silently to the skeleton (and the scoped request in _loadAndRender)
// when no shared data is available yet, e.g. a cold first load.
function _paintAgentFromSharedSnapshot(agentId) {
  let done = false;
  const paint = () => {
    if (done) return;
    done = true;
    if (_activeAgentFilter() !== agentId) return;   // user moved on — never repaint
    if (_nativeCodexContext) return;                // separate dataset
    if (!_activeConfig) return;                     // no columns yet — keep skeleton
    const shared = _accountWideRows();
    if (!Array.isArray(shared)) return;             // cold start — let the loader resolve
    _sessionsData = shared;
    _sessionsDataViewId = _viewId;
    _sessionsDataAgentId = null;                    // the buffer holds the account-wide set
    _renderTable(shared);
    _markSessionsPaint('shared-snapshot');
  };
  // The skeleton is already committed synchronously by the caller, so this only
  // has to swap in the agent's ALREADY-AVAILABLE rows. A double rAF lets the
  // skeleton land on screen for one frame first; the timeout is the fallback for
  // a throttled or background tab, where rAF may never fire at all — without it
  // the switch would stall on the network whenever the tab is not animating.
  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(() => requestAnimationFrame(paint));
  }
  setTimeout(paint, 60);
}

// Sessions stays account-wide; configuration selection never filters its catalog.
function setSessionsAgentContext() { _agentFilterId=null;_nativeCodexContext=null;_agentContextName='Sessions'; }

// Cross-catalog search cache: while a query is active we lazily fetch the OTHER
// catalog (sessions ↔ archived) so results surface from both views at once.
// Rows carry `_origin` ('active' | 'archived') and `_cross` (true = from the other
// catalog — rendered dimmed with an origin badge, excluded from selection).
let _searchExtra = null;
let _searchExtraPending = null;
// ── Advanced search state (message content) ─────────────────────────
// Message search is a client-side scan: for sessions in the current + other
// catalog we lazily fetch their newest messages (light=1) once per session
// and cache role+content for USER and ASSISTANT rows only — tool calls and
// system messages are excluded by design. Matches render as a badge + snippet.
const _MSG_MIN_QUERY_LEN = 1;   // below this, search is title/agent only
const _MSG_SCAN_MAX = 300;      // most-recently-active sessions scanned
const _MSG_FETCH_LIMIT = 300;   // newest messages fetched per session
const _msgIndex = new Map();    // sessionId -> [{role, content}] (user|assistant)
let _msgScanBusy = null;        // query currently being scanned (latest wins)
// Restore view state from the tenant-scoped IDB cache (with legacy mirror).
let _stored = {};
try {
  const saved = kvRead('agents:sessions-view-state', 'data_viewer_view');
  _stored = typeof saved === 'string' ? JSON.parse(saved || '{}') : (saved || {});
  if (_stored.viewId) _viewId = _stored.viewId;
} catch (_) {}
// The old dropdown also offered an Automations view — that is its own main-panel
// tab now, so migrate any stored value back into the sessions scope.
if (!['sessions', 'archived', 'both'].includes(_viewId)) _viewId = 'sessions';
_searchMode = _stored.searchMode || 'content';
// Which parent rows are currently expanded in the tree. Persists across the
// 30s auto-refresh so an open group stays open. Mirrors the chat session list's
// _expandedGroups (legacy chat/js/session-list.js).
const _expandedGroups = new Set();
// The table draws only the rows near the scroll point (a long account has hundreds): every
// row of the current filter, sort and expanded groups is kept here in display order as
// {sid, origin, selectable, row, childrenOf, depth}; _drawWindow renders the visible slice
// from that data and puts it between two spacer
// rows. Selection lives in _selection (session id -> catalog origin), never in the drawn cells,
// so a bulk action and its count cover rows that are not drawn.
let _windowRows = [];
let _windowStart = 0, _windowEnd = 0, _rowPx = 0;
const WINDOW_OVERSCAN = 20;
const _selection = new Map();

// Spawned helper sessions belong beneath their orchestrator's avatar, never in
// the root list. This matches the chat session dropdown's authoritative
// `spawn-*` rule and remains correct even when an old parent was deleted.
function _isChildSpawnSession(s) { return !!s?.parent_session_id; }

// Whether a row shows its children: a remembered open group, or a context parent shown expanded
// for a child-only search match (unless the person collapsed it in this search).
function _isExpanded(s) {
  return s?._context === true ? !_contextCollapsed.has(s.session_id) : _expandedGroups.has(s.session_id);
}

// Narrow title-only viewer: set by _wireSelectionColumnToggle; re-measured by startSessions
// on every tab activation (the tab is display:none until active, so resize
// events alone can't keep the mode correct).
let _narrowUpdater = null;

// ── Sort state ─────────────────────────────────────────────────────
// Default: most recent first (last_active descending).
let _sortColumn = _stored.sortColumn || 'last_active';
let _sortAsc = _stored.sortAsc === true;

// Persist view state to the tenant-scoped IDB cache.
function _saveViewState() {
  kvWrite('agents:sessions-view-state', 'data_viewer_view', {
    viewId: _viewId,
    sortColumn: _sortColumn,
    sortAsc: _sortAsc,
    searchMode: _searchMode,
  });
}

// ── Search-mode button state ─────────────────────────────────────────
// Single toggle: "T+C" (content) ↔ "Title" (title). Title mode gets an
// accent-tinted glass-chip appearance via the .title-mode CSS class.
function _updateSearchModeBtn() {
  const btn = _qs('sessions-search-mode-btn');
  const isTitle = _searchMode === 'title';
  const label = isTitle ? 'Title' : 'T+C';
  const hint = 'Search mode: ' + (isTitle ? 'Title only' : 'Title + Content');
  if (btn) {
    btn.textContent = label;
    btn.dataset.mode = _searchMode;
    btn.title = hint;
    btn.classList.toggle('title-mode', isTitle);
  }
  // The docked footer renders its OWN copy of the mode chip (the shared Sessions
  // fragment can mount inside more than one card), so mirror the label onto every
  // [data-sessions-footer-mode] chip here — the single source of truth for the
  // mode. Without this a freshly rendered footer keeps its static "Title"
  // default while the table is actually filtering in T+C (content) mode.
  document.querySelectorAll('[data-sessions-footer-mode]').forEach((chip) => {
    chip.textContent = label;
    chip.title = hint;
  });
}

function _sessionsHeadingText() {
  const section = _qs('sessions-section');
  const agentId = section?.dataset.agentId || _agentFilterId;
  const agentName = section?.dataset.agentName || _agentContextName;
  return agentId ? `${agentName}'s Sessions` : 'All my sessions';
}

// A loading state outranks the label. While the table is showing skeleton rows
// the heading must render as a shimmer bar whichever caller writes last —
// otherwise a late "All Agent's Sessions" update lands on top of the skeletons
// (card render, container move, and view-state restore all touch the heading).
// _renderTable() clears the flag, so the real label is restored by the FIRST
// resolved render, never by an out-of-order context update.
let _headingLoadPending = false;

function _clearHeadingSkeleton(heading) {
  heading.classList.remove('sessions-heading-skeleton', 'sk-shimmer');
  heading.removeAttribute('aria-busy');
  heading.removeAttribute('aria-label');
}

function _applyHeadingSkeleton(heading) {
  heading.classList.add('sessions-heading-skeleton', 'sk-shimmer');
  heading.setAttribute('aria-busy', 'true');
  heading.setAttribute('aria-label', 'Loading sessions');
  heading.textContent = '';
}

function _updateSessionsHeading() {
  const heading = _qs('sessions-heading');
  if (!heading) return;
  if (_headingLoadPending) { _applyHeadingSkeleton(heading); return; }
  _clearHeadingSkeleton(heading);
  heading.textContent = _sessionsHeadingText();
}

// Selected-agent loads paint the TITLE as a skeleton too. The previous view's
// label ("All Agent's Sessions") must never sit above skeleton rows, and the
// selected agent's real name is only restored once its rows are ready to render.
// The heading element itself becomes the shimmer bar (see sessions.css), so no
// stale text node survives the transition.
function _setHeadingSkeleton(on) {
  _headingLoadPending = !!on;
  const heading = _qs('sessions-heading');
  if (!heading) return;
  if (on) _applyHeadingSkeleton(heading);
  else _updateSessionsHeading();
}

// ── View menu state ────────────────────────────────────────────────
function _updateViewButton() {
  document.querySelectorAll('.sessions-view-option').forEach(btn => {
    const active = btn.dataset.view === _viewId;
    btn.classList.toggle('active', active);
    btn.setAttribute('aria-checked', active ? 'true' : 'false');
  });
}

// ── Sort helper ────────────────────────────────────────────────────
// The sort-key map maps data-sort-key values to the property on the session object.
// Some columns need a type-aware comparator (numbers, strings, dates).
const _SORT_KEY_MAP = {
  agent_name:        { key: 'agent_name',        type: 'string' },
  title:             { key: 'title',             type: 'string' },
  run_status:        { key: 'run_status',        type: 'string' },
  message_count:     { key: 'message_count',     type: 'number' },
  total_input_tokens:  { key: 'total_input_tokens',  type: 'number' },
  total_output_tokens: { key: 'total_output_tokens', type: 'number' },
  total_cache_write_tokens: { key: 'total_cache_write_tokens', type: 'number' },
  total_cost:        { key: 'total_cost',        type: 'number' },
  total_duration_ms: { key: 'total_duration_ms', type: 'number' },
  last_active:       { key: 'last_active',       type: 'date' },
};

function _applySort(sessions) {
  const spec = _SORT_KEY_MAP[_sortColumn] || _SORT_KEY_MAP.last_active;
  const dir = _sortAsc ? 1 : -1;
  // Main Chat first, then pins and recent activity. Explicit column sorts keep
  // the same Main Chat/pinned priority before sorting the remaining groups.
  const defaultRecent = _sortColumn === 'last_active' && !_sortAsc;
  return sessions.slice().sort((a, b) => {
    if (defaultRecent) return compareSessionsByPinnedOrder(a, b);
    const am = a.main_chat === true && a._origin !== 'archived';
    const bm = b.main_chat === true && b._origin !== 'archived';
    if (am !== bm) return am ? -1 : 1;
    // Main Chats keep their own recent-activity order even under an explicit column sort.
    if (am && bm) return compareSessionsByPinnedOrder(a, b);
    // An explicit column sort still floats pinned sessions first — but an archived row
    // loses that pinned ordering status (the pin flag stays set so unarchive brings it
    // back): archived rows sort purely by the chosen column.
    const ap = !!(a.pinned && a._origin !== 'archived');
    const bp = !!(b.pinned && b._origin !== 'archived');
    if (ap !== bp) return ap ? -1 : 1;
    if (ap && bp) {
      const ao = Number.isFinite(a.sort_order) ? a.sort_order : Number.MAX_SAFE_INTEGER;
      const bo = Number.isFinite(b.sort_order) ? b.sort_order : Number.MAX_SAFE_INTEGER;
      if (ao !== bo) return ao - bo;
    }
    let va = a[spec.key];
    let vb = b[spec.key];
    if (spec.type === 'number') {
      va = (va == null) ? -Infinity : Number(va);
      vb = (vb == null) ? -Infinity : Number(vb);
      return (va - vb) * dir;
    }
    if (spec.type === 'date') {
      va = Date.parse(va || a.created_at || '') || 0;
      vb = Date.parse(vb || b.created_at || '') || 0;
      return (va - vb) * dir;
    }
    // string type
    va = (va || '').toLowerCase();
    vb = (vb || '').toLowerCase();
    return va.localeCompare(vb) * dir;
  });
}

function _updateSortArrows() {
  document.querySelectorAll('#sessions-table thead th.col-sortable').forEach(th => {
    const key = th.dataset.sortKey;
    th.classList.remove('sorted-asc', 'sorted-desc');
    let arrow = th.querySelector('.sort-arrow');
    const arrowHost = th.querySelector('#sessions-heading') || th;
    if (!arrow) {
      arrow = document.createElement('span');
      arrow.className = 'sort-arrow';
      arrowHost.appendChild(arrow);
    }
    if (key === _sortColumn) {
      th.classList.add(_sortAsc ? 'sorted-asc' : 'sorted-desc');
      arrow.textContent = _sortAsc ? '▲' : '▼';
    } else {
      arrow.textContent = '▽';
    }
    th.setAttribute('aria-sort', key === _sortColumn ? (_sortAsc ? 'ascending' : 'descending') : 'none');
  });
}

function _setSort(columnKey) {
  if (_sortColumn === columnKey) {
    if (!_sortAsc) {
      _sortAsc = true;     // second click: ascending
    } else {
      _sortColumn = 'last_active'; // third click: remove the explicit sort
      _sortAsc = false;            // and restore default recent activity
    }
  } else {
    _sortColumn = columnKey;
    _sortAsc = false;      // first click: descending
  }
  _saveViewState();
  _updateSortArrows();
  _renderTable(_sessionsData);
}

// ── Session activity chart ─────────────────────────────────────────
// ACTIVITY-CHART (breadcrumb): a per-session token-activity overview sits above
// the sessions table (see sessions/js/sessions-activity-chart.js). The host div
// is created here rather than in agents.html/sessions.html so BOTH copies of the
// sessions markup — the inline one in agents.html and the partial — stay in sync
// automatically. It is a child of #sessions-section, so it moves into an agent
// card with the rest of the page.

/** Return the chart host, creating it directly above the table wrap if needed. */
function _ensureActivityChartHost() {
  const wrap = _qs('sessions-table-wrap');
  if (!wrap || !wrap.parentNode) return null;
  let host = _qs('sessions-activity-chart-host');
  if (!host) {
    host = document.createElement('div');
    host.id = 'sessions-activity-chart-host';
    wrap.parentNode.insertBefore(host, wrap);
  }
  return host;
}

function _wireActivityChart() {
  const chart=_ensureActivityChartHost();if(chart){chart.className='v3-pending';chart.textContent='Activity chart · Pending V3 analytics';}
}
function _reloadActivityChart() {}

async function _fetchSource(src) { const rows = await adapter.catalog(src.endpoint); setFlagCatalog(adapter.flags()); return rows; }
async function _enrichActiveSessionMetadata(rows) { return rows; }

async function _fetchForConfig(cfg, agentFilterId) {
  if (!cfg) return [];
  const allRows = [];
  for (const src of getDataSources(cfg)) {
    const rows = await _fetchSource(src, agentFilterId);
    // Stamp which catalog each row belongs to ('active' | 'archived') so the
    // merged 'both' view can badge archived rows and keep them non-loadable.
    const origin = src.origin || (src.endpoint.includes('status=archived') ? 'archived' : 'active');
    for (const r of rows) r._origin = origin;
    allRows.push(...rows);
  }
  return _enrichActiveSessionMetadata(allRows);
}

// ── Cross-catalog search (sessions ↔ archived) ────────────────────
// The search field matches against the CURRENT catalog by default. When a
// query is active we also fetch the other catalog (lazily, once, cached) so
// results surface archived sessions while in the Sessions view and live
// sessions while in the Archived view. Only session rows cross over —
// automations stay scoped to their own view. The cache is invalidated on
// every load/refresh so it tracks unarchive/delete changes.
function _invalidateSearchExtra() { _searchExtra = null; _searchExtraPending = null; }

async function _ensureSearchExtra() {
  if (_nativeCodexContext) return [];
  // Section mode already lists active and archived sessions together.
  if (_isSectionMode()) return [];
  if (_viewId !== 'sessions' && _viewId !== 'archived') return [];
  if (_searchExtra !== null) return _searchExtra;
  if (_searchExtraPending) return _searchExtraPending;
  const otherId = _viewId === 'archived' ? 'sessions' : 'archived';
  const origin = _viewId === 'archived' ? 'active' : 'archived';
  _searchExtraPending = (async () => {
    try {
      const cfg = await loadViewerConfig(otherId);
      const src = (getDataSources(cfg) || []).find(s => s.row_type === 'session');
      const rows = src ? await _fetchSource(src) : [];
      _searchExtra = rows.map(r => ({ ...r, _origin: origin }));
    } catch (e) {
      console.warn('[Sessions] Failed to load cross-catalog search data:', e);
      _searchExtra = [];
    } finally {
      _searchExtraPending = null;
    }
    return _searchExtra;
  })();
  return _searchExtraPending;
}

// ── Advanced search — message-content matching ──────────────────────
// Toggle the little "searching messages…" spinner inside the search field.
function _setMsgScanning(on) {
  const el = _qs('sessions-msg-scanning');
  if (el) el.classList.toggle('on', !!on);
}

// Fetch ONE session's newest messages (light mode) and cache ONLY the
// user/assistant text rows — tool calls (role 'tool') and system messages
// are excluded here, at the source, so they can never match a query.
const searchMatches=new Map();
function _msgMatchInfo(sessionId) { return searchMatches.get(sessionId)||null; }

// Build a compact highlighted snippet around the first match of `q` in a
// message's text — escaped, with the hit wrapped in <mark>.
function _msgSnippetHtml(content, q) {
  const ql = q.toLowerCase();
  const low = content.toLowerCase();
  const i = low.indexOf(ql);
  if (i < 0) {
    const cut = content.slice(0, 80);
    return _esc(cut) + (content.length > 80 ? '…' : '');
  }
  const start = Math.max(0, i - 30);
  const end = Math.min(content.length, i + q.length + 70);
  let html = start > 0 ? '…' : '';
  html += _esc(content.slice(start, i));
  html += '<mark>' + _esc(content.slice(i, i + q.length)) + '</mark>';
  html += _esc(content.slice(i + q.length, end));
  if (end < content.length) html += '…';
  return html;
}

// Stamp a row with its message-match info (count + snippet) for the current
// query. Only user/assistant content was indexed, so tool & system rows never
// register here.
function _attachMsgMatches(row, q) {
  if (!q || q.length < _MSG_MIN_QUERY_LEN || row._rowType !== 'session' || !row.session_id) return;
  const info = _msgMatchInfo(row.session_id, q);
  if (info) {
    row._msgMatchCount = info.count;
  }
}

// Prune the message index to sessions that still exist (current catalog +
// cached cross catalog). Called on every load/refresh — keeps memory bounded
// and drops deleted sessions WITHOUT forcing a full re-fetch of untouched
// sessions on the 30s auto-refresh.
function _invalidateMsgIndex() { searchMatches.clear();searchGeneration++; }
async function _scanMessagesForQuery(q) {
  if(!q||_searchMode==='title'||disposed)return;
  const generation=++searchGeneration;searchMatches.clear();_setMsgScanning(true);
  const current=()=>!disposed&&generation===searchGeneration&&q===_searchQuery.trim()&&_searchMode!=='title';
  try{
    for(const status of ['active','archived']){
      let continuation;
      do{
        const page=await adapter.search(q,status,continuation);if(!current())return;
        for(const hit of page.results||[]){if(hit.kind!=='message')continue;const info=searchMatches.get(hit.session_id)||{count:0,snippets:[]};info.count++;if(info.snippets.length<3)info.snippets.push(hit.snippet);searchMatches.set(hit.session_id,info);}
        if(page.incomplete_due_to_size)_setLoadStatus('Some oversized records were skipped');
        _renderTable(_sessionsData);continuation=page.continuation;
      }while(continuation&&current());
    }
  }catch(error){if(current())_toast('Search failed: '+error.message);}
  finally{if(current())_setMsgScanning(false);}
}

function _buildThead(thead, cfg) {
  const hidden = getHiddenColumns(cfg, _sessionsViewWidth());
  const viewKey = _viewId + '|' + cfg.id;
  if (_lastTheadConfigId === viewKey) {
    // Same config — preserve the stateful header DOM and refresh its heading.
    _updateSessionsHeading();
    _updateResponsiveColumns();
    return;
  }
  const headerActions = _qs('sessions-header-actions');
  const staging = _qs('sessions-toolbar');
  // A view change rebuilds <thead>; keep the stateful controls staged so their
  // listeners and current search text survive without appearing in the title cell.
  if (headerActions && staging) staging.appendChild(headerActions);
  _lastTheadConfigId = viewKey;
  let html = '<tr>';
  for (const col of getColumns(cfg)) {
    const align = col.align ? 'text-align:' + col.align + ';' : '';
    const minWidth = (col.id === 'check' || col.id === 'marks') ? col.width : 48;
    const width = 'width:' + col.width + 'px;min-width:' + minWidth + 'px;';
    const sortable = col.sort_key ? ' col-sortable' : '';
    const resizable = ' col-resizable';
    const sortKey = col.sort_key ? ' data-sort-key="' + col.sort_key + '"' : '';
    const respHide = hidden.has(col.id) ? ' ' + respHideClass(_breakpointForCol(col, cfg)) : '';
    const label = (col.id === 'check' || col.id === 'marks') ? '' : col.id.charAt(0).toUpperCase() + col.id.slice(1).replace('_', ' ');
    const content = col.id === 'title'
      ? '<div class="sessions-title-heading"><span id="sessions-heading"></span></div>'
      : label;
    html += '<th class="col-' + col.id + sortable + resizable + respHide + '"' + sortKey + ' style="' + width + align + '">' + content + '</th>';
  }
  html += '</tr>';
  thead.innerHTML = html;
  // Keep stateful search and view controls in their hidden staging area. The
  // sessions footer exposes those actions; the title cell intentionally shows
  // only the context heading.
  _updateSessionsHeading();
  _updateViewButton();
  _applyColWidths(); // re-apply saved widths after rebuild
}

function _breakpointForCol(col, cfg) {
  for (const rule of getBreakpointRules(cfg)) {
    if ((rule.hide || []).includes(col.id)) return rule.max_width;
  }
  return 9999;
}

function _sessionsViewWidth() {
  const wrap = document.getElementById('sessions-table-wrap');
  return wrap && wrap.clientWidth > 0 ? wrap.clientWidth : window.innerWidth;
}

function _updateResponsiveColumns() {
  if (!_activeConfig) return;
  // Sessions can be narrowed independently of the browser by the split-panel
  // drag handle. Use the table's own visible width so column breakpoints track
  // the view the user actually sees, not window.innerWidth.
  const hidden = getHiddenColumns(_activeConfig, _sessionsViewWidth());
  const allBreakpoints = getBreakpointRules(_activeConfig).map(function(r) { return r.max_width; });
  document.querySelectorAll('#sessions-table th, #sessions-table td').forEach(function(el) {
    for (const bp of allBreakpoints) el.classList.remove(respHideClass(bp));
    for (const colId of hidden) {
      if (el.classList.contains('col-' + colId)) {
        const bp = _breakpointForCol({ id: colId }, _activeConfig);
        el.classList.add(respHideClass(bp));
      }
    }
  });
}

function _showEmptyState(q) {
  const tbody = _qs('sessions-table-body');
  const empty = _qs('sessions-empty');
  if (tbody) tbody.innerHTML = '';
  _windowRows = [];
  _pruneSelection();
  if (empty) {
    const txt = empty.querySelector('.sessions-empty-text');
    const hint = empty.querySelector('.sessions-empty-hint');
    const label = _activeConfig ? _activeConfig.label : 'items';
    const viewId = _effectiveViewId();
    if (q) {
      if (txt) txt.textContent = 'No matching rows';
      if (hint) hint.textContent = 'Try a different search term';
    } else if (_flagFilterOn) {
      if (txt) txt.textContent = 'No flagged sessions';
      if (hint) hint.textContent = 'Show all sessions to see the idle ones';
    } else {
      if (txt) txt.textContent = _nativeCodexContext ? 'No native Codex sessions' : (_activeAgentFilter() ? 'No sessions for this agent' : (viewId === 'archived' ? 'No archived sessions' : (viewId === 'both' ? 'No sessions yet' : 'No ' + label.toLowerCase() + ' yet')));
      if (hint) hint.textContent = _nativeCodexContext ? 'New Codex tasks will appear here automatically' : (_activeAgentFilter() ? 'Start a conversation with this agent to see it here' : (viewId === 'archived' ? 'Unarchive a session to reopen it' : (viewId === 'both' ? 'Active and archived sessions will appear here' : 'Nothing to show in ' + label)));
    }
    empty.style.display = 'flex';
  }
  _updateArchiveButton();
}

function _renderTable(rows) {
  if(disposed||host.querySelector('.session-row-title-label input'))return;
  const tbody = _qs('sessions-table-body');
  const empty = _qs('sessions-empty');
  const loading = _qs('sessions-loading');
  const thead = _qs('sessions-table-head');
  if (!tbody) return;
  // A passive refresh, search repaint, or metadata hydration can rebuild the
  // tbody while the user is between the first and second bulk-delete clicks.
  // The selection is kept in _selection, so the confirmation and its selection
  // panel cannot silently disappear mid-action.
  // A resolved render ends the loading state, so the heading label may be
  // written again (see _updateSessionsHeading / _headingLoadPending).
  _headingLoadPending = false;
  if (loading) loading.style.display = 'none';
  // Only rebuild thead on view change — _buildThead tracks _lastTheadConfigId
  // internally. After the call we always update responsive + sort arrows.
  if (thead && _activeConfig) {
    _buildThead(thead, _activeConfig);
    _updateSessionsHeading();
    _updateResponsiveColumns();
    _updateSortArrows();
  }
  const sectionMode = _isSectionMode();
  _renderedMode = sectionMode ? 'section' : 'list';
  const table = _qs('sessions-table');
  if (table) table.classList.toggle('archive-view', !sectionMode && !_nativeCodexContext && _viewId === 'archived');
  const q = _searchQuery.trim().toLowerCase();
  let candidates = rows;
  if (q) {
    // Cross-catalog search: merge the OTHER catalog (sessions ↔ archived)
    // into the pool so one query matches both. Rows keep an `_origin` tag
    // ('active' | 'archived'); `_cross` marks rows from the other catalog, which
    // render dimmed with an origin badge and are excluded from selection.
    const viewOrigin = _viewId === 'archived' ? 'archived' : 'active';
    const pool = [];
    const seen = new Set();
    const keyOf = (r) => (r._rowType === 'session' ? 's:' + (r.session_id || '') : 'a:' + (r.id || ''));
    for (const r of rows) {
      const k = keyOf(r);
      if (k && seen.has(k)) continue;
      if (k) seen.add(k);
      const row = Object.assign({}, r, { _origin: r._origin || viewOrigin, _cross: false });
      if (_searchMode !== 'title') _attachMsgMatches(row, q);
      pool.push(row);
    }
    // Section mode already loaded both catalogs, so there is no other catalog to merge.
    if (!sectionMode) {
      for (const r of (_searchExtra || [])) {
        if (r._origin === viewOrigin) continue;
        const k = keyOf(r);
        if (k && seen.has(k)) continue;
        if (k) seen.add(k);
        const row = Object.assign({}, r, { _cross: true });
        if (_searchMode !== 'title') _attachMsgMatches(row, q);
        pool.push(row);
      }
    }
    candidates = pool.filter(r => {
      const title = (r.title || r.label || r.name || '').toLowerCase();
      const agent = (r.agent_name || r._agentName || '').toLowerCase();
      return title.includes(q) || agent.includes(q) || (_searchMode !== 'title' && (r._msgMatchCount || 0) > 0);
    });
  }
  const filterAgentId = _activeAgentFilter();
  if (filterAgentId) {
    // A selected-agent view shows ONLY that agent's rows. The account-wide
    // snapshot backs every context, so this local filter is the whole of the
    // agent scoping — rows without that agent stamp are excluded rather than
    // leaking the account-wide list into an agent card.
    candidates = candidates.filter(r => r.agent_id === filterAgentId);
  }
  if (_flagFilterOn) {
    // FLAG chip: keep only session rows that carry a chip — the very predicate
    // the row chip renders from (`_renderRow`'s ackFlag), so an idle session
    // always leaves the list and a flagged one never does. Section mode ignores
    // dismissal, so a dismissed flag still matches there.
    candidates = candidates.filter(r => r._rowType === 'session' && !['', 'unflagged'].includes(rowFlag(r, sectionMode)));
  }
  if (!candidates || candidates.length === 0) {
    _showEmptyState(q);
    return;
  }
  if (empty) empty.style.display = 'none';
  // Remember exactly what was painted so the 30s background refresh can detect a
  // no-op and leave the resolved table (and its scroll position) untouched.
  _lastRenderedSignature = _rowsSignature(rows);
  if (sectionMode) {
    _renderSectionTable(candidates, rows, q);
    return;
  }
  // All views show session rows only (Automations is its own tab). In the
  // merged 'both' view the config fetches BOTH catalogs, so every row already
  // carries its `_origin` ('active' | 'archived') — sorting mixes them freely.
  let filtered = _applySort(candidates.filter(r => r._rowType === 'session'));
  const byId = new Map(filtered.filter(r => r._rowType === 'session' && !r._cross).map(s => [s.session_id, s]));
  const childrenOf = new Map();
  const topLevel = [];
  for (const s of filtered) {
    // Cross-catalog rows are always shown flat — they don't participate in the
    // current view's parent/child tree (and are never expandable).
    if (s._rowType !== 'session' || s._cross) { topLevel.push(s); continue; }
    const pid = s.parent_session_id;
    if (pid && byId.has(pid)) {
      if (!childrenOf.has(pid)) childrenOf.set(pid, []);
      childrenOf.get(pid).push(s);
    } else if (!_isChildSpawnSession(s)) {
      // An orphaned spawn has no live parent row to expand from. Keep it out of
      // the root projection instead of incorrectly presenting it as a main agent.
      topLevel.push(s);
    }
  }
  const list = [];
  for (const row of topLevel) _renderRow(row, { childrenOf, depth: 0, out: list });
  _windowRows = list;
  // A row the filter, search or a collapsed group no longer shows leaves the selection, as
  // when the selection lived in the drawn cells: a bulk action never acts on hidden rows.
  const pruned = _pruneSelection();
  _drawWindow(true);
  _updateSortArrows();
  // The selection panel's count and the bulk buttons follow a selection the filter narrowed.
  if (pruned) _updateArchiveButton();
}

// Section mode's table: group the filtered rows into Main Chats and the six sections before
// sorting inside each group. A child-only search or FLAG match shows its parent as a dimmed
// context row in the parent's section, auto-expanded, without touching the remembered open state.
function _renderSectionTable(candidates, rows, q) {
  const filterAgentId = _activeAgentFilter();
  const filtering = !!q || _flagFilterOn;
  const filterKey = filtering ? q + '|' + (_flagFilterOn ? 'flag' : '') : '';
  if (filterKey !== _filterCollapsedKey) {
    _filterCollapsed.clear();
    _filterCollapsedKey = filterKey;
  }
  const pool = candidates.slice();
  if (filtering) {
    const scoped = new Map();
    for (const r of rows) {
      if (r._rowType !== 'session' || r._cross) continue;
      if (filterAgentId && r.agent_id !== filterAgentId) continue;
      scoped.set(r.session_id, r);
    }
    const present = new Set(pool.map(r => r.session_id));
    for (const r of pool.slice()) {
      if (r._rowType !== 'session' || r._cross) continue;
      const pid = r.parent_session_id;
      if (!pid || present.has(pid)) continue;
      const parent = scoped.get(pid);
      if (!parent) continue;
      present.add(pid);
      pool.push(Object.assign({}, parent, { _context: true }));
    }
  }
  const byId = new Map(pool.filter(r => r._rowType === 'session').map(s => [s.session_id, s]));
  const childrenOf = new Map();
  const topLevel = [];
  for (const s of pool) {
    if (s._rowType !== 'session') continue;
    const pid = s.parent_session_id;
    if (pid && byId.has(pid) && pid !== s.session_id) {
      if (!childrenOf.has(pid)) childrenOf.set(pid, []);
      childrenOf.get(pid).push(s);
    } else if (!_isChildSpawnSession(s)) {
      topLevel.push(s);
    }
  }
  for (const [pid, kids] of childrenOf) childrenOf.set(pid, _applySort(kids));
  const mainChats = [];
  const groups = Object.fromEntries(SECTION_KEYS.map(key => [key, []]));
  for (const s of topLevel) {
    if (isMainChat(s) && !isArchived(s)) mainChats.push(s);
    else groups[sessionSection(s)].push(s);
  }
  mainChats.sort((a, b) => (b.last_active_at || 0) - (a.last_active_at || 0) || String(a.session_id).localeCompare(String(b.session_id)));
  const openSections = new Set(readOpenSections());
  const list = [];
  for (const row of mainChats) _renderRow(row, { childrenOf, depth: 0, out: list });
  for (const key of SECTION_KEYS) {
    const group = groups[key];
    if (!group.length) continue;
    const sorted = _applySort(group);
    // A search or FLAG query opens every section holding a match so the matches (and context
    // parents) show; the saved open state returns when the filter clears.
    const expanded = filtering ? !_filterCollapsed.has(key) : openSections.has(key);
    list.push({ kind: 'section', key, label: SECTION_LABELS[key], count: sorted.length, open: expanded });
    if (!expanded) continue;
    for (const row of sorted) _renderRow(row, { childrenOf, depth: 0, out: list });
  }
  if (!list.length) {
    _showEmptyState(q);
    return;
  }
  _windowRows = list;
  const pruned = _pruneSelection();
  _drawWindow(true);
  _updateSortArrows();
  if (pruned) _updateArchiveButton();
}

// One section header row in the table: a full-width group header with the section's name, its
// count of top-level rows, and the toggle for its open state.
function _sectionHeaderHTML(entry) {
  const columns = _activeConfig ? getColumns(_activeConfig).length : 1;
  const title = entry.label + ', ' + entry.count + ' session' + (entry.count === 1 ? '' : 's');
  return '<tr class="sess-section-row" data-section="' + entry.key + '">'
    + '<th colspan="' + columns + '" scope="colgroup" class="sess-section-cell" data-place="section:' + entry.key + '">'
    + '<button type="button" class="sess-section-head" data-section="' + entry.key + '" aria-expanded="' + (entry.open ? 'true' : 'false') + '" aria-label="' + _escAttr(title) + '">'
    + '<span class="sess-section-caret" aria-hidden="true">' + (entry.open ? '▾' : '▸') + '</span>'
    + '<span class="sess-section-name">' + _esc(entry.label) + '</span>'
    + '<span class="sess-section-count">' + entry.count + '</span>'
    + '</button></th></tr>';
}

// The `data-place` of the section header above a session's row; a row no longer drawn has none.
function _headingPlace(place) {
  let row = _qs('sessions-table-body')?.querySelector('tr[data-place="' + CSS.escape(place) + '"]');
  while (row && !row.dataset.section) row = row.previousElementSibling;
  return row ? 'section:' + row.dataset.section : null;
}

// Keeps every section header cell on screen, stacked under the table head or at the bottom of the
// table's scroll area.
function _layoutSectionStick() {
  const tbody = _qs('sessions-table-body');
  const thead = _qs('sessions-table-head');
  if (!tbody) return;
  const rows = [...tbody.querySelectorAll('tr[data-section]')];
  if (!rows.length) return;
  const theadH = thead ? Math.round(thead.getBoundingClientRect().height) : 0;
  layoutStickySections(rows.map((row) => row.firstElementChild), { topOffset: theadH });
}

// Drop selected ids that are no longer selectable rows of the current list; true when any went.
function _pruneSelection() {
  const selectable = new Set(_windowRows.filter(r => r.selectable).map(r => r.sid));
  let pruned = false;
  for (const sid of [..._selection.keys()]) if (!selectable.has(sid)) { _selection.delete(sid); pruned = true; }
  return pruned;
}

// The drawn rows' height in px (rows are a fixed height in sessions.css); measured once.
function _measureRowPx(tbody) {
  if (_rowPx) return _rowPx;
  const row = tbody.querySelector('tr[data-session-id]');
  const height = row ? row.getBoundingClientRect().height : 0;
  if (height > 0) _rowPx = height;
  return _rowPx || 40;
}

// Section header rows have their own height, measured apart from the fixed 40px session rows.
function _measureSectionPx(tbody) {
  if (_sectionPx) return _sectionPx;
  const row = tbody.querySelector('tr[data-section]');
  const height = row ? row.getBoundingClientRect().height : 0;
  if (height > 0) _sectionPx = height;
  return _sectionPx || 34;
}

// Draws the slice of _windowRows around the scroll point, WINDOW_OVERSCAN entries each side,
// between spacer rows that keep the scroll height. Section headers are always drawn so the
// pinned ones stay on screen, with spacers covering the skipped rows around them. The focused row
// and a row being renamed are always kept in the slice, and an open row menu holds the slice.
function _drawWindow(force) {
  const tbody = _qs('sessions-table-body');
  const wrap = _qs('sessions-table-wrap');
  if (!tbody || !wrap) return;
  // A scroll leaves an open row menu, a rename and the loading skeleton as they are.
  if (!force && (document.querySelector('.session-menu') || host.querySelector('.session-row-title-label input') || tbody.querySelector('.sessions-skeleton-row'))) return;
  const total = _windowRows.length;
  const rowPx = _measureRowPx(tbody);
  const sectionPx = _measureSectionPx(tbody);
  const heightOf = (entry) => (entry.kind === 'section' ? sectionPx : rowPx);
  const prefix = new Array(total + 1);
  prefix[0] = 0;
  for (let i = 0; i < total; i++) prefix[i + 1] = prefix[i] + heightOf(_windowRows[i]);
  const totalHeight = prefix[total];
  const visible = Math.ceil((wrap.clientHeight || window.innerHeight) / rowPx);
  // The body's top inside the scroll content (below the sticky header), whatever is positioned.
  const bodyTop = tbody.getBoundingClientRect().top - wrap.getBoundingClientRect().top + wrap.scrollTop;
  const at = Math.max(0, wrap.scrollTop - bodyTop);
  let lo = 0, hi = total - 1, first = total;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (prefix[mid + 1] > at) { first = mid; hi = mid - 1; } else lo = mid + 1;
  }
  if (first >= total) first = Math.max(0, total - 1);
  let start = Math.max(0, first - WINDOW_OVERSCAN);
  let end = Math.min(total, first + visible + WINDOW_OVERSCAN);
  for (const pinned of [document.activeElement?.closest?.('#sessions-table-body tr[data-session-id]'), host.querySelector('.session-row-title-label input')?.closest('tr')]) {
    const at = pinned ? _windowRows.findIndex(r => r.kind !== 'section' && r.sid === pinned.dataset.sessionId) : -1;
    if (at >= 0) { start = Math.min(start, at); end = Math.max(end, at + 1); }
  }
  if (!force && start === _windowStart && end === _windowEnd) return;
  _windowStart = start; _windowEnd = end;
  const columns = _activeConfig ? getColumns(_activeConfig).length : 1;
  const sectioned = _windowRows.some(entry => entry.kind === 'section');
  const spacer = (height, where) => height > 0
    ? '<tr class="sessions-spacer" data-spacer="' + (sectioned ? where : where === 'end' ? 'bottom' : 'top') + '" aria-hidden="true"><td colspan="' + columns + '" style="height:' + height + 'px;padding:0;border:0"></td></tr>'
    : '';
  const html = [];
  let cursor = 0;
  for (let i = 0; i < total; i++) {
    const entry = _windowRows[i];
    const inSlice = i >= start && i < end;
    if (!inSlice && entry.kind !== 'section') continue;
    if (prefix[i] > cursor) html.push(spacer(prefix[i] - cursor, 'before-' + i));
    html.push(entry.kind === 'section' ? _sectionHeaderHTML(entry) : _renderRow(entry.row, { childrenOf: entry.childrenOf, depth: entry.depth, own: true }));
    cursor = prefix[i + 1];
  }
  if (totalHeight > cursor) html.push(spacer(totalHeight - cursor, 'end'));
  const fresh = _patchRows(tbody, html.join(''));
  fresh.forEach(row => { if (row.dataset.sessionId) row.tabIndex = 0; });
  // Screen readers still learn the whole table's size and each drawn row's place in it.
  _qs('sessions-table')?.setAttribute('aria-rowcount', String(total + 1));
  const indexOf = new Map();
  _windowRows.forEach((entry, index) => { if (entry.kind !== 'section') indexOf.set(entry.sid, index); });
  [...tbody.querySelectorAll('tr[data-session-id]')].forEach((row) => {
    const index = indexOf.get(row.dataset.sessionId);
    if (index !== undefined) row.setAttribute('aria-rowindex', String(index + 2));
  });
  _paintSelection();
  _syncActiveSessionRow();
  if (window.lucide && typeof window.lucide.createIcons === 'function' && fresh.length) window.lucide.createIcons({ nodes: fresh });
  _updateResponsiveColumns();
  _layoutSectionStick();
}

// Mirrors _selection onto the drawn check cells and rows.
function _paintSelection() {
  host.querySelectorAll('.sessions-check-cell').forEach(cell => {
    const on = _selection.has(cell.dataset.sessionId);
    cell.classList.toggle('checked', on);
    cell.setAttribute('aria-checked', String(on));
    cell.closest('tr')?.classList.toggle('selected', on);
  });
}

// Replace only the table rows whose markup changed, keyed by session, section header or spacer;
// unchanged rows keep their nodes, so scrolling, focus and an open rename survive a refresh.
// Returns new rows.
function _patchRows(tbody, html) {
  const template = document.createElement('template');
  template.innerHTML = html;
  const next = [...template.content.children];
  // Rows key by session, section headers by their section, and the window's spacer rows by their
  // edge and keep their node, taking only the new height, so a re-slice does not replace them.
  const keyOf = row => row.dataset.sessionId ? 's:' + row.dataset.sessionId
    : row.dataset.section ? 'section:' + row.dataset.section
      : row.dataset.spacer ? 'spacer:' + row.dataset.spacer : '';
  const existing = new Map([...tbody.children].filter(keyOf).map(row => [keyOf(row), row]));
  const fresh = [];
  const nodes = next.map(row => {
    const source = row.outerHTML, old = existing.get(keyOf(row));
    if (old && row.dataset.spacer) {
      old.firstElementChild.style.height = row.firstElementChild.style.height;
      old.firstElementChild.colSpan = row.firstElementChild.colSpan;
      return old;
    }
    // A section header keeps its node (and the focused toggle) while its open state is updated in place.
    if (old && row.dataset.section) {
      const a = old.querySelector('.sess-section-head'), b = row.querySelector('.sess-section-head');
      if (a && b) {
        a.setAttribute('aria-expanded', b.getAttribute('aria-expanded'));
        a.setAttribute('aria-label', b.getAttribute('aria-label'));
        const caret = a.querySelector('.sess-section-caret'), nextCaret = b.querySelector('.sess-section-caret');
        if (caret && nextCaret) caret.textContent = nextCaret.textContent;
        const count = a.querySelector('.sess-section-count'), nextCount = b.querySelector('.sess-section-count');
        if (count && nextCount) count.textContent = nextCount.textContent;
      }
      old._source = source;
      return old;
    }
    // The focused row and a row being renamed keep their node, so neither focus nor the input is lost.
    if (old && (old._source === source || old.contains(document.activeElement) || old.querySelector('.session-row-title-label input'))) return old;
    row._source = source; fresh.push(row);
    return row;
  });
  // Reconcile in place: a kept node never leaves the body (removing it even for a moment would
  // blur a focused row); new and moved nodes go in around it, and the rest are removed.
  // Rows leaving go first, so the kept ones are already in order and none has to move.
  const keep = new Set(nodes);
  for (const child of [...tbody.children]) if (!keep.has(child)) child.remove();
  let ref = tbody.firstChild;
  for (const node of nodes) {
    if (node === ref) { ref = ref.nextSibling; continue; }
    tbody.insertBefore(node, ref);
  }
  while (ref) { const next = ref.nextSibling; ref.remove(); ref = next; }
  return fresh;
}

// Build one table row. `childrenOf` (the tree map) drives recursive rendering
// for parents — each parent with children that are expanded renders its child
// rows inline beneath itself. `depth` tracks the nesting level (0 = top-level,
// 1 = child, 2 = grandchild) for visual indentation.
function _renderRow(row, ctx) {
  if (!ctx) ctx = {};
  var childrenOf = ctx.childrenOf || null;
  var depth = ctx.depth || 0;
  if (!_activeConfig) return '';
  if (ctx.out) {
    // Collect only: the window renders each row's own html when it draws it (ctx.own), from
    // the current data, so a row scrolled out and back never shows an older render.
    // `selectable` is the rule _renderCheckCell draws a check cell by.
    var collected = row._rowType === 'session';
    ctx.out.push({ kind: 'row', sid: collected ? row.session_id : '', origin: row._origin || (_viewId === 'archived' ? 'archived' : 'active'),
      selectable: collected && !(row._cross || row._nativeCodexCatalog || row.main_chat === true || row.can_delete === false),
      row: row, childrenOf: childrenOf, depth: depth });
    if (collected && childrenOf && _isExpanded(row)) {
      for (var c = 0, kids = childrenOf.get(row.session_id) || []; c < kids.length; c++) _renderRow(kids[c], { childrenOf: childrenOf, depth: depth + 1, out: ctx.out });
    }
    return '';
  }
  var columns = getColumns(_activeConfig);
  var isSession = row._rowType === 'session';
  var isAuto = row._rowType === 'automation';
  var cells = '';
  for (var i = 0; i < columns.length; i++) {
    var col = columns[i];
    if (col.for && !col.for.includes(row._rowType)) {
      cells += '<td class="col-' + col.id + '"><span style="color:var(--fg-4)">—</span></td>';
      continue;
    }
    cells += _renderCell(row, col, { childrenOf: childrenOf, depth: depth, isSession: isSession, isAuto: isAuto });
  }
  var sid = isSession ? _esc(row.session_id) : '';
  var rowId = isSession ? sid : (row.id || '');
  var rowCls = isSession ? _sessionRowClass(row, childrenOf, depth) : '';
  // data-origin stamps which catalog a row lives in ('active' | 'archived') so the
  // click handler can refuse to load archived rows even when a cross-catalog
  // search surfaced them in the Sessions view. Cross rows get a dimmed class.
  var origin = row._origin || (_viewId === 'archived' ? 'archived' : 'active');
  var cls = (rowCls || '') + (row._cross ? ' sess-cross-row' : '') + (row._context ? ' sess-context-row' : '');
  var html = '<tr data-session-id="' + sid + '"' + (sid ? ' data-place="' + sid + '"' : '') + ' data-id="' + _esc(rowId) + '" data-agent-id="' + _esc(row.agent_id || row._agentId || '') + '" data-row-type="' + row._rowType + '" data-origin="' + _esc(origin) + '"' + (cls ? ' class="' + cls.trim() + '"' : '') + '>' + cells + '</tr>';
  if (ctx.own) return html;
  // An expanded family renders its members immediately below the parent. The
  // tree map is built in _renderTable; without this recursion the toggle state
  // changed but no child rows ever reached the DOM.
  if (isSession && childrenOf && _isExpanded(row)) {
    var children = childrenOf.get(row.session_id) || [];
    for (var j = 0; j < children.length; j++) {
      html += _renderRow(children[j], { childrenOf: childrenOf, depth: depth + 1 });
    }
  }
  return html;
}

function _sessionRowClass(s, childrenOf, depth) {
  var kids = childrenOf ? (childrenOf.get(s.session_id) || []) : [];
  var childCount = kids.length;
  var activeChat = s.session_id === app.currentSessionId ? ' active-chat' : '';
  if (depth > 0) {
    return 'sessions-child-row' + (childCount > 0 ? ' group-parent' + (_isExpanded(s) ? ' expanded' : '') : '') + activeChat;
  }
  return (childCount > 0 ? 'group-parent' + (_isExpanded(s) ? ' expanded' : '') : '') + activeChat;
}

function _renderCell(row, col, ctx) {
  const childrenOf = ctx.childrenOf;
  const depth = ctx.depth;
  const isSession = ctx.isSession;
  const isAuto = ctx.isAuto;
  switch (col.id) {
    case 'marks': return '<td class="col-marks">' + (isSession ? markButtonsHTML(row) : '') + '</td>';
    case 'check': return _renderCheckCell(row, isSession);
    case 'agent': return _renderAgentCell(row, isSession, isAuto);
    case 'title': case 'name': return _renderTitleCell(row, col.id, depth, isSession, isAuto, childrenOf);
    case 'status': return _renderStatusCell(row, isSession, isAuto);
    case 'type': return _renderTypeCell(row, isAuto);
    case 'trigger': return _renderTriggerCell(row, isAuto);
    case 'output': return _renderOutputCell(row, isAuto);
    case 'links': return '<td class="col-links v3-pending" title="Session links · Pending V3">Pending</td>';
    case 'msgs': return '<td class="col-msgs" style="text-align:right;">' + (row.message_count ?? '—') + '</td>';
    case 'tokens_in': return '<td class="col-tokens_in" title="'+_esc(row.usage_note)+'" style="text-align:right;">' + ((row.usage?.unreported_calls||0)>0&&row.total_input_tokens!=null?'≥':'') + _fmtTokens(row.total_input_tokens) + '</td>';
    case 'cache_writes': return '<td class="col-cache_writes" title="Tokens written to the provider prompt cache" style="text-align:right;">' + _fmtTokens(row.total_cache_write_tokens) + '</td>';
    case 'tokens_out': return '<td class="col-tokens_out" title="'+_esc(row.usage_note)+'" style="text-align:right;">' + ((row.usage?.unreported_calls||0)>0&&row.total_output_tokens!=null?'≥':'') + _fmtTokens(row.total_output_tokens) + '</td>';
    case 'cost': return '<td class="col-cost" title="Unknown unless all recorded calls report cost; historical usage may be absent" style="text-align:right;">' + _fmtCost(row.total_cost) + '</td>';
    case 'duration': return '<td class="col-duration v3-pending" title="Duration · Pending V3">Pending</td>';
    case 'last': return '<td class="col-last">' + _fmtTime(row.last_run_at || row.last_event_at || row.heartbeat_at || row.last_triggered_at) + '</td>';
    case 'next': return '<td class="col-next">' + _fmtTime(row.next_run_at) + '</td>';
    case 'count': return '<td class="col-count" style="text-align:right;">' + (row.run_count || row.fire_count || '—') + '</td>';
    case 'device': return _renderDeviceCell(row, isAuto);
    case 'enabled': return _renderEnabledCell(row, isAuto);
    case 'updated': return '<td class="col-updated" style="text-align:right;">' + _fmtTime(row.last_active) + '</td>';
    default: return '<td class="col-' + col.id + '">—</td>';
  }
}

function _renderCheckCell(row, isSession) {
  // Cross-catalog rows can't be selected — bulk actions (archive/unarchive/delete) must
  // stay scoped to the currently viewed catalog.
  if (row._cross || row._nativeCodexCatalog || row.main_chat===true || row.can_delete===false) return '<td class="col-check"></td>';
  const id = isSession ? row.session_id : row.id;
  return '<td class="col-check"><span class="sessions-check-cell" role="checkbox" tabindex="0" aria-label="Select session" aria-checked="false" data-session-id="' + _esc(id || '') + '"> </span></td>';
}

function _renderAgentCell(row, isSession, isAuto) {
  const iconName = isSession ? (row.agent_icon || '') : (row._agentIcon || '');
  const engine = isSession ? (row.agent_engine || '') : (row._agentEngine || '');
  const agentLabel = isSession ? (row.agent_name || row.agent_id || '—') : (row._agentName || row._agentId || '—');
  let deviceBadge = '';
  if (isSession && row.device_label) deviceBadge = '<span class="sess-device-badge" title="Ran on device: ' + _esc(row.device_label) + '"><i data-lucide="monitor" style="width:11px;height:11px;"></i>' + _esc(row.device_label) + '</span>';
  const avatar = isSession
    ? agentAvatarHtml({ name: row.agent_name || row.agent_id, avatar_color: row.agent_avatar, avatar_image: row.agent_picture }, 12)
    : _agentIconHtml(iconName, engine, '12px');
  return '<td class="col-agent"><span class="sess-agent-badge">' + avatar + _esc(agentLabel) + '</span>' + deviceBadge + '</td>';
}

function _renderTitleCell(row, colId, depth, isSession, isAuto, childrenOf) {
  const titleText = isAuto ? _esc(row.label || row.name || '—') : _esc(row.title);
  // DESIGN SYNC CONTRACT: Keep this Sessions title column visually and
  // behaviorally aligned with the chat session dropdown's title treatment.
  // Reuse its title-label primitive so ellipsis truncation, compact title-to-
  // recency spacing, icon alignment, and typography stay identical across both
  // session surfaces. Change these details in tandem with session-dropdown/list.js.
  const rowClasses = 'session-row sess-title-row';
  // Sessions mirror the chat dropdown row: title and flag above, note and time below (row.js).
  let inner = '<span class="session-row-title sess-title-text">' + (isSession ? blockHTML(row, row.title || 'New Session', { ignoreDismissed: _isSectionMode() }) : '<span class="session-row-title-label">' + titleText + '</span>') + '</span>';
  if (isSession) {
    // The avatar is the family control: parent sessions expand inline beneath
    // their title, while ordinary session avatars remain passive identity marks.
    const kids = childrenOf ? (childrenOf.get(row.session_id) || []) : [];
    const childCount = kids.length;
    const avatarClasses = 'session-row-agent-icon sess-title-agent-slot' + (row.main_chat === true ? ' session-row-agent-main' : row.pinned ? ' sess-title-agent-warning' : '');
    const avatarMark = agentAvatarHtml({ name: row.agent_name || row.agent_id, avatar_color: row.agent_avatar, avatar_image: row.agent_picture }, 18) + (isLive(row) ? liveRingHTML(18) : '');
    if (childCount > 0 && !row._cross) {
      const open = _isExpanded(row);
      inner = '<button type="button" class="' + avatarClasses + ' sess-title-agent-toggle" data-session-id="' + _esc(row.session_id) + '" title="' + (open ? 'Collapse' : 'Expand') + ' ' + childCount + ' subagent' + (childCount === 1 ? '' : 's') + '" aria-label="' + (open ? 'Collapse' : 'Expand') + ' ' + childCount + ' subagent' + (childCount === 1 ? '' : 's') + '" aria-expanded="' + (open ? 'true' : 'false') + '">' + avatarMark + '</button>' + inner;
    } else {
      inner = '<span class="' + avatarClasses + '">' + avatarMark + '</span>' + inner;
    }
  }
  if (depth > 0 && isSession) {
    const roleIcon = row.child_role === 'closer' ? 'flag' : row.child_role === 'planner' ? 'wand-2' : 'git-branch';
    // Child rows are identified by their role icon and agent avatar only; no
    // connector rail is rendered ahead of the fork icon.
    inner = '<i data-lucide="' + roleIcon + '" class="sess-child-role-icon" style="width:12px;height:12px;"></i>' + inner;
  }
  // Origin badge — which catalog a row came from. Cross-catalog search results
  // always carry one, so a match from the other view is unmistakable. In the
  // merged 'both' view archived rows get the same badge so the combined table
  // stays legible. The "archived" badge doubles as a two-click unarchive control
  // (see _onArchivedChipClick).
  if (row._cross || (row._origin === 'archived' && _viewId === 'both')) {
    if (row._origin === 'archived') {
      inner += '<span class="sess-origin-badge archived" role="button" tabindex="0" data-session-id="' + _esc(row.session_id) + '" title="Archived — click to unarchive">archived</span>';
    } else {
      inner += '<span class="sess-origin-badge" title="This session is active">Active</span>';
    }
  }
  // Advanced search: show a small round chip with the number of matching messages.
  if (row._msgMatchCount > 0) {
    inner += '<span class="sess-msg-count-chip" title="' + row._msgMatchCount + ' matching message' + (row._msgMatchCount > 1 ? 's' : '') + '">' + row._msgMatchCount + '</span>';
  }
  // Same per-row control as the chat session dropdown: the ⋯ kebab opens the
  // session-actions panel, and Archive/Delete session lives THERE (with its two-click
  // confirm) rather than as a second button on the row. The kebab remains
  // inside the title cell so the table keeps its existing column model.
  if (isSession && !row._cross) {
    const sid = _esc(row.session_id);
    inner += '<span class="sess-title-actions">' +
      '<button type="button" class="session-row-kebab" data-session-row-more="' + sid + '" title="Session actions" aria-label="Session actions"><i data-lucide="more-vertical" style="width:14px;height:14px;"></i></button>' +
      '</span>';
  }
  return '<td class="col-' + colId + '" title="' + titleText + '">' + '<div class="' + rowClasses + '">' + inner + '</div>' + '</td>';
}

function _renderStatusCell(row, isSession, isAuto) {
  if (isAuto) {
    let statusHtml = '';
    const rawStatus = row.last_status || row.status || '';
    if (row.type === 'webhook') {
      statusHtml = row.active ? '<span class="sess-status complete">Active</span>' : '<span class="sess-status error">Disabled</span>';
    } else {
      statusHtml = _statusBadge(rawStatus || '—');
    }
    if (row.last_error) statusHtml += ' <span class="auto-error" title="' + _esc(row.last_error) + '">Error</span>';
    return '<td class="col-status">' + statusHtml + '</td>';
  }
  return '<td class="col-status">' + _statusBadge(row.run_status) + '</td>';
}

function _renderTypeCell(row, isAuto) {
  if (!isAuto) return '<td class="col-type"></td>';
  const icons = { scheduled: 'clock', event: 'zap', worker: 'cpu', webhook: 'webhook' };
  const ic = icons[row.type] || 'settings';
  return '<td class="col-type"><span class="auto-type"><i data-lucide="' + ic + '" style="width:12px;height:12px;"></i>' + _esc(row.type || '') + '</span></td>';
}

function _renderTriggerCell(row, isAuto) {
  if (!isAuto) return '<td class="col-trigger"></td>';
  let trigger = '—';
  if (row.type === 'scheduled') {
    trigger = '<code class="auto-cron">' + _esc(row.trigger || '—') + '</code>';
    if (row.timezone && row.timezone !== 'UTC') trigger += ' <span class="auto-tz">' + _esc(row.timezone) + '</span>';
  } else if (row.type === 'event') {
    trigger = '<span class="auto-event-src">' + _esc(row.trigger || '—') + '</span>';
    if (row.filter && Object.keys(row.filter).length > 0) trigger += ' <span class="auto-filter-badge">filter</span>';
  } else if (row.type === 'worker') {
    trigger = '<span class="auto-worker-name">' + _esc(row.name || row.task || '—') + '</span>';
  } else if (row.type === 'webhook') {
    trigger = '<span class="auto-webhook-name">' + _esc(row.name || '—') + '</span>';
  } else if (row.type === 'clone') {
    trigger = '<span class="auto-clone-of">clone of ' + _esc(row.clone_of || '?') + '</span>';
  }
  return '<td class="col-trigger">' + trigger + '</td>';
}

function _renderOutputCell(row, isAuto) {
  if (!isAuto || !Array.isArray(row.delivery) || row.delivery.length === 0) return '<td class="col-output"><span class="auto-tz">—</span></td>';
  const outIcons = { chat: 'message-circle', channel: 'send', webhook: 'webhook', file: 'file-text', email: 'mail' };
  const inner = row.delivery.map(function(d) {
    const kind = d.kind || 'other';
    const ic = outIcons[kind] || 'arrow-right';
    return '<span class="auto-out-badge auto-out-' + kind + '" title="' + _esc(d.label || kind) + '"><i data-lucide="' + ic + '" style="width:11px;height:11px;"></i>' + _esc(d.label || kind) + '</span>';
  }).join('');
  return '<td class="col-output"><span class="auto-out-list">' + inner + '</span></td>';
}

function _renderLinksCell(row, isSession) {
  if (!isSession || row._cross) return '<td class="col-links"></td>';
  return '<td class="col-links">' + _linkBadges(row) + '</td>';
}

function _renderDeviceCell(row, isAuto) {
  if (!isAuto || row.type !== 'scheduled') return '<td class="col-device"><span class="auto-tz">—</span></td>';
  const label = row.target_device || 'This device';
  return '<td class="col-device"><span class="auto-device-chip" title="Runs on ' + _esc(label) + '"><i data-lucide="monitor" style="width:11px;height:11px;"></i><span class="auto-device-text">' + _esc(label) + '</span></span></td>';
}

function _renderEnabledCell(row, isAuto) {
  if (!isAuto) return '<td class="col-enabled"></td>';
  const enabled = row.enabled !== false;
  return '<td class="col-enabled" style="text-align:center;"><span class="auto-status ' + (enabled ? 'ok' : 'error') + '">' + (enabled ? 'On' : 'Off') + '</span></td>';
}

// Expand / collapse a parent group. Re-renders the table but preserves the
// user's current checkbox selection across the rebuild.
function _toggleGroup(sid) {
  const entry = _windowRows.find(r => r.kind !== 'section' && r.sid === sid);
  if (entry?.row?._context) {
    // A context parent's expand state is separate from the remembered open groups.
    if (_contextCollapsed.has(sid)) _contextCollapsed.delete(sid);
    else _contextCollapsed.add(sid);
  } else if (_expandedGroups.has(sid)) _expandedGroups.delete(sid);
  else _expandedGroups.add(sid);

  // The selection lives in _selection; children hidden by a collapse leave it (_pruneSelection).
  _renderTable(_sessionsData);
  _updateArchiveButton();
}

// Fill the table body with phantom "shimmer" rows that mirror the real column
// layout, so the first paint has the table's shape instead of a lone centered
// spinner. Uses the shared skeleton primitives (sk-shimmer in legacy shared/skeleton/skeleton.css).
// SESSIONS-SKELETON (breadcrumb) — the sessions table paints a DETERMINISTIC
// loading state: exactly SIX rows, every content cell one 60%-wide shimmer bar,
// so loading reads as the same shape on every load and on every agent switch.
// This deliberately DIVERGES from the ragged 6–15 row / 30–100% draw used by the
// session-dropdown menu skeleton
// (legacy chat/elements/session-dropdown/controller.js → _renderSessionMenuSkeleton)
// and from the Agents-page static phantom rows — keep the sessions table itself
// at six uniform rows and do not "re-sync" it to the dropdown ranges.
// The title heading is part of this same loading state (title skeleton).
const _SKELETON_ROW_COUNT = 6;
const _SKELETON_BAR_WIDTH = '60%';
function _renderSkeletonRows(count) {
  const tbody = _qs('sessions-table-body');
  const empty = _qs('sessions-empty');
  const loading = _qs('sessions-loading');
  if (!tbody) return;
  if (empty) empty.style.display = 'none';
  if (loading) loading.style.display = 'none';   // skeleton rows replace the spinner
  const n = (typeof count === 'number') ? count : _SKELETON_ROW_COUNT;
  // Mirror the live table's columns when the config is already loaded so the
  // phantom keeps the real column shape; fall back to the session column set.
  const cols = _activeConfig ? getColumns(_activeConfig) : null;
  const colIds = (cols && cols.length)
    ? cols.map(c => c.id)
    : ['marks', 'check', 'title', 'links', 'msgs', 'tokens_in', 'tokens_out', 'cache_writes', 'cost', 'duration'];
  const bar = '<span class="sess-sk sk-shimmer" style="width:' + _SKELETON_BAR_WIDTH + '"></span>';
  let html = '';
  for (let i = 0; i < n; i++) {
    let cells = '';
    for (const id of colIds) {
      if (id === 'check' || id === 'marks') { cells += '<td class="col-' + id + '"></td>'; continue; }
      cells += '<td class="col-' + id + '">' + bar + '</td>';
    }
    html += '<tr class="sessions-skeleton-row" aria-hidden="true">' + cells + '</tr>';
  }
  tbody.innerHTML = html;
  tbody.querySelectorAll('tr[data-session-id]').forEach(row=>row.tabIndex=0);
  // The heading belongs to the same loading state — a stale "All Agent's
  // Sessions" label must never sit above the skeleton rows.
  _setHeadingSkeleton(true);
}

// ── Footer storage meter ───────────────────────────────────────────
// SESSION-STORAGE-METER (breadcrumb): "how much session storage is used vs
// available" for the Sessions footer, which lives inside the Agents page
// (legacy main-panel/agents/agents.html). The backend reports the same SQLite
// file + live-WAL footprint that the user_database_size_limit quota enforces,
// so what a user reads here and the pressure the cleanup worker reacts to are
// the same number — see GET historical storage usage endpoint in app/api/db_viewer.py.
const _STORAGE_WARN_PERCENT = 80;   // amber from here — cleanup is getting close
const _STORAGE_FULL_PERCENT = 100;  // red from here — new runs wait for space
let _storageUsage = null;           // last payload that rendered successfully
let _storagePending = null;         // in-flight fetch, shared by every caller

async function _fetchStorageUsage() {
  const status = await options.request('/storage');
  const percent = usedPercent(status);
  const limited = percent !== null;
  return {available:true, limit_enabled:limited, used_bytes:status.used_bytes, limit_bytes:status.limit_bytes,
    remaining_bytes:limited ? Math.max(0, status.limit_bytes - status.used_bytes) : null,
    used_percent:percent, full:status.full === true};
}
const _storageMeters = new WeakSet();
function _bindStorageMeter(el) {
  if (_storageMeters.has(el)) return;
  _storageMeters.add(el);
  el.setAttribute('role', 'button');
  el.tabIndex = 0;
  const open = () => openStoragePanel({request:options.request, onChanged:() => { void _loadAndRender('mutation'); }});
  _listen(el, 'click', open);
  _listen(el, 'keydown', event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); open(); } });
}

function _storageState(data) {
  if (!data || data.available !== true) return 'unknown';
  if (!data.limit_enabled) return 'off';
  const pct = Number(data.used_percent);
  if (!isFinite(pct)) return 'ok';
  if (data.full || pct >= _STORAGE_FULL_PERCENT) return 'full';
  if (pct >= _STORAGE_WARN_PERCENT) return 'warn';
  return 'ok';
}

/** Full sentence for the meter's tooltip / accessible name. */
function _storageSummary(data) {
  if (!data || data.available !== true) {
    if(data?.reason==='pending_v3')return 'Pending V3 storage usage';
    return (data && data.reason === 'remote_backend')
      ? 'Session storage is held by the remote database, so there is no per-user file to measure'
      : 'Session storage usage is unavailable';
  }
  if (!data.limit_enabled) return `${_fmtBytes(data.used_bytes)} used · no size limit configured`;
  return `${_fmtBytes(data.used_bytes)} used of ${_fmtBytes(data.limit_bytes)} · `
    + `${_fmtBytes(data.remaining_bytes)} available · ${Number(data.used_percent) || 0}%`;
}

/** Paint every footer copy (the shared section + the page-level dock). The
    meter is bar-only, so the exact figures ride on the group's title and
    aria-label instead of a visible readout. */
function _renderStorageUsage(data) {
  const measured = !!(data && data.available === true);
  const summary = _storageSummary(data);
  document.querySelectorAll('[data-sessions-footer-storage]').forEach(el => {
    _bindStorageMeter(el);
    el.dataset.storageState = _storageState(data);
    el.dataset.label = (measured && data.limit_enabled) ? 'Storage ' + (Number(data.used_percent) || 0) + '%' : 'Storage';
    el.title = summary;
    el.setAttribute('aria-label', `Session storage: ${summary}`);
    const fill = el.querySelector('[data-storage-fill]');
    if (fill) {
      const pct = (measured && data.limit_enabled)
        ? Math.max(0, Math.min(100, Number(data.used_percent) || 0))
        : 0;
      fill.style.width = pct + '%';
    }
  });
}

function _refreshStorageUsage() {
  if (_sourceAccessDenied) { _renderStorageUsage(null); return Promise.resolve(); }
  if (_storagePending) return _storagePending;
  _storagePending = (async () => {
    try {
      const data = await _fetchStorageUsage();
      if (data) { _storageUsage = data; _renderStorageUsage(data); }
    } catch (e) {
      // A transient failure must not blank a good reading — keep the last one.
      console.warn('[Sessions] storage usage unavailable', e);
      _renderStorageUsage(_storageUsage);
    } finally {
      _storagePending = null;
    }
  })();
  return _storagePending;
}

async function _loadAndRender(reason = 'foreground') {
  if(disposed||batchBusy)return;
  const generation=++loadGeneration;
  if (_sourceAccessDenied) {
    _renderAccessDeniedState();
    return;
  }
  // SESSIONS-LOAD-INTENT (breadcrumb): only a FOREGROUND load (cold start, view
  // chip flip) may paint skeletons. The passive 30s auto-refresh ('background')
  // and session mutations ('mutation') must keep the resolved title and rows on
  // screen and repaint only when the returned data actually changed — a regular
  // update must never reset the view to a skeleton.
  const isBackground = reason === 'background';
  const isPassive = isBackground || reason === 'mutation';
  const loadSectionMode = _isSectionMode();
  const loadViewId = _effectiveViewId();
  const loadAgentFilterId = _activeAgentFilter();
  const loadNativeContext = _nativeCodexContext;
  const isNativeCtx = !!loadNativeContext;
  const tbody = _qs('sessions-table-body');
  // Phantom takeover: the static shell ships real .sessions-skeleton-row rows in
  // the partial's tbody — replace them with a fresh draw just like an empty
  // tbody would get (same classes, so no visual flash).
  const hasPhantom = !!(tbody && tbody.querySelector('tr.sessions-skeleton-row'));
  // Normal contexts keep the ACCOUNT-WIDE catalog in the buffer, so the stamp is
  // null there; only a native Codex catalog is stamped with its own agent id.
  const bufferStamp = isNativeCtx ? loadAgentFilterId : null;
  const contextMismatch = _sessionsDataAgentId !== bufferStamp;
  if (!isPassive) {
    if (hasPhantom || (tbody && tbody.children.length === 0) || contextMismatch) _renderSkeletonRows();
  }
  let loadConfig;
  try {
    loadConfig = await loadViewerConfig(loadViewId);
    if (disposed||generation!==loadGeneration||_effectiveViewId() !== loadViewId || _isSectionMode() !== loadSectionMode || _activeAgentFilter() !== loadAgentFilterId || _nativeCodexContext !== loadNativeContext) return;
    _activeConfig = loadConfig;
  } catch (e) {
    console.warn('[DataViewer] Failed to load config for', loadViewId, e);
    return;
  }
  // SESSION-STORAGE-METER: the session store is account-wide, not view- or
  // agent-scoped, so the meter refreshes on every load — cold start, view
  // switch, the passive 30s pass, and after an archive/unarchive/delete mutation.
  _refreshStorageUsage();
  // Native Codex catalogs are their own dataset. Every other context reads the
  // single account-wide session catalog and filters it locally, so a selected
  // agent never waits on (or is narrowed by) a per-agent server request.
  const fetchAgentFilter = isNativeCtx ? loadAgentFilterId : null;
  const cacheKey = _cacheKey(loadViewId, fetchAgentFilter, loadNativeContext);
  const cachedRows = cacheKey ? readAgentCache(cacheKey) : null;
  const bufferMismatch = _sessionsDataViewId !== loadViewId
    || _sessionsDataAgentId !== bufferStamp;
  // The account-wide Sessions cache supplies first paint while fresh statistics
  // load. Native catalogs remain unavailable until their V3 contracts exist.
  if (!isNativeCtx && bufferMismatch && Array.isArray(cachedRows)) {
    _sessionsData = cachedRows;
    _sessionsDataViewId = loadViewId;
    _sessionsDataAgentId = null;
    _writeSharedSnapshot(loadViewId, cachedRows);
    _renderTable(cachedRows);
    _markSessionsPaint('memory');
  }
  if (loadNativeContext) {
    _setLoadStatus(Array.isArray(cachedRows) ? 'Verifying Codex tasks…' : 'Loading Codex tasks…', true);
  }
  // The other catalog may have changed (unarchive/delete/refresh) — drop the
  // cross-catalog search cache and prune the message index so the next query
  // re-fetches what it needs (without nuking the whole cache on auto-refresh).
  _invalidateSearchExtra();
  _invalidateMsgIndex();
  let rows;
  try {
    rows = await _fetchForConfig(loadConfig, fetchAgentFilter);
    if (!loadNativeContext) rows = await enrichSessions(rows,app.currentUserId);
  } catch (error) {
    if(disposed||generation!==loadGeneration)return;
    console.warn('[Sessions] Catalog load failed', error);
    if (loadNativeContext) _setLoadStatus('Could not verify Codex tasks', false, 3000);
    else _renderConnectionFaultState();
    return;
  }
  if (disposed||generation!==loadGeneration||_effectiveViewId() !== loadViewId || _isSectionMode() !== loadSectionMode || _activeAgentFilter() !== loadAgentFilterId || _nativeCodexContext !== loadNativeContext) return;
  if (!isNativeCtx) _setLoadStatus();
  if (isNativeCtx) {
    _sessionsData = rows;
    _sessionsDataViewId = loadViewId;
    _sessionsDataAgentId = loadAgentFilterId;
  } else {
    // The account-wide catalog is the canonical SESSIONS-SHARED-SNAPSHOT for
    // every normal context — keep it intact so agent switching stays a local
    // filter instead of a fresh per-agent request.
    _writeSharedSnapshot(loadViewId, rows);
    _sessionsData = rows;
    _sessionsDataViewId = loadViewId;
    _sessionsDataAgentId = null;
  }
  // Keep a useful returning-visit snapshot well beyond the 30s live refresh.
  // It is only first paint: the authoritative request above still revalidates
  // immediately, so a 30-minute IDB horizon removes blank/skeleton waits without
  // making stale rows authoritative.
  // The cache key represents the account-wide viewer. Do not replace it with
  // a selected agent's narrower result set.
  if (cacheKey) writeAgentCache(
    cacheKey,
    rows,
    loadNativeContext ? 7 * 24 * 60 * 60 * 1000 : 30 * 60 * 1000,
  );
  // A passive refresh that returned the SAME rows leaves the resolved table
  // completely untouched: no rebuilt tbody, no skeleton, no scroll jump.
  const signature = _rowsSignature(rows);
  if (isBackground && signature && signature === _lastRenderedSignature && _renderedMode === (loadSectionMode ? 'section' : 'list')) {
    if (loadNativeContext) _setLoadStatus('Codex tasks verified', false, 1400);
    _updateViewButton();
    _updateArchiveButton();
    return;
  }
  _renderTable(rows);
  _markSessionsPaint('network');
  // The activity chart follows the same context as the rows above it. A passive
  // 30s pass leaves an unchanged scope alone (the chart guards on scope itself);
  // a foreground load or a mutation refreshes it.
  _reloadActivityChart(reason !== 'background');
  if (loadNativeContext) _setLoadStatus('Codex tasks verified', false, 1400);

  // ── Phantom-cell hydration ────────────────────────────────────────────
  // Session rows always carry agent_id; when the stats payload lacks display
  // fields (orphaned/deleted agents, cold agent plane), fill them from the
  // lean bulk endpoint and repaint in place — no full refetch, no empty
  // "—" cells that stick forever. Missing ids resolve to nothing and simply
  // keep their fallback label.
  const missingAgentIds = [...new Set(rows
    .filter(r => r._rowType === 'session' && r.agent_id && !r.agent_name)
    .map(r => r.agent_id))];
  if (missingAgentIds.length) {
    hydrateAgentDisplay(missingAgentIds, app.currentUserId).then(recs => {
      if (!recs || !recs.length) return;
      const byId = new Map(recs.map(r => [r.agent_id, r]));
      let changed = false;
      for (const r of _sessionsData) {
        if (r._rowType !== 'session') continue;
        const rec = byId.get(r.agent_id);
        if (!rec) continue;
        if (!r.agent_name) { r.agent_name = rec.name; changed = true; }
        if (!r.agent_icon) { r.agent_icon = rec.icon; changed = true; }
        if (!r.agent_engine) { r.agent_engine = rec.engine; changed = true; }
      }
      if (changed) _renderTable(_sessionsData);
    });
  }
  // If a search is active, re-pull the other catalog and re-render so
  // cross-catalog results survive refreshes and view switches.
  if (_searchQuery.trim()) {
    _ensureSearchExtra().then(() => {
      if (_searchQuery.trim()) _renderTable(_sessionsData);
    }).then(() => {
      _scanMessagesForQuery(_searchQuery.trim());
    });
  }
  _updateViewButton();
  _updateArchiveButton();
}

// ── Row click: switch to that session ──────────────────────────────

// Toggle the "opening…" state on a clicked row. Keep the session title and
// actions visible: only the existing agent-avatar slot temporarily becomes the
// spinner, then its exact icon markup is restored after loadSessionChat settles.
// The chat panel is the sole owner of app.currentSessionId. Keep this existing
// table DOM synchronized on its active-session event; do not wait for an async
// session-list reload, which can otherwise paint a stale prior row.
function _syncActiveSessionRow(sessionId = app.currentSessionId) {
  const activeId = String(sessionId || '');
  document.querySelectorAll('#sessions-table-body tr[data-session-id]').forEach(tr => {
    tr.classList.toggle('active-chat', !!activeId && tr.dataset.sessionId === activeId);
  });
}

function _setRowLoading(tr, on) {
  if (!tr) return;
  tr.classList.toggle('sessions-row-loading', on);
  const avatar = tr.querySelector('td.col-title .sess-title-agent-slot');
  if (!avatar) return;
  if (on) {
    if (!avatar.classList.contains('sess-title-agent-loading')) {
      avatar.dataset.sessAvatarMarkup = avatar.innerHTML;
      avatar.classList.add('sess-title-agent-loading');
      avatar.setAttribute('aria-busy', 'true');
      avatar.innerHTML = '<span class="sess-row-spinner" aria-label="Opening session"></span>';
    }
  } else if (avatar.classList.contains('sess-title-agent-loading')) {
    avatar.innerHTML = avatar.dataset.sessAvatarMarkup || '';
    delete avatar.dataset.sessAvatarMarkup;
    avatar.classList.remove('sess-title-agent-loading');
    avatar.removeAttribute('aria-busy');
  }
}

// Make `sessionId` the active chat session (switching agent if needed) and
// optionally jump to a main-panel tab afterwards ('browser' = Browser page). Shared by row clicks and the Links badges.
// `row` (when given) shows a per-row loading animation until the chat resolves.
async function _switchToSession(sessionId, agentId, { tab = null, title = null, row = null } = {}) {
  if (!sessionId) return;
  // Archived sessions aren't loadable — block archived rows, whether the whole
  // archived view is open or an archived row surfaced via cross-catalog search.
  // Live rows found through search while in the archived view ARE loadable.
  const origin = row && row.dataset ? row.dataset.origin : (_viewId === 'archived' ? 'archived' : 'active');
  if (origin === 'archived') return;
  app.sessionTitle = title || sessionId.slice(0, 12);

  _setRowLoading(row, true);
  try {
    await switchToSession(sessionId, { agentId });
  } finally {
    _setRowLoading(row, false);
  }
  // The table stays as it is: opening a session changes nothing in the listing, and the chat
  // keeps its own title and run state.

  // On mobile the tab-switch hides chat — reveal it so the user sees the session
  // they just clicked, mirroring how the Agents page shows chat on tap.
  if (typeof window.__getChatVisible === 'function' && !window.__getChatVisible()
      && typeof window.__applyChatVisible === 'function') {
    window.__applyChatVisible(true);
  }

  if (tab && typeof window.__setMainTab === 'function') {
    window.__setMainTab(tab);
  }
}

function _onRowClick(e) {
  const tr = e.target.closest('tr[data-session-id]');
  if (!tr || !tr.dataset.sessionId) return;
  _switchToSession(tr.dataset.sessionId, tr.dataset.agentId, {
    title: tr.querySelector('.col-title')?.textContent,
    row: tr,
  }).catch(error=>_toast(error.message));
}

// A mark button in the left column: settle/un-settle at once, un-archive at once, archive on a
// second press that confirms ("Archive?"). The row moves to its new section on the next render.
async function _onMarkClick(button) {
  const tr = button.closest('tr[data-session-id]');
  const sid = tr?.dataset.sessionId;
  const row = sid ? adapter.rows.get(sid) : null;
  if (!row) return;
  const kind = button.dataset.mark;
  const active = button.dataset.active === 'true';
  if (kind === 'archive' && !active) {
    if (!button.classList.contains('is-armed')) {
      button.classList.add('is-armed');
      button.title = 'Archive?';
      button.setAttribute('aria-label', 'Confirm archive session');
      clearTimeout(button._disarmTimer);
      button._disarmTimer = setTimeout(() => disarmMark(button), 3000);
      return;
    }
    clearTimeout(button._disarmTimer);
  }
  button.disabled = true;
  // A focused row is kept across a repaint to preserve focus; let the mark's own row redraw,
  // then put focus on the mark's replacement after the render.
  const hadFocus = document.activeElement === button;
  if (hadFocus) button.blur();
  try {
    if (kind === 'settle') {
      const next = !active;
      await adapter.mutate(sid, 'patch', { settled: next });
      for (const r of _sessionsData) if (r._rowType === 'session' && r.session_id === sid) r.settled = next;
      _renderTable(_sessionsData);
      await _loadAndRender('mutation');
    } else {
      await adapter.mutate(sid, active ? 'unarchive' : 'archive');
      _toast(active ? 'Session unarchived' : 'Session archived');
      await _loadAndRender('mutation');
    }
  } catch (error) {
    button.disabled = false;
    disarmMark(button);
    _toast(error.message || 'Session action failed');
  } finally {
    if (hadFocus && !disposed) host.querySelector(`tr[data-session-id="${sid}"] [data-mark="${kind}"]`)?.focus({ preventScroll: true });
  }
}

// The mode button shows the current list mode's icon; section mode hides the Active/Archived/All
// view choices because it always lists both catalogs.
function _syncModeControls() {
  const section = _isSectionMode();
  const toggle = _qs('sessions-mode-toggle');
  if (toggle) {
    toggle.innerHTML = svgIcon(section ? 'sections' : 'list', 16);
    const label = section ? 'Section view — switch to list view' : 'List view — switch to section view';
    toggle.title = label;
    toggle.setAttribute('aria-label', label);
    toggle.setAttribute('aria-pressed', String(section));
  }
  document.querySelectorAll('.sessions-view-option, [data-sessions-footer-view]').forEach((el) => { el.hidden = section; });
  document.querySelectorAll('.sessions-more-popover .sessions-popover-separator').forEach((el) => { el.hidden = section; });
}

// ── Selection helpers ──────────────────────────────────────────────

// Which catalog(s) the currently checked rows belong to ('active' | 'archived').
// Drives archive/unarchive/delete behaviour in the merged 'both' view, where both
// catalogs can be selected at once.
function _selectedOrigins() {
  const origins = new Set([..._selection.values()].filter(Boolean));
  // An archive can remove the selected rows from the active projection before
  // the follow-up panel is rendered. Its durable action context is archived-only.
  if (origins.size === 0 && _postArchiveSessionIds.length) origins.add('archived');
  return origins;
}

// Counts every selected session, drawn or not.
function _selectedSessionCount() {
  return _selection.size || _postArchiveSessionIds.length;
}

function _clearPostArchiveContext() {
  _postArchiveSessionIds = [];
}

// Selection / archive toolbar — mirrors the agents archive toolbar (HARMONY-SESSIONS-ARCHIVE).
function _syncFooterActions() {
  const archiveBtn = _qs('sessions-archive-btn');
  const n = _selection.size;
  const state = archiveBtn?.dataset.state || 'archive';
  const armed = state === 'warning';
  document.querySelectorAll('[data-sessions-footer-action="delete"]').forEach(btn => {
    btn.disabled = n === 0;
    btn.dataset.state = state;
    btn.classList.toggle('warning', armed);
    btn.title = n === 0 ? 'Select sessions to archive' : (archiveBtn?.title || archiveTitle());
    btn.setAttribute('aria-label', armed ? 'Confirm archiving selected sessions' : 'Archive selected sessions');
    const label = btn.querySelector('.sessions-footer-delete-label');
    if (label) label.textContent = state === 'deleting' ? 'Archiving...' : (armed ? 'Archive?' : 'Archive');
  });
}

// SESSION-GUTTER-CHECK-ALL — the footer's select-all/clear-all twin of the
// gutter toggle. Its pressed state mirrors the rows: on only when EVERY
// selectable row is checked. Painted for all three footer copies at once.
function _syncFooterCheckAll() {
  const allChecked = _allSelected();
  document.querySelectorAll('[data-sessions-footer-checkall]').forEach(btn => {
    btn.dataset.state = allChecked ? 'on' : 'off';
    btn.setAttribute('aria-pressed', allChecked ? 'true' : 'false');
    const label = allChecked ? 'Clear selection' : 'Select all sessions';
    btn.title = label;
    btn.setAttribute('aria-label', label);
  });
}

// Toggle every selectable row on/off — the one path shared by the header
// check-all and the footer SESSION-GUTTER-CHECK-ALL button. Selects all unless
// everything is already checked, so repeated clicks alternate
// checked → unchecked → checked (never a no-op on a partly-selected list).
// "All" is every selectable row the current filter, search and expanded groups show, drawn or
// not; rows the filter hides are never included, and leave the selection when it hides them.
function _selectableRows() {
  return _windowRows.filter(r => r.selectable);
}
function _allSelected() {
  const rows = _selectableRows();
  return rows.length > 0 && rows.every(r => _selection.has(r.sid));
}
function _toggleAllSelection() {
  _clearPostArchiveContext();
  const checkTo = !_allSelected();
  _selection.clear();
  if (checkTo) for (const r of _selectableRows()) _selection.set(r.sid, r.origin);
  _paintSelection();
  const checkAll = _qs('sessions-check-all');
  if (checkAll) checkAll.classList.toggle('checked', checkTo);
  _resetArchiveButton();
  _resetUndoButton();
  _updateArchiveButton();
}

function _updateArchiveButton() {
  const archiveBtn = _qs('sessions-archive-btn');
  const undo = _qs('sessions-undo-btn');
  const clear = _qs('sessions-clear-selection-btn');
  const panel = _qs('sessions-selection-panel');
  const count = _qs('sessions-selection-count');
  _updateViewButton();
  const n = _selectedSessionCount();
  const origins = _selectedOrigins();
  const archived = n > 0 && origins.size === 1 && origins.has('archived');
  const mode = archived ? 'archived' : 'selected';
  if (panel) {
    panel.hidden = n === 0;
    panel.dataset.mode = mode;
  }
  if (count) count.textContent = archived
    ? n + ' Session' + (n === 1 ? '' : 's') + ' archived'
    : n + ' session' + (n === 1 ? '' : 's') + ' selected';
  if (_selectionPanelMode !== mode) {
    _selectionPanelMode = mode;
    _resetArchiveButton();
    _resetUndoButton();
  }
  if (undo) undo.hidden = !origins.has('archived');
  if (clear) clear.hidden = false;
  if (archiveBtn) {
    archiveBtn.disabled = n === 0 || (!archived && !origins.has('active')) || batchBusy;
    if (archiveBtn.dataset.state === 'archive') {
      archiveBtn.title = archived ? 'Delete selected sessions permanently' : archiveTitle();
      archiveBtn.setAttribute('aria-label', archived ? 'Delete selected sessions' : 'Archive selected sessions');
    }
  }
  _paintSelection();
  _syncFooterActions();
  _syncFooterCheckAll();
}

function _resetUndoButton() {
  const undo = _qs('sessions-undo-btn');
  if (undo) resetDeleteBtn(undo, { size: '16px', title: 'Unarchive selected sessions', label: 'Unarchive selected sessions', iconName: 'undo-2' });
}

function _clearSelection() {
  _clearPostArchiveContext();
  _selection.clear();
  _paintSelection();
  _qs('sessions-check-all')?.classList.remove('checked');
  _resetArchiveButton();
  _resetUndoButton();
  _updateArchiveButton();
}

function _getSelectedSessionIds() {
  const ids = [..._selection.keys()];
  return ids.length ? ids : [..._postArchiveSessionIds];
}

// Selects exactly `ids` among the current list's selectable rows.
function _selectSessionIds(ids) {
  const wanted = new Set(ids || []);
  _selection.clear();
  for (const r of _selectableRows()) if (wanted.has(r.sid)) _selection.set(r.sid, r.origin);
  _paintSelection();
  _qs('sessions-check-all')?.classList.remove('checked');
  _updateArchiveButton();
}

function _toast(msg) {
  if (!msg) return;
  const toast = document.createElement('div');
  toast.textContent = msg;
  toast.style.cssText = 'position:fixed;bottom:20px;left:50%;transform:translateX(-50%);background:var(--accent);color:var(--on-accent);padding:8px 18px;border-radius:8px;font-size:13px;font-weight:600;z-index:9999;';
  document.body.appendChild(toast);
  setTimeout(() => toast.remove(), 2500);
}

// ── Per-row session actions — same panel contract as chat dropdown ─────────
// DESIGN SYNC CONTRACT: Keep this body-mounted .session-row-actions popup in
// lockstep with legacy chat/elements/session-dropdown/controller.js.  The title
// surfaces intentionally share both their action-panel design and lifecycle.
let _sessionRowActionsEl = null;

function _closeSessionRowActions() {
  _sessionRowActionsEl?.close();
  _sessionRowActionsEl = null;
}

function _sessionRowById(sid) {
  return _sessionsData.find(row => row && row._rowType === 'session' && row.session_id === sid) || null;
}


/* The session options as a popover (components/session-menu): at the pointer for a right-click or
   long press, under the kebab otherwise. The list is the old dropdown's. */
function _sessionMenuActions(sess, tableRow) {
  const sid = sess.session_id;
  const reload = () => _loadAndRender('mutation');
  const lifecycle = (action, message) => async () => {
    await adapter.mutate(sid, action);
    _toast(message);
    await reload();
  };
  return {
    pin: async () => { await togglePin(sid); await reload(); },
    rename: async () => { if (tableRow) startRename(sid, tableRow); },
    refresh: async () => { await reload(); try { populateSessionSelect(app.currentUserId); } catch (_) {} },
    flag: async (changes) => { await adapter.mutate(sid, 'patch', changes); await reload(); },
    settle: async () => { await adapter.mutate(sid, 'patch', { settled: !sess.settled }); await reload(); },
    archive: lifecycle('archive', 'Session archived'),
    unarchive: lifecycle('unarchive', 'Session unarchived'),
    delete: lifecycle('delete', 'Session deleted'),
    leave: () => leaveChat(sid),
  };
}

function _openSessionRowActions(sid, anchor, point) {
  const sess = _sessionRowById(sid);
  if (!sess || !anchor) return;
  _closeSessionRowActions();
  _sessionRowActionsEl = openSessionMenu({
    item: sess,
    anchor: point ? null : anchor,
    point,
    actions: _sessionMenuActions(sess, anchor.closest('tr')),
    onError: (error) => { console.warn('[Sessions] Row action failed', error); _toast(error.message || 'Session action failed'); },
  });
  _sessionRowActionsEl.sid = sid;
}

async function runBatch(ids,action){
  if(batchBusy||disposed)return;batchBusy=true;++loadGeneration;
  const failed=[],success=[],errors=[];
  try{for(const sid of ids){if(disposed)break;try{await adapter.mutate(sid,action);success.push(sid);}catch(error){failed.push(sid);errors.push(error.message);}}}
  finally{batchBusy=false;}
  if(disposed)return;
  _postArchiveSessionIds=action==='archive'?success:[];
  await _loadAndRender('mutation');
  _selectSessionIds(failed);_resetArchiveButton();_resetUndoButton();_updateArchiveButton();
  _toast(`${{archive:'Archived',unarchive:'Unarchived',delete:'Deleted'}[action]} ${success.length} of ${ids.length} sessions`+(failed.length?`; ${failed.length} failed: ${[...new Set(errors)].join('; ')}`:''));
}
const _lifecycleTarget=sid=>adapter.rows.get(sid)?.main_chat!==true&&adapter.rows.get(sid)?.can_delete!==false;
async function _archiveSelectedSessions(){
  await runBatch(_getSelectedSessionIds().filter(sid=>adapter.rows.get(sid)?._origin==='active'&&_lifecycleTarget(sid)),'archive');
}
// Permanent and irreversible: only archived rows are sent; the server refuses any other.
async function _deleteSelectedSessions(){
  await runBatch(_getSelectedSessionIds().filter(sid=>adapter.rows.get(sid)?._origin==='archived'&&_lifecycleTarget(sid)),'delete');
}
async function _unarchiveOne(sid){try{await adapter.mutate(sid,'unarchive');return true;}catch(error){_toast(error.message);return false;}}
async function _unarchiveSelected(){await runBatch(_getSelectedSessionIds().filter(sid=>adapter.rows.get(sid)?._origin==='archived'),'unarchive');}


// "archived" chip — two-click unarchive. First click arms the chip ("Unarchive?"),
// second click unarchives the session. Disarms after 3s if the user doesn't
// confirm, mirroring the archive button's confirm pattern (HARMONY-SESSIONS-ARCHIVE).
async function _onArchivedChipClick(chip) {
  const sid = chip && chip.dataset.sessionId;
  if (!sid) return;
  if (!chip.classList.contains('armed')) {
    chip.classList.add('armed');
    chip.textContent = 'Unarchive?';
    chip.title = 'Click again to unarchive this session';
    clearTimeout(chip._disarmTimer);
    chip._disarmTimer = setTimeout(() => {
      chip.classList.remove('armed');
      chip.textContent = 'archived';
      chip.title = 'Archived — click to unarchive';
    }, 3000);
    return;
  }
  // Confirmed — unarchive now.
  clearTimeout(chip._disarmTimer);
  chip.classList.remove('armed');
  chip.textContent = 'archived';
  chip.title = 'Archived — click to unarchive';
  if (await _unarchiveOne(sid)) _toast('Session unarchived');
  await _loadAndRender('mutation');
  _updateArchiveButton();
  if (typeof populateSessionSelect === 'function') {
    try { populateSessionSelect(app.currentUserId); } catch (_) {}
  }
}

function archiveTitle() { return 'Archive selected active sessions'; }
// The selection button archives active rows; with only archived rows selected it
// deletes them permanently. Reset it to the resting state of the current mode.
function _archiveButtonDeletes() {
  const origins = _selectedOrigins();
  return _selectedSessionCount() > 0 && origins.size === 1 && origins.has('archived');
}
function _resetArchiveButton() {
  const btn = _qs('sessions-archive-btn');
  if (!btn) return;
  if (_archiveButtonDeletes()) resetDeleteBtn(btn, { size: '16px', iconName: 'trash-2', title: 'Delete selected sessions permanently', label: 'Delete selected sessions' });
  else resetDeleteBtn(btn, { size: '16px', iconName: 'archive', title: archiveTitle(), label: 'Archive selected sessions' });
}

async function _switchView(viewId) {
  if (_viewId === viewId) return;
  _clearPostArchiveContext();
  const spinner = _qs('sessions-loading-spinner');
  if (spinner) spinner.style.display = 'inline-block';
  _viewId = viewId;
  _lastTheadConfigId = null; // force full thead rebuild on view change
  _sortColumn = 'last_active';
  _sortAsc = false;
  _saveViewState();
  await _loadAndRender();
  if (spinner) spinner.style.display = 'none';
}

async function _enterArchive() { return _switchView('archived'); }
async function _exitArchive() { return _switchView('sessions'); }

function _toggleCheck(cell) {
  _clearPostArchiveContext();
  const sid = cell.dataset.sessionId;
  if (sid && _selection.has(sid)) _selection.delete(sid);
  else if (sid) _selection.set(sid, cell.closest('tr')?.dataset.origin || '');
  _paintSelection();
  _resetArchiveButton();
  _resetUndoButton();
  _updateArchiveButton();
}

// ── Bulk subset selection ──────────────────────────────────────────
// Identify which "family" a session belongs to. Optimizer runs are the
// Planner (optimizer-*) / Closer (closer-*) sessions, which are top-level
// rows (matched by id prefix, since the backend no longer tags them as
// children); spawns are orchestrator helpers (child_role spawn / spawn-* ids).
function _matchKind(s, kind) {
  if (kind === 'all') return true;
  const sid = s.session_id || '';
  if (kind === 'optimizer') {
    return s.child_role === 'planner' || s.child_role === 'closer' ||
      /^(optimizer|closer)-/.test(sid);
  }
  if (kind === 'spawn') {
    return s.child_role === 'spawn' || /^spawn-/.test(sid);
  }
  return false;
}

// Check every session matching `kind` (optimizer | spawn | all | none). Expands
// all parent groups first so collapsed children are in the DOM and can be
// selected, then deletion works on the whole family in one click.
function _selectSubset(kind) {
  _clearPostArchiveContext();
  // Clear any current selection (data rows + the header toggle).
  _selection.clear();
  _paintSelection();
  const checkAll = _qs('sessions-check-all');
  if (checkAll) checkAll.classList.remove('checked');

  if (kind === 'none') { _updateArchiveButton(); return; }

  // Reveal collapsed children so their checkboxes exist, then re-render.
  for (const s of _sessionsData) {
    if ((s.child_count || 0) > 0) _expandedGroups.add(s.session_id);
  }
  _renderTable(_sessionsData);

  const want = new Set(_sessionsData.filter(s => _matchKind(s, kind)).map(s => s.session_id));
  for (const r of _selectableRows()) if (want.has(r.sid)) _selection.set(r.sid, r.origin);
  _paintSelection();
  _resetArchiveButton();
  _resetUndoButton();
  _updateArchiveButton();
}

// ── Column resize ──────────────────────────────────────────────────
// Drag the right edge of any .col-resizable <th>. With table-layout:fixed,
// setting the header's width drives the whole column. Widths persist per
// column-class in tenant-scoped IDB UI state so they survive reloads and re-renders (only
// the <tbody> is rebuilt; the <thead> widths stay put).
const _COLW_KEY = 'sessions.colWidths';
let _resizing = null;

function _loadColWidths() {
  try {
    const saved = kvRead('agents:sessions-column-widths', _COLW_KEY);
    return (typeof saved === 'string' ? JSON.parse(saved || '{}') : saved) || {};
  } catch (_) { return {}; }
}
function _saveColWidths(m) {
  kvWrite('agents:sessions-column-widths', _COLW_KEY, m);
}
// A column's stable identity = its semantic col-* class (not col-resizable).
function _colKey(th) {
  return Array.from(th.classList).find(c => c.startsWith('col-') && c !== 'col-resizable') || '';
}
function _applyColWidths() {
  const m = _loadColWidths();
  document.querySelectorAll('#sessions-table thead th').forEach(th => {
    const k = _colKey(th);
    if (k && m[k]) { th.style.width = m[k] + 'px'; th.style.minWidth = m[k] + 'px'; }
  });
}
function _onResizeMove(e) {
  if (!_resizing) return;
  const cx = e.clientX ?? e.touches?.[0]?.clientX ?? 0;
  const w = Math.max(48, _resizing.startW + (cx - _resizing.startX));
  _resizing.th.style.width = w + 'px';
  _resizing.th.style.minWidth = w + 'px';
}
function _onResizeUp() {
  if (!_resizing) return;
  if (_resizing.key) {
    const m = _loadColWidths();
    m[_resizing.key] = _resizing.th.offsetWidth;
    _saveColWidths(m);
  }
  _resizing.th.classList.remove('resizing');
  _resizing = null;
  document.body.style.cursor = '';
  document.body.style.userSelect = '';
  window.removeEventListener('mousemove', _onResizeMove);
  window.removeEventListener('mouseup', _onResizeUp);
  window.removeEventListener('touchmove', _onResizeMove);
  window.removeEventListener('touchend', _onResizeUp);
}
function _wireColumnResize() {
  const thead = document.querySelector('#sessions-table thead');
  if (!thead || thead._resizeWired) return;
  thead._resizeWired = true;

  function _startResize(e, clientX) {
    if (e.target.closest('.sessions-header-actions')) return;
    const th = e.target.closest('th.col-resizable');
    if (!th) return;
    const rect = th.getBoundingClientRect();
    // Only start when grabbing the ~8px right-edge handle (the col-resize zone).
    if (clientX < rect.right - 8) return;
    e.preventDefault();
    th.classList.add('resizing');
    _resizing = { th, startX: clientX, startW: th.offsetWidth, key: _colKey(th) };
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
    _listen(window,'mousemove', _onResizeMove);
    _listen(window,'mouseup', _onResizeUp);
    _listen(window,'touchmove', _onResizeMove, { passive: false });
    _listen(window,'touchend', _onResizeUp);
  }

  _listen(thead,'mousedown', (e) => {
    _startResize(e, e.clientX);
  });

  _listen(thead,'touchstart', (e) => {
    const touch = e.touches?.[0];
    if (!touch) return;
    _startResize(e, touch.clientX);
  }, { passive: false });
}

// The bulk panel can be repositioned by dragging only its header. Pointer
// capture keeps the drag stable if the pointer leaves the panel.
function _wireSelectionPanelDrag() {
  const panel = _qs('sessions-selection-panel');
  const header = _qs('sessions-selection-panel-header');
  if (!panel || !header || panel._dragWired) return;
  panel._dragWired = true;
  let drag = null;
  const margin = 6;

  const clamp = () => {
    if (!panel.classList.contains('moved') || panel.hidden) return;
    const rect = panel.getBoundingClientRect();
    const left = Math.max(margin, Math.min(rect.left, window.innerWidth - rect.width - margin));
    const top = Math.max(margin, Math.min(rect.top, window.innerHeight - rect.height - margin));
    panel.style.left = Math.round(left) + 'px';
    panel.style.top = Math.round(top) + 'px';
  };
  const finish = (e) => {
    if (!drag) return;
    drag = null;
    panel.classList.remove('dragging');
    try { if (panel.hasPointerCapture(e.pointerId)) panel.releasePointerCapture(e.pointerId); } catch (_) {}
  };

  _listen(header,'pointerdown', (e) => {
    if (e.button !== 0) return;
    const rect = panel.getBoundingClientRect();
    panel.classList.add('moved', 'dragging');
    panel.style.left = Math.round(rect.left) + 'px';
    panel.style.top = Math.round(rect.top) + 'px';
    panel.style.bottom = 'auto';
    drag = { x: e.clientX, y: e.clientY, left: rect.left, top: rect.top };
    panel.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  _listen(panel,'pointermove', (e) => {
    if (!drag) return;
    const left = Math.max(margin, Math.min(
      drag.left + e.clientX - drag.x,
      window.innerWidth - panel.offsetWidth - margin,
    ));
    const top = Math.max(margin, Math.min(
      drag.top + e.clientY - drag.y,
      window.innerHeight - panel.offsetHeight - margin,
    ));
    panel.style.left = Math.round(left) + 'px';
    panel.style.top = Math.round(top) + 'px';
  });
  _listen(panel,'pointerup', finish);
  _listen(panel,'pointercancel', finish);
  _listen(panel,'lostpointercapture', finish);
  _listen(window,'pointerup', finish);
  _listen(window,'resize', clamp);
}

// ── Wire DOM events (run once) ─────────────────────────────────────

function _wireDom() {
  if (_initialized) return;
  _initialized = true;
  _syncModeControls();
  // The mode button switches between section mode and list mode; the saved choice is shared with
  // the shelf and the header bar, which announce changes on the window.
  const modeToggle = _qs('sessions-mode-toggle');
  if (modeToggle) {
    _listen(modeToggle, 'click', () => {
      writeMode(_isSectionMode() ? 'list' : 'section');
      _syncModeControls();
    });
  }
  _listen(window, 'v3:sessions-mode-changed', () => {
    _syncModeControls();
    _sectionPx = 0;
    if (!_initialized) return;
    const tab = document.getElementById('tab-agents');
    if (!tab || !tab.classList.contains('active')) return;
    // The other view shows at once from the rows already here, from its top; a fresh reading follows.
    if (_sessionsData.length && !_nativeCodexContext) {
      const all = _effectiveViewId() === 'both';
      _renderTable(all ? _sessionsData : _sessionsData.filter(row => isArchived(row) === (_viewId === 'archived')));
    }
    const wrap = _qs('sessions-table-wrap');
    if (wrap) wrap.scrollTop = 0;
    void _loadAndRender('mutation');
  });

  // Refresh button — full reload of the sessions page state, as if the page
  // were refreshed in the browser: clears the search query, selection and
  // expanded groups, resets the sort to the persisted default, then re-fetches
  // fresh data. Deliberately NOT window.location.reload() — that would reload
  // the whole app (chat, agents, …), not just this page.
  const refreshBtn = _qs('sessions-refresh-btn');
  if (refreshBtn) {
    _listen(refreshBtn,'click', async () => {
      // Clear the search field + query + any in-flight message scan.
      const searchInput = _qs('sessions-search-input');
      const searchClear = _qs('sessions-search-clear');
      if (searchInput) searchInput.value = '';
      if (searchClear) searchClear.hidden = true;
      _searchQuery = '';
      _msgScanBusy = null;
      _setMsgScanning(false);
      // Clear selection (data rows + the header toggle).
      _selection.clear();
      _paintSelection();
      const checkAll = _qs('sessions-check-all');
      if (checkAll) checkAll.classList.remove('checked');
      _expandedGroups.clear();
      _contextCollapsed.clear();
      _filterCollapsed.clear();
      _filterCollapsedKey = null;
      // Reset the sort back to the persisted default (what a browser refresh
      // would re-read from the persisted UI-state row).
      _sortColumn = _stored.sortColumn || 'last_active';
      _sortAsc = _stored.sortAsc === true;
      // Spin the icon while the fresh data loads.
      const ic = refreshBtn.querySelector('i');
      if (ic) ic.classList.add('lucide-spin');
      refreshBtn.disabled = true;
      try {
        await _loadAndRender();
        _updateArchiveButton();
      } finally {
        refreshBtn.disabled = false;
        if (ic) ic.classList.remove('lucide-spin');
      }
    });
  }

  // The drawn slice follows the scroll point (one re-slice per frame) and the view's size.
  const windowWrap = _qs('sessions-table-wrap');
  if (windowWrap) {
    let frame = 0;
    _listen(windowWrap, 'scroll', () => {
      if (frame) return;
      frame = requestAnimationFrame(() => { frame = 0; if (!disposed) _drawWindow(false); });
    }, { passive: true });
    new ResizeObserver(() => { if (!disposed) _drawWindow(false); }).observe(windowWrap);
  }

  // Wire row clicks (delegated) — skip clicks on check cells
  const tbody = _qs('sessions-table-body');
  if (tbody) {
    bindNotes(tbody, abort.signal);
    _listen(tbody,'click', (e) => {
      const rowMore = e.target.closest('[data-session-row-more]');
      if (rowMore) {
        e.stopPropagation();
        const sid = rowMore.dataset.sessionRowMore;
        if (_sessionRowActionsEl?.sid === sid) _closeSessionRowActions();
        else _openSessionRowActions(sid, rowMore);
        return;
      }
      // The parent avatar expands/collapses its inline family before the row
      // click can switch the main chat session.
      const familyToggle = e.target.closest('.sess-title-agent-toggle');
      if (familyToggle) {
        _toggleGroup(familyToggle.dataset.sessionId);
        return;
      }
      // Section mode: a section header opens or closes its rows.
      const sectionHead = e.target.closest('.sess-section-head');
      if (sectionHead) {
        e.stopPropagation();
        const key = sectionHead.dataset.section;
        const flow = sectionHead.closest('tr');
        if (sectionHead.getAttribute('aria-expanded') === 'true' && goToSection(_qs('sessions-table-wrap'), flow.firstElementChild, { flow })) return;
        if (_searchQuery.trim() || _flagFilterOn) {
          if (_filterCollapsed.has(key)) _filterCollapsed.delete(key); else _filterCollapsed.add(key);
        } else toggleOpenSection(key);
        const play = watchPlaces(_qs('sessions-table-wrap'));
        _renderTable(_sessionsData);
        const row = _qs('sessions-table-body')?.querySelector('tr[data-section="' + key + '"]');
        const expanded = row?.querySelector('.sess-section-head').getAttribute('aria-expanded') === 'true';
        if (row) keepHeaderInView(_qs('sessions-table-wrap'), row.firstElementChild, { flow: row, expanded });
        // The rows of a section come out of its heading, as in the shelf; closed, the rest moves up.
        play({ closing: !expanded, opened: expanded ? 'section:' + key : null, into: _headingPlace });
        return;
      }
      // The left column's settle and archive squares.
      const markBtn = e.target.closest('.sess-mark');
      if (markBtn) {
        e.stopPropagation();
        void _onMarkClick(markBtn);
        return;
      }
      const checkCell = e.target.closest('.sessions-check-cell');
      if (checkCell) {
        _toggleCheck(checkCell);
        return;
      }
      // Links column: open the browser for that session.
      const linkBadge = e.target.closest('.sess-link-badge');
      if (linkBadge) {
        e.stopPropagation();
        _switchToSession(linkBadge.dataset.sessionId, linkBadge.dataset.agentId, { tab: 'browser' });
        return;
      }
      // "archived" chip on cross-catalog search rows — two-click unarchive.
      const archivedChip = e.target.closest('.sess-origin-badge.archived');
      if (archivedChip) {
        e.stopPropagation();
        _onArchivedChipClick(archivedChip);
        return;
      }
      _onRowClick(e);
    });
    // Right-click or long-press on a session row opens its options at the pointer.
    bindSessionMenu(tbody, {
      rowSelector: 'tr[data-session-id]',
      itemFor: (row) => _sessionRowById(row.dataset.sessionId),
      actionsFor: (item, row) => _sessionMenuActions(item, row),
      onError: (error) => { console.warn('[Sessions] Row action failed', error); _toast(error.message || 'Session action failed'); },
      signal: abort.signal,
    });
    // On a section's heading they offer Settle all and Archive all; not while a search or the FLAG
    // filter shows only some of its sessions.
    bindSessionMenu(tbody, {
      rowSelector: '.sess-section-row', itemFor: () => ({}), actionsFor: () => ({}),
      leadFor: (row) => (_searchQuery.trim() || _flagFilterOn ? null : sectionActions(row.dataset.section, 'all', async (action) => {
        try { await changeSection(options.request, action, row.dataset.section, { agent: _activeAgentFilter() }); }
        finally { options.changed(); await _loadAndRender('mutation'); }
      })),
      onError: (error) => _toast(error.message),
      signal: abort.signal,
    });
  }

  // Column resize (drag the right edge of any .col-resizable header).
  _wireColumnResize();
  _applyColWidths();

  // Session activity chart — mounted above the table wrap by _wireActivityChart.
  _wireActivityChart();

  // Column header sort — click any .col-sortable <th> to sort by that column.
  const thead = document.querySelector('#sessions-table thead');
  if (thead) {
    _listen(thead,'click', (e) => {
      // Header controls live inside the sortable title cell.
      if (e.target.closest('.sessions-header-actions')) return;
      const th = e.target.closest('th.col-sortable');
      if (!th || !th.dataset.sortKey) return;
      // Don't intercept column-resize drags on the right edge.
      const rect = th.getBoundingClientRect();
      if (th.classList.contains('col-resizable') && e.clientX >= rect.right - 8) return;
      _setSort(th.dataset.sortKey);
    });
  }

  // No timer: rows refresh when this page opens, when the browser tab becomes visible again
  // and on session-change events; each refresh updates only the rows that changed.
  _listen(document, 'visibilitychange', () => {
    const tab = document.getElementById('tab-agents');
    if (document.visibilityState === 'visible' && _initialized && tab?.classList.contains('active')) _loadAndRender('background');
  });

  // Refresh when a session is mutated anywhere else (e.g. deleted from the chat
  // header / a session-row menu). Only reload while this tab is on screen;
  // startSessions() reloads on activation, so background fetches are wasteful.
  onSessionsChanged(() => {
    if (!_initialized) return;
    const tab = document.getElementById('tab-agents');
    if (tab && tab.classList.contains('active')) _loadAndRender('mutation');
  });
  window.addEventListener('v3:agent-identity-changed', (event) => {
    const next = event?.detail?.agent;
    if (!_initialized || !next?.id) return;
    for (const row of adapter.rows.values()) {
      if (row.agent_id !== next.id) continue;
      row.agent_name = next.name || row.agent_name;
      row.agent_avatar = next.avatar_color || row.agent_avatar;
      row.agent_picture = next.avatar_image ?? row.agent_picture;
    }
    const tab = document.getElementById('tab-agents');
    if (tab && tab.classList.contains('active')) _loadAndRender('mutation');
  });

  // Chat switches are not database mutations. Reconcile the currently-rendered
  // rows immediately so rapid clicks can never leave the prior chat highlighted.
  onActiveSessionChanged((event) => {
    if (!_initialized) return;
    _syncActiveSessionRow(event?.detail?.sessionId);
    // Existing chat-open events cover newly created sessions without patching the shared chat controller.
    _loadAndRender('background');
  });

  // Header checkbox — toggle all on/off (this replaces the old toolbar
  // Select-all / Deselect-all buttons). Shares the one path with the footer's
  // SESSION-GUTTER-CHECK-ALL button (_toggleAllSelection).
  const checkAll = _qs('sessions-check-all');
  if (checkAll) {
    _listen(checkAll,'click', () => { _toggleAllSelection(); });
  }

  // Archive button — opens the archived view when nothing is selected; two-click
  // confirm to archive selected active sessions, or — with only archived sessions
  // selected — to delete them permanently. (HARMONY-SESSIONS-ARCHIVE)
  const archiveBtn = _qs('sessions-archive-btn');
  if (archiveBtn) {
    _listen(archiveBtn,'click', () => {
      const n = _getSelectedSessionIds().length;
      if (n === 0) {
        // Nothing selected — in the plain Sessions view this opens the archived
        // view; in the merged 'both' view archived rows are already visible.
        if (_viewId === 'sessions') { _switchView('archived'); return; }
        return;
      }
      const remove = _archiveButtonDeletes();
      advanceDeleteBtn(archiveBtn, remove ? {
        size: '16px', spinSize: '16px', iconName: 'trash-2',
        armTitle: 'Click again to permanently delete selected sessions',
        busyTitle: 'Deleting\u2026',
        armLabel: 'Confirm permanently deleting selected sessions',
        busyLabel: 'Deleting selected sessions',
        busyText: 'Deleting...',
        onConfirm: () => _deleteSelectedSessions(),
      } : {
        size: '16px', spinSize: '16px', iconName: 'archive',
        armTitle: 'Click again to archive selected active sessions',
        busyTitle: 'Archiving\u2026',
        armLabel: 'Confirm archiving selected active sessions',
        busyLabel: 'Archiving selected active sessions',
        busyText: 'Archiving...',
        onConfirm: () => _archiveSelectedSessions(),
      });
      _syncFooterActions();
      setTimeout(_syncFooterActions, 450);
    });
  }

  if (window.lucide && typeof window.lucide.createIcons === 'function') {
    document.querySelectorAll('.sessions-footer').forEach(footer => {
      window.lucide.createIcons({ nodes: [footer] });
    });
  }

  // FLAG filter chip — the footer is rendered in up to three places (the
  // Sessions page plus the two Agents copies; see the SESSION-STORAGE-METER
  // sync note above), so one helper paints every copy's pressed state from the
  // one piece of module state the table filter reads.
  const syncFooterFlagChips = () => {
    document.querySelectorAll('[data-sessions-footer-flag]').forEach(btn => {
      btn.dataset.state = _flagFilterOn ? 'on' : 'off';
      btn.setAttribute('aria-pressed', _flagFilterOn ? 'true' : 'false');
      btn.title = _flagFilterOn ? 'Show all sessions (including idle)' : 'Show only sessions with a flag';
    });
  };
  syncFooterFlagChips();

  // The footer no longer carries a search field of its own: the shared page-chat
  // launcher drives #sessions-search-input directly (see hiddenSearchSelector in
  // legacy shared/js/agents-page-chat-widget.js), so the engine listener wired below
  // stays the single entry point for the table's search.
  _listen(document,'click', (e) => {
    const mode = e.target.closest('[data-sessions-footer-mode]');
    if (mode) {
      e.preventDefault();
      _qs('sessions-search-mode-btn')?.click();
      requestAnimationFrame(() => {
        const label = _qs('sessions-search-mode-btn')?.textContent || 'Title';
        document.querySelectorAll('[data-sessions-footer-mode]').forEach(btn => { btn.textContent = label; });
      });
      return;
    }
    const view = e.target.closest('[data-sessions-footer-view]');
    if (view) {
      e.preventDefault();
      _switchView(view.dataset.sessionsFooterView);
      return;
    }
    // Footer: FLAG filter chip — narrow the list to sessions carrying a flag.
    const flagChip = e.target.closest('[data-sessions-footer-flag]');
    if (flagChip) {
      e.preventDefault();
      _flagFilterOn = !_flagFilterOn;
      syncFooterFlagChips();
      _renderTable(_sessionsData);
      return;
    }

    // Footer: SESSION-GUTTER-CHECK-ALL — alternate select-all / clear-all. The
    // button is delegated (not bound per-element) because the shared Sessions
    // fragment moves between cards; see the footer sync note above.
    const checkAllBtn = e.target.closest('[data-sessions-footer-checkall]');
    if (checkAllBtn) {
      e.preventDefault();
      _toggleAllSelection();
      return;
    }

  });

  // More popover — refresh plus explicit Active / Archived / All views.
  const moreTrigger = _qs('sessions-more-trigger');
  const morePanel = _qs('sessions-more-panel');
  const searchPanel = _qs('sessions-search-panel');
  const closePopovers = (except = null) => {
    [[moreTrigger, morePanel], [_qs('sessions-search-trigger'), searchPanel]].forEach(([trigger, panel]) => {
      if (!panel || panel === except) return;
      panel.hidden = true;
      if (trigger) {
        trigger.setAttribute('aria-expanded', 'false');
        trigger.classList.remove('active');
        if (trigger.id === 'sessions-search-trigger') trigger.title = 'Search sessions';
      }
    });
  };
  if (moreTrigger && morePanel) {
    _listen(moreTrigger,'click', () => {
      const open = morePanel.hidden;
      closePopovers(open ? morePanel : null);
      morePanel.hidden = !open;
      moreTrigger.setAttribute('aria-expanded', open ? 'true' : 'false');
    });
    morePanel.querySelectorAll('.sessions-view-option').forEach(btn => {
      _listen(btn,'click', async () => {
        await _switchView(btn.dataset.view);
        closePopovers();
      });
    });
    _listen(document,'pointerdown', (e) => {
      if (!e.target.closest('.sessions-header-actions')) closePopovers();
    });
  }

  // Search input — filter sessions by title as the user types. When a query is
  // active, results also surface from the OTHER catalog (sessions ↔
  // archived), fetched lazily so one search covers both views at once. A clear (×)
  // button on the right empties the field.
  const searchInput = _qs('sessions-search-input');
  const searchClear = _qs('sessions-search-clear');
  if (searchInput) {
    const syncSearchClear = () => {
      if (searchClear) searchClear.hidden = !searchInput.value;
    };
    // Debounced: re-render 150ms after the user stops typing.
    let _searchTimer = null;
    _listen(searchInput,'input', () => {
      clearTimeout(_searchTimer);
      _searchTimer = setTimeout(() => {
        _searchQuery = searchInput.value;
        _renderTable(_sessionsData);
        const q = _searchQuery.trim();
        if (q) {
          _ensureSearchExtra().then(() => {
            if (_searchQuery.trim() === q) {
              _renderTable(_sessionsData);
              _scanMessagesForQuery(q);
            }
          });
        }
      }, 150);
      syncSearchClear();
    });
    // Clear (×) — empty the field, drop the query, cancel any message scan,
    // and show the full view again.
    const clearSearch = () => {
      searchInput.value = '';
      _searchQuery = '';
      _msgScanBusy = null;          // stop the in-flight message scan
      _setMsgScanning(false);
      _renderTable(_sessionsData);
      syncSearchClear();
    };
    if (searchClear) {
      _listen(searchClear,'click', () => {
        clearSearch();
        searchInput.focus();
      });
    }
    syncSearchClear();

    // Search trigger — open an anchored popover from the title heading.
    const searchTrigger = _qs('sessions-search-trigger');
    if (searchTrigger && searchPanel) {
      const setSearchOpen = (open) => {
        closePopovers(open ? searchPanel : null);
        searchPanel.hidden = !open;
        searchTrigger.classList.toggle('active', open);
        searchTrigger.setAttribute('aria-expanded', open ? 'true' : 'false');
        searchTrigger.title = open ? 'Close search' : 'Search sessions';
        if (open) searchInput.focus();
      };
      _listen(searchTrigger,'click', () => {
        const open = searchPanel.hidden;
        if (!open) clearSearch();
        setSearchOpen(open);
      });
      _listen(searchInput,'keydown', (e) => {
        if (e.key === 'Escape' && !searchPanel.hidden) {
          clearSearch();
          setSearchOpen(false);
        }
      });
    }
  }

  // Search-mode toggle — single button that switches between "Title" and "T+C".
  const searchModeBtn = _qs('sessions-search-mode-btn');
  if (searchModeBtn) {
    _updateSearchModeBtn();
    _listen(searchModeBtn,'click', function() {
      _searchMode = _searchMode === 'title' ? 'content' : 'title';
      _saveViewState();
      _updateSearchModeBtn();
      if (_searchMode === 'title') {
        _msgScanBusy = null;
        _setMsgScanning(false);
      }
      _renderTable(_sessionsData);
      const q = _searchQuery.trim();
      if (q && _searchMode !== 'title') {
        _scanMessagesForQuery(q);
      }
    });
  }

  const undoBtn = _qs('sessions-undo-btn');
  if (undoBtn) {
    _resetUndoButton();
    _listen(undoBtn,'click', () => {
      advanceDeleteBtn(undoBtn, {
        size: '16px', spinSize: '16px', iconName: 'undo-2',
        armTitle: 'Click again to unarchive',
        busyTitle: 'Unarchiving…',
        armLabel: 'Confirm unarchiving selected sessions',
        busyLabel: 'Unarchiving selected sessions',
        onConfirm: () => _unarchiveSelected(),
      });
    });
  }
  const clearSelectionBtn = _qs('sessions-clear-selection-btn');
  if (clearSelectionBtn) _listen(clearSelectionBtn,'click', _clearSelection);
  _wireSelectionPanelDrag();

  _wireSelectionColumnToggle();
  _listen(window,'resize', function() { if (_activeConfig) { _updateResponsiveColumns(); _layoutSectionStick(); } });
}

function _wireSelectionColumnToggle() {
  const _NARROW_WIDTH = NARROW;   // below this the view becomes title-only (see .narrow CSS)
  const cfg = _activeConfig ? getGutterConfig(_activeConfig) : { default_open: true, auto_collapse_at: 800 };
  const stickyTotal = _activeConfig ? getStickyTotalWidth(_activeConfig) : 86;
  const minOffset = -stickyTotal;
  const _tab = document.getElementById('sessions-section');
  const _inset = _tab ? (parseFloat(getComputedStyle(_tab).getPropertyValue('--sessions-content-inset')) || 20) : 20;
  const _tableWrap = document.getElementById('sessions-table-wrap');
  if (!_tableWrap) return;
  let _gutterOpen = cfg.default_open;
  let _narrowActive = false;
  let _preNarrowOpen = _gutterOpen;

  function _syncToggleButtons() {
    document.querySelectorAll('[data-sessions-footer-gutter]').forEach(btn => {
      const action = _gutterOpen ? 'Hide' : 'Show';
      btn.setAttribute('aria-pressed', String(_gutterOpen));
      btn.setAttribute('aria-label', `${action} selection column`);
      btn.title = `${action} selection column`;
      btn.dataset.state = _gutterOpen ? 'on' : 'off';
    });
    // SESSION-GUTTER-CHECK-ALL — the select-all twin lives next to the gutter
    // toggle and only exists while the selection column is open (there is
    // nothing to select when it is tucked away).
    document.querySelectorAll('[data-sessions-footer-checkall]').forEach(btn => {
      btn.hidden = !_gutterOpen;
    });
  }
  // Single open/close path — every call site (init, footer button,
  // auto-collapse, narrow mode) funnels through here so the state cannot drift.
  function _setGutterOpen(open) {
    _gutterOpen = open;
    document.documentElement.style.setProperty('--sticky-offset', (open ? 0 : minOffset) + 'px');
    _tableWrap.classList.toggle('gutter-closed', !open);
    _syncToggleButtons();
    _syncFooterCheckAll();
    // Opening/closing the checkbox changes how much of the view the title can
    // occupy — recompute the title width immediately while in narrow mode.
    if (_narrowActive) _updateNarrowMode();
  }
  _setGutterOpen(_gutterOpen);
  function _autoCollapse() {
    if (window.innerWidth <= cfg.auto_collapse_at && _gutterOpen) _setGutterOpen(false);
  }
  // ── Narrow title-only viewer ──────────────────────────────────────
  // Below the narrow threshold the sessions view becomes a pure session-title
  // viewer: the checkbox is auto-tucked away on entry (its pre-narrow state is
  // remembered and restored on widening). Showing the checkbox again makes the
  // title column narrower (its right edge stays
  // put at the view edge) instead of pushing it right. The title width
  // re-tracks the view on every resize while narrow; the scroll position is
  // only snapped to the left edge when ENTERING the mode, so a user who
  // scrolled right to inspect other columns isn't yanked back.
  function _viewWidth() {
    const w = _tableWrap ? _tableWrap.clientWidth : 0;
    return w > 0 ? w : window.innerWidth;   // clientWidth is 0 while the tab is hidden
  }
  // The checkbox side's ACTUAL rendered width (inset + sticky check column).
  // Measured, not config-derived: the check <th> carries an inline
  // min-width:48px from _buildThead that beats the stylesheet's 32px, and
  // stickyTotal is captured before _activeConfig loads (stale fallback 86).
  // The check cell is sticky at the left edge, so its width is stable at any
  // scroll position.
  function _measureCheckWidth() {
    if (_tableWrap) {
      const el = _tableWrap.querySelector('th.col-check, td.col-check');
      if (el) {
        const w = el.getBoundingClientRect().width;
        if (w > 0) return w;
      }
    }
    return stickyTotal;
  }
  // The mark column stays at the left edge in both modes and when the selection column is tucked away.
  function _measureMarksWidth() {
    if (_tableWrap) {
      const el = _tableWrap.querySelector('th.col-marks, td.col-marks');
      if (el) {
        const w = el.getBoundingClientRect().width;
        if (w > 0) return w;
      }
    }
    return 34;
  }
  function _updateNarrowMode() {
    const viewW = _viewWidth();
    // Mobile navigation deliberately treats this as a title-first view even
    // when the viewport is wider than the desktop narrow threshold.
    const mobileTitleOnly = document.body.classList.contains('mobile-mode');
    if (viewW <= _NARROW_WIDTH || mobileTitleOnly) {
      if (!_narrowActive) {
        _narrowActive = true;
        _preNarrowOpen = _gutterOpen;
        _setGutterOpen(false);
        if (_tableWrap) { _tableWrap.classList.add('narrow'); _tableWrap.scrollLeft = 0; }
      }
      // The title column must end exactly at the view's right edge. Its left
      // edge sits at (inset + checkbox column) when the gutter is open, or 0
      // when the checkbox is tucked away (gutter-closed collapses the column
      // width and the inner's left padding). The checkbox width is measured
      // from the live DOM (see _measureCheckWidth) — config totals and the
      // pre-config fallback are both wrong for the real rendered column.
      // Showing the gutter makes the title narrower instead of pushing it right.
      const titleLeft = _measureMarksWidth() + (_gutterOpen ? (_inset + _measureCheckWidth()) : 0);
      const maxTitleW = mobileTitleOnly ? viewW : _NARROW_WIDTH;
      const titleW = Math.max(48, Math.min(viewW - titleLeft, maxTitleW));
      document.documentElement.style.setProperty('--sessions-title-width', titleW + 'px');
    } else if (_narrowActive) {
      _narrowActive = false;
      _setGutterOpen(_preNarrowOpen && window.innerWidth > cfg.auto_collapse_at);
      document.documentElement.style.setProperty('--sessions-title-width', '');
      if (_tableWrap) _tableWrap.classList.remove('narrow');
    }
  }
  _narrowUpdater = _updateNarrowMode;
  // Watch the table wrap's box size directly — NOT just window resize. The
  // #chat-resize-handle drag (legacy shared/js/chatResize.js) resizes #main-panel
  // by setting chat-panel width inline and never fires a window resize event,
  // so only an element-level observer catches the split-layout drag path.
  if (typeof ResizeObserver !== 'undefined' && _tableWrap) {
    new ResizeObserver(function() {
      _updateResponsiveColumns();
      _updateNarrowMode();
      _layoutSectionStick();
    }).observe(_tableWrap);
  }
  _listen(window,'resize', function() { _autoCollapse(); _updateNarrowMode(); });
  _autoCollapse();
  _updateNarrowMode();
  document.querySelectorAll('[data-sessions-footer-gutter]').forEach(btn => {
    _listen(btn,'click', function(e) {
      e.preventDefault();
      _setGutterOpen(!_gutterOpen);
    });
  });
}

// ── Exports (matches the start/stop pattern used by other tabs) ────

function startSessions() {
  if (!app.currentUserId) return;
  if (_sourceAccessDenied) {
    stopSessions();
    _renderAccessDeniedState();
    return;
  }
  const section = _qs('sessions-section');
  if (section) delete section.dataset.accessBlocked;
  _wireDom();
  // Paint the footer storage meter immediately — it must not wait for the
  // (possibly slow) session catalog request.
  _refreshStorageUsage();
  // On a cold boot the Sessions cache may still be hydrating. Never let an
  // asynchronous cache completion replace a selected-agent skeleton or a newer
  // context with account-wide rows.
  const cacheSectionMode = _isSectionMode();
  const cacheViewId = _effectiveViewId();
  const cacheAgentFilterId = _activeAgentFilter();
  const cacheNativeContext = _nativeCodexContext;
  ensureAgentCacheHydrated().then(async () => {
    if (cacheAgentFilterId || _effectiveViewId() !== cacheViewId || _isSectionMode() !== cacheSectionMode || _activeAgentFilter() !== cacheAgentFilterId || _nativeCodexContext !== cacheNativeContext) return;
    if (_sessionsDataViewId === cacheViewId && _sessionsDataAgentId === cacheAgentFilterId) return;
    const key = _cacheKey(cacheViewId, cacheAgentFilterId, cacheNativeContext);
    const rows = key ? readAgentCache(key) : null;
    if (!Array.isArray(rows)) return;
    const config = await loadViewerConfig(cacheViewId);
    if (_effectiveViewId() !== cacheViewId || _isSectionMode() !== cacheSectionMode || _activeAgentFilter() !== cacheAgentFilterId || _nativeCodexContext !== cacheNativeContext) return;
    if (_sessionsDataViewId === cacheViewId && _sessionsDataAgentId === cacheAgentFilterId) return;
    _activeConfig = config;
    _sessionsData = rows;
    _sessionsDataViewId = cacheViewId;
    _sessionsDataAgentId = cacheAgentFilterId;
    // Seed the canonical account-wide snapshot so the first agent click can
    // filter locally even before the live request returns.
    _writeSharedSnapshot(cacheViewId, rows);
    _renderTable(rows);
    _markSessionsPaint('indexeddb');
  }).catch(() => {});
  _loadAndRender();
  // Kill switch: refresh immediately when it toggles so running spinners
  // clear (or return) without waiting for the 30s auto-refresh.
  if (!_onKsChanged) {
    _onKsChanged = () => { try { _loadAndRender(); } catch (_) { /* ignore */ } };
    _listen(window,'kill-switch-changed', _onKsChanged);
  }
  // Re-measure the narrow title-only viewer now that the tab is visible
  // (it is display:none while inactive, so clientWidth is only meaningful
  // at activation time).
  if (_narrowUpdater) _narrowUpdater();

  // Start the 1s live ticker for the relative time-ago labels. Runs only while
  // this tab is initialized — stopSessions() clears it.
  if (!_tickTimer) {
    _tickTimer = setInterval(_tickRelativeTimes, 1000);
  }
}

function stopSessions() {
  if (_tickTimer) {
    clearInterval(_tickTimer);
    _tickTimer = null;
  }
  if (_onKsChanged) {
    window.removeEventListener('kill-switch-changed', _onKsChanged);
    _onKsChanged = null;
  }
}

// Aliases for backward compat
const activateSessionsPage = startSessions;
const initSessionsPage = startSessions;

  const search=_qs('sessions-search-panel');search.hidden=false;
  _qs('sessions-search-trigger').hidden=true;
  _qs('sessions-toolbar').hidden=false;
  for(const button of host.querySelectorAll('[data-sessions-footer-flag]')){button.disabled=true;button.title='Attention flags · Pending V3';}
  _listen(host,'keydown',event=>{
    const cell=event.target.closest('.sessions-check-cell');if(cell&&['Enter',' '].includes(event.key)){event.preventDefault();_toggleCheck(cell);return;}
    const row=event.target.closest('tr[data-session-id]');if(row&&!event.target.closest('button,input,[role="button"]')&&event.key==='Enter')_onRowClick(event);
  });
  // Leaving a chat (chat/sharing/leave-chat.js) ends here: said once, now or when the page opens.
  const saidLeft=()=>{if(!window.__webagentLeftChat)return;window.__webagentLeftChat=false;_toast('You left the chat.');};
  _listen(window,'v3-chat-left',()=>{saidLeft();void _loadAndRender('mutation');});
  startSessions();
  saidLeft();
  return {refresh:()=>_loadAndRender('mutation'),destroy(){disposed=true;++loadGeneration;++searchGeneration;stopSessions();abort.abort();for(const id of timers)window.clearTimeout(id);for(const id of intervals)window.clearInterval(id);for(const observer of observers)observer.disconnect();_closeSessionRowActions();_onResizeUp?.();host.replaceChildren();}};
}
