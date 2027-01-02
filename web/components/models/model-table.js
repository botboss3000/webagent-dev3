'use strict';

import { planAddress } from '../plan-panel/payment.js';
import { brand } from '../../shared-assets/brand/brand.js';
import { makeRowsReorderable } from './ordering.js';
import { tipBadge, tipAnchor } from '../tooltip/tooltip.js';
import { modelAccounts, overLimit, providerTipHtml } from './provider-details.js';
import { limitsText } from '../../chat/core/activity.js';
import { copyText } from './clipboard.js';
import { icon } from './icons.js';
import { advanceDeleteBtn, resetDeleteBtn } from './delete-control.js';
import { modelAddGuard } from './model-add-guard.js';
import { createProviderTest } from './provider-test.js';
import { CUSTOM, optionText } from './provider-presets.js';
import { mountBridgeComputers, createPairingPrompt, confirmRevoke, computerState, routeWarningBadge, routeLabel } from './bridge-computers.js';
import { openPopover } from '../popover/popover.js';
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { motion, unfold } from '../motion/motion.js';
import { fitDataTable } from '../data-table/data-table.js';
import { arrangeCells, columnOrder, moveColumns } from '../data-table/column-order.js';
import { createModelCells } from './model-columns.js';
import { createEffortSlider, modelEfforts } from './effort-slider.js';
import { createSelectRow } from '../config-rows/config-rows.js';
import { createSwitch } from '../config-controls/config-controls.js';

// COLOR SCHEME → legacy shared/css/design-system.css (single source of truth).
// Don't write hex/rgb colour literals when styling elements. CSS variables resolve
// inside inline styles, so use e.g. el.style.background = 'rgba(var(--brand-rgb), 0.12)'.

/**
 * Shared LLM model-table component — the "Models" configurator + saved-models
 * list (Text / Vision / Image capability columns + token usage) used in TWO places:
 *
 *   • Admin → Agent Settings → Models   (legacy admin-tools/instances/app-config/agent-settings/agent-settings.js)
 *   • Agent card → Config tab → LLM     (legacy main-panel/agents/js/tab-config.js)
 *
 * ╔══════════════════════════════════════════════════════════════════════════╗
 * ║  SISTER-PANEL: MODEL-TABLE — these two mounts MUST stay mirrored in look   ║
 * ║  and behaviour. They are the SAME component (this file). Change the table  ║
 * ║  here and BOTH update together; only the data source differs (the admin    ║
 * ║  default-provider config vs. a per-agent llm_config blob), injected as an   ║
 * ║  `adapter`. Don't fork a second copy. Grep this banner to find both mounts. ║
 * ╚══════════════════════════════════════════════════════════════════════════╝
 *
 * The markup (configurator rows + advanced row) is built here, not in HTML, so
 * the single source of truth is one file. All DOM refs are instance-scoped
 * closures (NO document.getElementById) so two instances never collide on ids.
 * Styling reuses the app-wide `.ac-*` model-table classes in legacy shared/models/model-table.css.
 *
 * Contract — mountModelTable(host, opts) → { reload(), destroy(), getState() }
 *   opts.adapter (required):
 *     loadConfig()              → { provider, base_url, api_key,
 *                                   text_capable, vision_capable, image_capable,
 *                                   voice_capable, video_capable, providers:[...] }   (the saved roster)
 *     saveRoster({providers})   → persist the saved-models list
 *     saveSingle?(single)       → optional configurator draft persistence
 *     loadPresets?()            → { key: {name, base_url} }     (default: /admin/settings/providers)
 *     fetchModels?({provider, api_key, base_url}) → { models:[...], error? }
 *     fetchModelInfo?(model)    → { info }                       (default: /admin/settings/model-info)
 *     fetchModelUsage?({model, provider}) → usage                (default: /admin/settings/model-usage)
 *   opts.fetchFn   — fetch-like (default window.fetch); admin passes its _fetch
 *   opts.apiPath   — path mapper (default identity); admin passes apiPath
 *   opts.advancedExtra(bodyEl) — optional: append extra controls to the advanced body
 *   opts.rowDetailExtra(bodyEl, row, save) — optional: append extra settings to an opened
 *                                saved row's details, above its remove button; save()
 *                                persists the roster after the row object is changed
 *   opts.onModelChange()       — optional: fired after a model add/clear (e.g. refresh footer)
 *   opts.onRoster(providers)   — optional: fired after every roster load with the
 *                                normalised rows, so a sibling chart can label its
 *                                model series by display name (MODEL-LEGEND-ALIAS)
 *   opts.onModelFocus(model)   — optional: fired with the model id of the saved row
 *                                the user just opened, and again with '' once no row
 *                                is open, so a sibling chart can show that one
 *                                model's series instead of the whole group
 *                                (MODEL-ROW-FOCUS)
 */

// Unified save-status indicator (spinner → green ✓ / orange ⚠ + popup, centered
// ON TOP of the clicked control). Shared with the ability tree + appearance panel
// so every saved-model box speaks the same save language. SISTER-PANEL note in
// dom-utils.js. (dom-utils.js is the shared utility hub — importing it is the
// sanctioned alternative to cloning these helpers, NOT a cross-page dependency.)
import { _markSaving, _flashSaveCheck } from './dom-utils.js';

const MORE_ICON = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="5" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="12" cy="19" r="1.5"/></svg>';

// ── tiny local helpers (self-contained — no cross-page imports) ──────────────
const confirmDeleteModel = (name) => confirmDialog({
  title: `Delete “${name}” from My Models?`,
  text: 'This removes it from your available models and from every agent currently using it, including any role it fills there.',
  approveLabel: 'Delete', danger: true,
});
// (These lowercase markSaving/flashCheck drive the configurator's side-slot tick
// — the `.agents-autosave-check` span beside Provider / URL / Key / Add. The
// imported `_markSaving`/`_flashSaveCheck` above drive the on-top overlay used by
// the saved-models capability boxes + Default radio.)
function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, c => (
    { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]
  ));
}
const isBridgeRow = p => String(p?.provider || '').endsWith('_bridge');
const CAPABILITY_NAMES = [
  ['Decision', p => !!p.decision_capable], ['Text', p => p.text_capable !== false], ['Vision', p => !!p.vision_capable],
  ['Image', p => !!p.image_capable], ['Voice', p => !!p.voice_capable], ['Video', p => !!p.video_capable],
];
function makeCheck() {
  const el = document.createElement('span');
  el.className = 'agents-autosave-check';
  el.setAttribute('aria-hidden', 'true');
  return el;
}
function markSaving(el) {
  if (!el) return;
  clearTimeout(el._fadeT);
  el.classList.remove('saved', 'error');
  el.innerHTML = '<span class="agents-spinner"></span>';
}
function flashCheck(el, ok, errMsg = '') {
  if (!el) return;
  clearTimeout(el._fadeT);
  el.classList.remove('saved', 'error');
  el.innerHTML = '';
  if (ok === 'draft') { el.title = ''; return; }   // saved to a page draft: no check
  if (ok) {
    el.classList.add('saved'); el.textContent = '✓'; el.title = 'Saved';
    el._fadeT = setTimeout(() => { el.classList.remove('saved'); el.textContent = ''; }, 2200);
  } else {
    el.classList.add('error'); el.textContent = '!'; el.title = errMsg || 'Save failed';
    el._fadeT = setTimeout(() => { el.classList.remove('error'); el.textContent = ''; }, 4000);
  }
}
// One token format across the table and the usage chart: 950, 9.5K, 66K, 1.2M.
function fmtTokens(n) {
  if (!n) return '—';
  const short = (v, unit) => `${v.toFixed(v >= 10 ? 0 : 1).replace(/\.0$/, '')}${unit}`;
  if (n >= 1_000_000_000) return short(n / 1_000_000_000, 'B');
  if (n >= 1_000_000) return short(n / 1_000_000, 'M');
  if (n >= 1000) return short(n / 1000, 'K');
  return String(n);
}
function fmtContext(ctx) {
  if (!ctx || typeof ctx !== 'number') return '';
  if (ctx >= 1_000_000) return `${(ctx / 1_000_000).toFixed(ctx % 1_000_000 ? 1 : 0)}M ctx`;
  if (ctx >= 1000) return `${Math.round(ctx / 1000)}K ctx`;
  return `${ctx} ctx`;
}
function fmtPrice(inCost, outCost) {
  const f = (v) => (v === 0 ? 'free' : (typeof v === 'number' ? `$${v}` : null));
  const a = f(inCost), b = f(outCost);
  if (a === 'free' && b === 'free') return 'free';
  if (a && b) return `${a}/${b} per 1M`;
  if (a) return `${a} in /1M`;
  if (b) return `${b} out /1M`;
  return '';
}
// MODEL-PRICE-EDIT: a catalog model's price is what its owner pays, from the billing service
// (`GET /billing/rates`): millionths of a dollar per million tokens. The provider's own price is
// never sent to this page.
const perMillion = (micros) => (Number.isFinite(micros) ? '$' + Number((micros / 1e6).toFixed(4)) : null);
function fmtRate(rate) {
  const a = perMillion(rate?.input), b = perMillion(rate?.output);
  return a && b ? `${a} in · ${b} out per 1M tokens` : '';
}
/** The rest of a rate, for a model's details: cached tokens, and long requests when they cost more. */
function fmtRateDetails(rate) {
  const long = rate?.long_context;
  return [['cached input', rate?.cached_input], ['cache write', rate?.cache_write]]
    .map(([name, value]) => (perMillion(value) ? `${name} ${perMillion(value)}` : '')).filter(Boolean)
    .concat(long && fmtRate(long) ? `requests above ${Number(long.above_input_tokens).toLocaleString()} input tokens: ${fmtRate(long)}` : []).join(' · ');
}
/** Why a catalog model cannot be used now; it leads to the plan when buying something opens it. */
function lockedBadge(text) {
  const buy = text.startsWith('Needs'), badge = document.createElement(buy ? 'a' : 'span');
  badge.className = 'ac-model-locked'; badge.textContent = text;
  if (buy) { badge.href = planAddress(); badge.title = 'Open your plan and credit'; badge.addEventListener('click', event => event.stopPropagation()); }
  return badge;
}
// A stored cost is an override only when it is a real, non-negative number; a blank
// or malformed value falls back to whatever the model catalog itself publishes.
function numericCost(value) {
  if (value === null || value === undefined || value === '') return null;
  const n = Number(value);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

// ── Hold-to-cancel guard for the saved-model capability checkboxes ───────────
// A capability box (Txt / Txt+ / In / Out) commits its change to the server the
// instant it's ticked. To stop an accidental DOUBLE-CLICK from silently flipping
// it straight back, the box LOCKS the moment it's toggled: the underlying
// checkbox is disabled and a hazard triangle drops on TOP of it (blocking a
// second click) while the save runs. The ONLY way to reverse the change is a
// deliberate LONG-PRESS of that triangle — the same hold-to-confirm affordance
// the delete buttons use (legacy shared/js/admin-ability-table.js) — which reverts
// the box and persists the reverted value. Once the save lands (or the hold
// cancels it) the triangle settles to the shared green ✓ / orange ⚠ save overlay
// (dom-utils `_flashSaveCheck`), so it still speaks the app-wide save language.
const _HAZ_MIN_MS = 900;    // keep the hazard (its cancel window) up at least this long
const _HAZ_HOLD_MS = 600;   // long-press duration that triggers a cancel

const _HAZ_SVG = '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/></svg>';

// Drop the hazard cover onto a cap cell and wire its long-press. `onHoldComplete`
// fires after a full _HAZ_HOLD_MS press; releasing early resets the fill. The
// returned node carries `_holding` (a hold is in progress) and `_teardown()`.
function _buildCapHazard(cell, onHoldComplete) {
  const haz = document.createElement('span');
  haz.className = 'ac-cap-hazard';
  haz.title = 'Hold to undo';
  const fill = document.createElement('span'); fill.className = 'ac-cap-hazard-fill';
  const ico = document.createElement('span'); ico.className = 'ac-cap-hazard-icon'; ico.innerHTML = _HAZ_SVG;
  haz.appendChild(fill); haz.appendChild(ico);
  cell.appendChild(haz);
  requestAnimationFrame(() => haz.classList.add('show'));

  let raf = null, startAt = 0;
  haz._holding = false;
  const _stop = () => { if (raf) { cancelAnimationFrame(raf); raf = null; } };
  const step = () => {
    const pct = Math.min(100, ((Date.now() - startAt) / _HAZ_HOLD_MS) * 100);
    fill.style.height = pct + '%';
    if (pct >= 100) { _stop(); haz._holding = false; onHoldComplete(); return; }
    raf = requestAnimationFrame(step);
  };
  const startHold = (e) => {
    if (e && e.button != null && e.button !== 0) return;   // left button / touch only
    haz._holding = true; startAt = Date.now(); fill.style.height = '0%'; step();
  };
  const cancelHold = () => { if (!haz._holding) return; haz._holding = false; _stop(); fill.style.height = '0%'; };
  haz.addEventListener('pointerdown', startHold);
  haz.addEventListener('pointerup', cancelHold);
  haz.addEventListener('pointerleave', cancelHold);
  haz.addEventListener('pointercancel', cancelHold);
  // Swallow the click so a completed/aborted hold never bubbles to the row's
  // expand toggle or re-triggers the checkbox.
  haz.addEventListener('click', (e) => { e.stopPropagation(); e.preventDefault(); });

  haz._teardown = () => { _stop(); haz.remove(); };
  return haz;
}

// Run a capability-checkbox change behind the hold-to-cancel guard.
//   writeFlag(v)  — set the model's in-memory flag to v (applied, then prev on revert)
//   save()        — returns the persist Promise for the current in-memory state
//   afterChange() — optional: re-sync dependent UI (e.g. default-radio eligibility)
function guardCapToggle(cb, { writeFlag, save, afterChange, saved = true }) {
  const cell = cb && cb.closest('.ac-saved-cap');
  const applied = !!(cb && cb.checked);
  const prev = !applied;
  writeFlag(applied);
  if (afterChange) afterChange();
  if (!cell) { Promise.resolve(save()); return; }   // no cell to cover — just persist

  cb.disabled = true;                 // block a flip-back click for the whole window
  let cancelled = false, settled = false;
  const unlock = () => { cb.disabled = false; };

  const haz = _buildCapHazard(cell, () => {
    if (settled || cancelled) return;
    cancelled = true;
    haz._teardown();
    writeFlag(prev); cb.checked = prev; if (afterChange) afterChange();
    _markSaving(cell);                // compensating save of the reverted value
    Promise.resolve(save())
      .then(() => _flashSaveCheck(cell, saved))
      .catch((e) => _flashSaveCheck(cell, false, (e && e.message) || 'Save failed'))
      .finally(unlock);
  });

  const startAt = Date.now();
  Promise.resolve(save())
    .then(() => {
      if (cancelled) return;
      const settle = () => {
        if (cancelled) return;
        if (haz._holding) { setTimeout(settle, 120); return; }   // don't yank the box mid-hold
        settled = true; haz._teardown(); _flashSaveCheck(cell, saved); unlock();
      };
      setTimeout(settle, Math.max(0, _HAZ_MIN_MS - (Date.now() - startAt)));
    })
    .catch((e) => {
      if (cancelled) return;
      settled = true; haz._teardown();
      writeFlag(prev); cb.checked = prev; if (afterChange) afterChange();
      _flashSaveCheck(cell, false, (e && e.message) || 'Save failed');
      unlock();
    });
}

/* CAPABILITY-FLAGS — the single capability list for the whole app.
   The primary model table's Flags column (below) and the Free Model Ranking
   capability column (legacy main-panel/app/settings/agent-settings/agent-settings.js)
   render the SAME squares from this one list, so the two can never disagree about
   what "Vision" or "Voice" means. Fields:
   [symbol, label, tooltip, primaryKey, capKey, onByDefault]
     primaryKey  — the flat boolean on a model-table row (text_capable, ...)
     capKey      — the same capability inside a free-catalog `capabilities` object
     onByDefault — used when neither shape reports the capability */
export const CAPABILITY_FLAGS = [
  ['D', 'Decision', 'Decision — structured decisions', 'decision_capable', 'decision', false],
  ['T', 'Text', 'Text — chat', 'text_capable', 'text', true],
  ['V', 'Vision', 'Vision — read images', 'vision_capable', 'vision', false],
  ['I', 'Image', 'Image — generate images', 'image_capable', 'image', false],
  ['🎤', 'Voice', 'Voice — live voice input', 'voice_capable', 'voice', false],
];

/** Resolve every capability flag for a model row into `{title, on}` entries, in
 *  CAPABILITY_FLAGS order. Accepts either the primary table's flat `*_capable`
 *  booleans or the free catalog's `capabilities` object. */
export function capabilityStates(row) {
  const caps = row && typeof row.capabilities === 'object' ? row.capabilities : null;
  return CAPABILITY_FLAGS.map(([, , title, primaryKey, capKey, onByDefault]) => {
    let value;
    if (caps && capKey in caps) value = caps[capKey];
    else if (row && row[primaryKey] !== undefined) value = row[primaryKey];
    if (value === undefined || value === null) value = onByDefault;
    return { title, on: !!value };
  });
}

/** The capability squares as HTML, for rows rendered from a template string.
 *  `all: true` (default) shows the complete option set — capable squares marked on,
 *  the rest muted; `all: false` shows only the capabilities the model holds. */
export function capabilityFlagsHtml(row, { all = true } = {}) {
  const states = capabilityStates(row);
  return CAPABILITY_FLAGS.map(([symbol], i) => {
    const state = states[i];
    if (!all && !state.on) return '';
    return `<span class="ac-role-flag${state.on ? '' : ' off'}" title="${state.title}">${symbol}</span>`;
  }).join('');
}

export function mountModelTable(host, opts = {}) {
  const adapter = opts.adapter || {};
  // draftSaves: every save writes a page draft, so a save ends its spinner without a check
  // (the page tints drafted rows itself) instead of confirming a live change.
  const SAVED = opts.draftSaves ? 'draft' : true;
  const fetchFn = opts.fetchFn || ((...a) => window.fetch(...a));
  const apiPath = opts.apiPath || ((p) => p);
  const features = opts.features || {};
  const onModelChange = opts.onModelChange || (() => {});
  // MODEL-LEGEND-ALIAS: the usage chart mounted beside this table labels its model
  // series with the same display names these rows render, so the roster is published
  // to it after every load instead of being re-derived inside the chart.
  const onRoster = typeof opts.onRoster === 'function' ? opts.onRoster : null;
  // MODEL-ROW-FOCUS: the usage chart above this table follows the row the user
  // opens, so the widening box answers "what did THIS model cost over time" — the
  // read the removed per-row chart used to give — and falls back to the whole group
  // when no row is open. Fired with the row's model id, or '' to release the filter.
  const onModelFocus = typeof opts.onModelFocus === 'function' ? opts.onModelFocus : null;
  // Whether this agent serves other people (open joining, visitors or the website widget): the
  // bridge sharing warning is then shown more prominently.
  const sharedAgent = () => (typeof opts.sharedAgent === 'function' ? opts.sharedAgent() : opts.sharedAgent) === true;
  const subscriptionScope = opts.subscriptionScope || 'platform';
  // 'user' (default) shows only the current user's usage for each model; 'global'
  // (admin Agent Settings) sums every agent, user, and background task app-wide.
  const usageScope = opts.usageScope || 'user';
  // App-level "Model Catalog" mounts (admin Settings) treat the saved list as a
  // catalog of provider-derived capabilities only. Role assignment is disabled:
  // rows render read-only capability badges instead of a role popover, because
  // roles belong to the agent Config tab, not to the app-global catalog.
  const catalogOnly = opts.catalogOnly === true;
  // The user-facing All Agents catalog is informational. It shares the table
  // renderer but must never expose provider, credential, roster, or role writes.
  const catalogReadOnly = opts.catalogReadOnly === true;
  const userCatalog = opts.userCatalog === true;
  const inlineCatalogAdd = opts.inlineCatalogAdd === true;
  // Providers whose models are picked from an account list (platform roster or saved BYO models), not a credential.
  const LIST_PROVIDERS = new Set(['webagent_catalog', 'my_models']);
  const listProvider = () => LIST_PROVIDERS.has(S.currentProvider);
  const agentLocalRoster = opts.agentLocalRoster === true;
  // PROVIDER-VIEW and PROVIDER-COMPUTERS (see _buildProviderRows): one row per provider, and the
  // caller's paired computers among them where the page can pair and revoke.
  const providerView = opts.providerView === true && !catalogOnly;
  const computersInProviders = providerView && !catalogReadOnly
    && ['bridgeClients', 'pairBridge', 'revokeBridgeClient'].every(name => typeof adapter[name] === 'function');
  let pairing = null; // the setup prompt that "Pair a computer" opens
  let healthPoll = null; // reload timer while any health check is running

  // ── instance state ──
  const S = {
    presets: {},
    providerConfigs: {},        // per-provider remembered single config (key/model/base_url)
    currentProvider: userCatalog ? 'webagent_catalog' : '_custom',
    allModels: [],
    selectedModel: '',
    selectedCapFilters: new Set(), // empty shows every catalog model; keys are capabilities (Text/Vision/Image/Voice/Video), never roster roles
    selCaps: { text: false, vision: false, image: false },
    focusedModel: '',           // MODEL-ROW-FOCUS: model id of the open row a sibling chart is following ('' = none)
    providers: [],              // the saved roster (each gets a _uid)
    roleAssignments: {},        // semantic role -> stable roster entry_id (sole role authority)
    defaultEntryId: '',         // user-catalog default for newly created agents only
    bridgeClients: null,        // the owner's paired computers with their routes (null = not loaded)
    bridgeChoice: { client: '', route: '' }, // BRIDGE-ROUTE-CHOICE: computer + route the model being added runs on
    uid: 0,
  };
  // Sole role authority: `roleAssignments` (semantic role -> roster entry_id).
  // An unassigned role has no target, so a row with a blank entry_id must never
  // match it — without this guard an entry_id-less row would appear to hold
  // every unassigned role.
  const hasRole = (provider, role) => {
    const target = String(S.roleAssignments[role] || '');
    return target !== '' && target === String(provider?.entry_id || '');
  };
  // ── MODEL-NAME-LEVELS ──
  // Every row carries two names. The MODEL NAME is the model's canonical name —
  // the WebAgent Catalog's own alias for a catalog model, the real model id for a
  // BYO row. The DISPLAY NAME is the user's own name layered on top of it, one per
  // scope (this agent's roster row, or the account catalog entry). The display name
  // wins wherever the model is presented; the catalog alias is the fallback; the
  // real model id is the last resort for a BYO row. The real provider and real
  // model id otherwise stay internal (they key the Usage column and per-model meta
  // lookups). This is the ONE place a row resolves its identity.
  const isCatalogRow = (p) => p?.catalog_origin === 'platform';
  const catalogProviderName = () => S.presets?.webagent_catalog?.name || `${brand.name} Catalog`;
  // PROVIDER-DETAILS: a catalog model's provider accounts and usage belong to the app administrator,
  // so only the Model Catalog page itself shows them (tooltip and Over limit flag).
  const showsProviderDetails = (p) => catalogOnly || !isCatalogRow(p);
  // A row's provider as its details name it: catalog rows read as the WebAgent Catalog.
  const rowProviderName = (p) => (isCatalogRow(p) && !showsProviderDetails(p) ? catalogProviderName()
    : p.provider === 'custom' ? customName(p) : (S.presets?.[p.provider]?.name || p.provider || 'custom'));
  // OWN-PROVIDER: only its owner is sent the address, so only they see which one it is.
  const hostOf = (address) => (URL.canParse(address || '') ? new URL(address).host : address || '');
  const customName = (p) => (p.api_style ? `${CUSTOM.name}: ${optionText({ name: hostOf(p.base_url), untested: p.untested })}` : CUSTOM.name);
  const accountsOf = (p) => modelAccounts(p, S.bridgeClients || []);
  // Level 1 — the model name. A catalog row shows the catalog's alias; a BYO row
  // shows its real model id. A blank catalog alias shows the neutral label below
  // rather than ever revealing the real upstream model.
  const catalogModelName = (p) => String(p?.catalog_name ?? p?.display_name ?? '').trim() || `${brand.name} Catalog model`;
  // The Model Catalog page itself shows its own rows' real model ids.
  const modelNameOf = (p) => (isCatalogRow(p) && !catalogOnly ? catalogModelName(p) : (String(p?.model || '').trim() || '—'));
  // Level 2 — the user's own display name, blank when they have set none. A
  // catalog row's rehydration retains the catalog name when the caller set no
  // display name, so a value equal to the model name is not one. BYO rows store
  // only the caller's own value.
  const userDisplayName = (p) => {
    const stored = String(p?.display_name || '').trim();
    return stored === modelNameOf(p) ? '' : stored;
  };
  const rowDisplayName = (p) => userDisplayName(p) || modelNameOf(p) || '—';
  // Every model in an agent's list needs a unique shown name: its display name, or its model
  // name (`fallback`) when it has none. Names compare without case or edge spaces.
  const displayNameConflict = (candidate, except = null, fallback = '') => {
    const typed = String(candidate || '').trim();
    const name = typed || String(fallback || '').trim();
    if (!name) return '';
    const key = name.toLocaleLowerCase();
    const taken = S.providers.some(row => row !== except && rowDisplayName(row).toLocaleLowerCase() === key);
    if (!taken) return '';
    return typed ? `Unique name needed: "${name}" is already taken.` : `Unique name needed: "${name}" is already taken. Add a display name.`;
  };
  // The name the model picked in the add form would show with no display name.
  const pickedModelName = () => {
    if (!S.selectedModel) return '';
    const chosen = S.allModels.find(row => row.id === S.selectedModel) || {};
    const platform = userCatalog && listProvider() && S.currentProvider === 'webagent_catalog';
    return modelNameOf(platform
      ? { catalog_origin: 'platform', catalog_name: chosen.catalog_name || chosen.display_name || '' }
      : { model: S.selectedModel });
  };
  const saveRoster = () => adapter.saveRoster({
    providers: S.providers,
    role_assignments: { ...S.roleAssignments },
    default_entry_id: S.defaultEntryId,
  });
  let fetchDebounce = null, autosaveDebounce = null;
  let modelsBusy = 0;   // >0 while the provider's available-model list is loading (drives the Add spinner)
  let catalogAddBusy = false;
  let modelLoadRevision = 0;
  let pendingSubscriptionRow = null;
  const subscriptionCountdowns = new WeakMap();
  const subscriptionCountdownHandles = new Set();
  const docListeners = [];
  let closeRolesPopover = null;       // closes the one open More popover, if any

  // ── default endpoint helpers (adapter may override any) ──
  async function fetchPresets() {
    if (adapter.loadPresets) return adapter.loadPresets();
    try {
      const r = await fetchFn(apiPath('/admin/settings/providers'));
      return r.ok ? await r.json() : {};
    } catch { return {}; }
  }
  async function fetchModels(args) {
    if (adapter.fetchModels) return adapter.fetchModels(args);
    // Subscription discovery is shared and scoped, including catalog adapters.
    if (args.provider === 'openai_subscription') {
      try {
        const r = await subscriptionRequest('/api/v1/openai-subscription/models');
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        return await r.json();
      } catch (e) { return { models: [], error: e.message }; }
    }
    if (adapter.fetchModels) return adapter.fetchModels(args);
    const params = new URLSearchParams({ provider: args.provider || '' });
    if (args.api_key && args.base_url) { params.set('api_key', args.api_key); params.set('base_url', args.base_url); }
    try {
      const r = await fetchFn(apiPath(`/admin/settings/models?${params.toString()}`));
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      return await r.json();
    } catch (e) { return { error: e.message }; }
  }
  async function fetchModelInfo(model, provider) {
    if (adapter.fetchModelInfo) return adapter.fetchModelInfo(model, provider);
    try {
      const params = new URLSearchParams({ model: model || '', provider: provider || '' });
      const r = await fetchFn(apiPath(`/admin/settings/model-info?${params.toString()}`));
      const d = r.ok ? await r.json() : null;
      return (d && d.info) || {};
    } catch { return {}; }
  }
  async function fetchModelUsage(args) {
    if (adapter.fetchModelUsage) return adapter.fetchModelUsage(args);
    try {
      const params = new URLSearchParams({ model: args.model || '', provider: args.provider || '', scope: usageScope });
      if (args.entry_id) {
        params.set('entry_id', args.entry_id);
        if (args.include_unassigned) params.set('include_unassigned', '1');
      }
      const r = await fetchFn(apiPath(`/admin/settings/model-usage?${params.toString()}`));
      const d = r.ok ? await r.json() : null;
      return (d && !d.error) ? d : null;
    } catch { return null; }
  }

  // ─────────────────────────────────────────────────────────────────────────
  // ── Build the markup (mirrors agent-settings.html's Models block) ──────────
  // ─────────────────────────────────────────────────────────────────────────
  host.innerHTML = '';
  const root = document.createElement('div');
  root.className = 'mt-root grid grid-one';

  // The models already chosen sit in a shared card (`saved`); the table for adding a
  // new one (`table`, the configurator rows) follows it as its own bordered list, so
  // picking a model never reads as part of the chosen list.
  const card = (title, hint) => {
    const el = document.createElement('section');
    // FRAMELESS: opts.frameless leaves the box to the card the page puts the table in.
    el.className = (opts.frameless ? '' : 'card ') + 'mt-card';
    const head = document.createElement('div');
    head.className = 'card-head';
    const text = document.createElement('div');
    text.className = 'mt-card-text';
    const h = document.createElement('h3');
    h.className = 'card-title'; h.textContent = title;
    const p = document.createElement('p');
    p.className = 'card-hint'; p.textContent = hint;
    text.append(h, p); head.append(text);
    // An empty title leaves the heading to the page around the table.
    if (title) el.append(head);
    return el;
  };
  // opts.cardText {savedTitle, saved} replaces the card wording (Account > My models); a
  // savedTitle of '' drops the card heading.
  const cardText = opts.cardText || {};
  const savedCard = card(cardText.savedTitle ?? (catalogOnly ? 'Catalog models' : 'Models'),
    cardText.saved || (catalogOnly ? 'The models in the app catalog. Once published, agents can use them.'
      : 'The models this agent can use. Open a row for its details and roles.'));
  const saved = document.createElement('div');
  saved.className = 'list ac-model-config ac-model-saved-list';
  savedCard.appendChild(saved);
  // MODEL-DETAIL-COLUMNS: opts.detailColumns lists the columns after Usage, each the key of one of the
  // table's own (model-columns.js: 'effort', 'backup', 'leave'...) or a page's {key, label, title, width,
  // value(p, info), edit?(p, save)}, where edit says how pressing the value changes it. Such a table has no
  // details to open: pressing a name renames the model, and pressing its usage shows only that model in
  // the chart above. opts.editable: false makes every cell plain text. The shared data table
  // (web/components/data-table) lays the columns out: side by side where there is room, and otherwise
  // scrolling between Model and More, which stay in place. Their headers are dragged to change the order,
  // which this browser keeps under opts.columnsId.
  const cells = Array.isArray(opts.detailColumns) ? createModelCells({
    editable: opts.editable !== false,
    saved: SAVED,
    refresh: () => refreshColumns(),
    opened: close => { closeRolesPopover = close; },
    nameOf: p => rowDisplayName(p),
    modelOf: p => modelNameOf(p),
    efforts: p => modelEfforts(S.presets?.[p.provider], p.model),
    saveEffort: (p, level, line) => saveRowEffort(p, level, line),
    trackEffort: (p, control) => trackRowEffort(p, control),
    backupsOf: p => (p.aliases || []).filter(id => S.providers.some(row => String(row.entry_id) === id)),
    backupEditor: (p, changed) => aliasEditor(p, 'aliases', changed),
    startsNewAgents: p => S.defaultEntryId !== '' && S.defaultEntryId === String(p.entry_id || ''),
    newAgentsBox: (p, line) => {
      const box = document.createElement('input');
      box.type = 'checkbox'; box.className = 'ac-model-default-check'; box.dataset.entryId = String(p.entry_id || '');
      box.checked = S.defaultEntryId !== '' && S.defaultEntryId === box.dataset.entryId;
      box.setAttribute('aria-label', 'New agents start on ' + rowDisplayName(p));
      wireDefaultCheck(p, box, line);
      return box;
    },
    canResume: p => !!p.entry_id && isBridgeRow(p) && !!p.own_entry,
    resumeSwitch: p => usageResumeSwitch(p),
    leave: (p, onFail) => removeSavedRow(p, onFail),
    canDelete: p => typeof adapter.deleteMyModel === 'function' && !!p.own_entry && !!p.entry_id,
    remove: p => deleteOwnModel(p),
    providerOf: p => rowProviderName(p),
    showsProvider: p => showsProviderDetails(p),
    providerHtml: p => providerDetailsHtml(p),
    accountOf: p => p.credential_email || '',
    runsOn: p => (isBridgeRow(p) && !isCatalogRow(p) ? bridgeRouteText(p).text : ''),
    runsOnWarning: p => (isBridgeRow(p) && !isCatalogRow(p) ? routeWarningBadge(bridgeRouteText(p).route) : null),
    abilitiesOf: p => CAPABILITY_NAMES.filter(([, on]) => on(p)).map(([name]) => name),
    priceOf: (p, info) => {
      if (!isCatalogRow(p)) return [fmtPrice(numericCost(p.reference_cost_input), numericCost(p.reference_cost_output)) || fmtPrice(info.cost_input, info.cost_output)];
      // An agent's copy of a catalog model is priced as the model it was copied from.
      return Promise.resolve(adapter.fetchCatalogRate?.(p.entry_id)).then(rate => rate || (p.catalog_source_id ? adapter.fetchCatalogRate?.(p.catalog_source_id) : null)).then(rate => [fmtRate(rate).replace(' per 1M tokens', ''), fmtRateDetails(rate)]);
    },
  }) : null;
  const detailCols = cells ? opts.detailColumns.map(col => (typeof col === 'string' ? cells.columns[col] : col)).filter(col => col?.key) : [];
  // SPLIT-FOOTER: where the list can scroll sideways, the footer (Add a model, options) is its own
  // box under it, so the list's bar sits right under the rows. Such a table also draws its header,
  // rows and footer to one height, inset and type size, those of the shared data table.
  const splitFooter = detailCols.length > 0 && opts.addToggle === true && !catalogReadOnly;
  const footer = splitFooter ? document.createElement('div') : null;
  if (footer) footer.className = 'list ac-model-config mt-footer';
  const detailCells = new Set();
  // ROW-NOTICE: opts.rowNotice(p) returns what there is to say on a model, a list of {title, lines, error}.
  // It shows as one icon after the model's name, which opens the lines in a tooltip: a red circle with an X
  // when any of them is an error, else an orange hazard triangle.
  const rowNotice = typeof opts.rowNotice === 'function' ? opts.rowNotice : null;
  // MODEL-HEALTH: a model's shared health status gives its badge, reason, backup line and controls.
  const HEALTH_REASON = { quota_exhausted: 'Quota used up', invalid_credentials: 'Key rejected', model_unavailable: 'Model not found', transient: 'Temporary error', catalog_credit: 'Catalog credit used up', administrators_only: 'Not available for this account' };
  // A row whose lock says what opens it needs no health badge saying less.
  const lockSays = p => !!(p.locked && p.health?.credit);
  function healthNotices(p) {
    const h = p && p.health;
    if (!h || h.active || lockSays(p)) return [];
    const title = 'Inactive\u2014' + (HEALTH_REASON[h.reason] || 'Model unavailable');
    const lines = [];
    if (h.reason === 'administrators_only') lines.push('Choose another model for this agent.');
    else if (h.credit) lines.push('Catalog models are not included on this account\u2019s plan or credit.');
    if (p.health.can_clear && !h.credit) lines.push('You can press Clear to make it active again.');
    if (h.backup_in_use) lines.push('backup in use: ' + h.backup_in_use);
    if (h.checking) lines.push('Checking\u2026');
    return [{ title, lines, error: !h.credit }];
  }
  const noticesFor = p => [...(rowNotice ? rowNotice(p) || [] : []), ...healthNotices(p)];
  const HEALTH_REASON_LABEL = HEALTH_REASON;
  const noticeIcons = new Set();
  let dataTable = null, order = null, mover = null;
  if (detailCols.length) {
    saved.classList.add('mt-has-cols');
    const width = new Map([['usage', 64], ...detailCols.map(col => [col.key, Math.max(48, Number(col.width) || 76)])]);
    order = columnOrder(opts.columnsId || 'models', [...width.keys()]);
    const widths = () => { const [first, ...rest] = order.get().map(key => width.get(key)); return { keep: [first], extra: rest }; };
    dataTable = fitDataTable(saved, { lead: 20, min: 200, ...widths(), end: 24, stay: [64] });
    mover = moveColumns(saved, order, next => { arrangeCells(saved, next); dataTable.setWidths(widths()); });
  }
  // Holds the always-visible add-model table; hidden whole on the read-only catalog.
  const addWrap = document.createElement('div');

  // The add-model rows are shared config rows (`cfr-list` / `cfr-row` / `list-control`), so they
  // share the settings pages' label, field width and narrow-width wrapping.
  const table = document.createElement('div');
  table.className = 'list cfr-list ac-model-config';
  table.style.display = 'none';

  // Provider row: the shared dropdown row (createSelectRow). Its <select>
  // (`provSel`) is the single authority: reload() fills its options and every
  // choice fires its `change` event, which the configurator handler answers.
  // The extra classes give it the same label column and control slot as the
  // other add-model rows; the auto-save check sits in that slot.
  const provRow = createSelectRow(table, { title: 'Provider' });
  provRow.row.classList.add('ac-model-cfg-row', 'list-item-static');
  const provSel = provRow.control;
  const provCtrl = provSel.parentElement;
  provCtrl.classList.add('ac-model-cfg-control');
  const provCheck = makeCheck();
  provCtrl.appendChild(provCheck);

  // Base URL row
  const urlRow = document.createElement('div');
  urlRow.className = 'list-row cfr-row ac-model-cfg-row list-item-static';
  urlRow.innerHTML = `<span class="list-text"><span class="list-title">Base URL</span></span>`;
  const urlCtrl = document.createElement('span');
  urlCtrl.className = 'list-control ac-model-cfg-control';
  const urlInput = document.createElement('input');
  urlInput.type = 'text'; urlInput.className = 'ac-input ac-input-sm';
  urlInput.placeholder = 'https://openrouter.ai/api/v1'; urlInput.autocomplete = 'off';
  const urlCheck = makeCheck();
  urlCtrl.appendChild(urlInput); urlCtrl.appendChild(urlCheck);
  urlRow.appendChild(urlCtrl);
  table.appendChild(urlRow);

  // OWN-PROVIDER: the person's own provider has no settings file, so its request format is asked here.
  const styleRow = createSelectRow(table, { title: 'API style', options: [['openai', 'OpenAI'], ['anthropic', 'Claude']], value: 'openai' });
  styleRow.row.classList.add('ac-model-cfg-row', 'list-item-static');
  styleRow.control.parentElement.classList.add('ac-model-cfg-control');
  const customProvider = () => (S.currentProvider === '_custom'
    ? { base_url: urlInput.value.trim().replace(/\/+$/, ''), api_style: styleRow.control.value } : null);
  // The own providers that passed a test since the page opened, or before the server listed them.
  const testedCustom = new Set();

  // API Key row
  const keyRow = document.createElement('div');
  keyRow.className = 'list-row cfr-row ac-model-cfg-row list-item-static';
  keyRow.innerHTML = `<span class="list-text"><span class="list-title">API Key</span></span>`;
  const keyCtrl = document.createElement('span');
  keyCtrl.className = 'list-control ac-model-cfg-control';
  const keyInput = document.createElement('input');
  keyInput.type = 'password'; keyInput.className = 'ac-input ac-input-sm';
  keyInput.placeholder = 'sk-...'; keyInput.autocomplete = 'off';
  keyInput.setAttribute('aria-label', 'API key');
  // Shows or hides the typed API key; it starts hidden so the key is not on screen.
  const keyToggle = document.createElement('button');
  keyToggle.type = 'button'; keyToggle.className = 'btn btn-sm';
  keyToggle.textContent = 'Show'; keyToggle.setAttribute('aria-label', 'Show API key');
  keyToggle.setAttribute('aria-pressed', 'false');
  keyToggle.addEventListener('click', () => {
    const show = keyInput.type === 'password';
    keyInput.type = show ? 'text' : 'password';
    keyToggle.textContent = show ? 'Hide' : 'Show';
    keyToggle.setAttribute('aria-label', (show ? 'Hide' : 'Show') + ' API key');
    keyToggle.setAttribute('aria-pressed', String(show));
  });
  const keyCheck = makeCheck();
  const loadCredentialBtn = document.createElement('button');
  loadCredentialBtn.type = 'button'; loadCredentialBtn.className = 'btn btn-sm';
  loadCredentialBtn.textContent = 'Load'; loadCredentialBtn.title = 'Load a saved credential for this provider';
  const saveCredentialBtn = document.createElement('button');
  saveCredentialBtn.type = 'button'; saveCredentialBtn.className = 'btn btn-sm';
  saveCredentialBtn.textContent = 'Save'; saveCredentialBtn.title = 'Validate a credential before saving it';
  saveCredentialBtn.disabled = true;
  let validatedCredential = '';
  let credentialValidationTimer = null;
  const credentialSaveCheck = makeCheck();
  const credentialLabelInput = document.createElement('input');
  credentialLabelInput.type = 'text'; credentialLabelInput.className = 'ac-input ac-input-sm';
  credentialLabelInput.placeholder = 'Key name'; credentialLabelInput.maxLength = 80; credentialLabelInput.autocomplete = 'off';
  credentialLabelInput.setAttribute('aria-label', 'Saved key display name');
  const credentialSelect = document.createElement('select');
  credentialSelect.className = 'ac-input ac-input-sm'; credentialSelect.setAttribute('aria-label', 'Saved credentials');
  credentialSelect.hidden = true;
  // Bridge providers have no provider-issued key: a link secret is generated here and stays with WebAgent;
  // clients pair with one-time codes from the saved model's details instead.
  const generateLinkBtn = document.createElement('button');
  generateLinkBtn.type = 'button'; generateLinkBtn.className = 'btn btn-sm';
  generateLinkBtn.textContent = 'Generate link'; generateLinkBtn.title = 'Create a new link token for a bridge client';
  generateLinkBtn.hidden = true;
  generateLinkBtn.addEventListener('click', () => {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    // The harness name (bridge://claude -> claude) only labels the token; WebAgent routes by provider.
    const harness = (S.presets[S.currentProvider]?.base_url || '').replace('bridge://', '').replace(/[^a-z0-9]/gi, '');
    keyInput.value = `hbl_${harness || 'bridge'}_` + Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
    keyInput.dispatchEvent(new Event('input', { bubbles: true }));
  });
  keyCtrl.append(keyInput, keyToggle, generateLinkBtn, keyCheck);
  keyRow.appendChild(keyCtrl);
  table.appendChild(keyRow);

  // Bridge providers: the common harness bridge client, served beside this module, answers the calls.
  const bridgeClientRow = document.createElement('div');
  bridgeClientRow.className = 'list-row cfr-row ac-model-cfg-row ac-model-cfg-several list-item-static';
  bridgeClientRow.hidden = true;
  // BRIDGE-ROUTE-CHOICE: the model being added runs on one computer and one of its routes for
  // this provider. Only computers with such a route are offered; a single choice is made for you.
  const bridgeRoutesFor = (client, provider) => (client?.routes || []).filter(r => r.provider === provider);
  const renderBridgeClients = () => {
    if (!isBridgeProvider() || typeof adapter.bridgeClients !== 'function') {
      if (pairing?.element.parentNode === bridgePairSlot) hidePairing();
      refreshAddPairHint();
      return bridgeClientRow.replaceChildren();
    }
    const provider = S.currentProvider;
    const label = document.createElement('span'); label.className = 'list-text';
    label.innerHTML = '<span class="list-title">Runs on</span>';
    const ctrl = document.createElement('span'); ctrl.className = 'list-control ac-model-cfg-control model-bridge-route-pick';
    bridgeClientRow.replaceChildren(label, ctrl);
    if (!S.bridgeClients) { ctrl.append(Object.assign(document.createElement('span'), { className: 'ac-hint', textContent: 'Loading paired computers…' })); return; }
    const clients = S.bridgeClients.filter(c => bridgeRoutesFor(c, provider).length);
    const choice = S.bridgeChoice;
    if (!clients.some(c => c.id === choice.client)) choice.client = clients.length === 1 ? clients[0].id : '';
    const routes = bridgeRoutesFor(clients.find(c => c.id === choice.client), provider);
    if (!routes.some(r => r.id === choice.route)) choice.route = routes.length === 1 ? routes[0].id : '';
    const select = (aria, items, value, onPick) => {
      const el = document.createElement('select'); el.className = 'ac-input ac-input-sm'; el.setAttribute('aria-label', aria);
      el.append(new Option(items.length ? 'Choose…' : 'None available', ''));
      for (const [id, text] of items) el.append(new Option(text, id));
      el.value = value; el.disabled = !items.length;
      el.addEventListener('click', event => event.stopPropagation());
      el.addEventListener('change', () => { onPick(el.value); renderBridgeClients(); });
      return el;
    };
    ctrl.append(
      select('Computer', clients.map(c => [c.id, c.name]), choice.client, id => { choice.client = id; choice.route = ''; }),
      select('Route', routes.map(r => [r.id, routeLabel(r, S.presets)]), choice.route, id => { choice.route = id; }));
    const badge = routeWarningBadge(routes.find(r => r.id === choice.route));
    if (badge) ctrl.append(badge);
    if (!clients.length) {
      const hint = document.createElement('span'); hint.className = 'ac-hint';
      hint.textContent = S.bridgeClients.length ? `No paired computer has a route for ${S.presets[provider]?.name || provider} yet.` : 'No computer is paired yet.';
      if (computersInProviders) {
        // PROVIDER-COMPUTERS: pair right here; the new computer then fills the two lists above.
        const pair = document.createElement('button'); pair.type = 'button'; pair.className = 'mt-add-toggle'; pair.textContent = 'Pair a computer';
        pair.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); showPairing(bridgePairSlot); });
        hint.append(' ', pair);
      } else if (typeof adapter.pairBridge !== 'function' && opts.myModelsHref) {
        const link = document.createElement('a'); link.href = opts.myModelsHref; link.textContent = 'Pair computers in My models';
        hint.append(' ', link);
      }
      ctrl.append(hint);
    }
    refreshAddPairHint();
  };
  // The owner's computers, loaded once; the Paired computers area reloads them after a change.
  async function loadBridgeClients() {
    if (typeof adapter.bridgeClients !== 'function') return;
    const before = S.bridgeClients;
    // A failed refresh keeps the computers already shown.
    try { S.bridgeClients = (await adapter.bridgeClients()).clients || []; } catch { return; }
    // PROVIDER-COMPUTERS: a computer that has just paired ends the setup prompt.
    const paired = before && S.bridgeClients.find(c => !before.some(b => b.id === c.id));
    if (paired && pairing && !pairing.element.hidden) {
      hidePairing(`${paired.name} is paired.` + (paired.routes?.length ? '' : ' Add a route on it to use its models.'));
    }
    renderBridgeClients();
    paintOverLimit();
    refreshProviderRows();
    refreshColumns();
  }
  // PROVIDER-DETAILS: the Over limit flag of every own row, from the limits its computers last reported.
  function paintOverLimit() {
    for (const wrap of saved.querySelectorAll('.ac-saved-injected[data-mt-uid]')) {
      const p = S.providers.find(x => String(x._uid) === wrap.dataset.mtUid);
      const flag = wrap.querySelector('.ac-saved-over');
      if (flag) flag.hidden = !(p && showsProviderDetails(p) && overLimit(accountsOf(p)));
    }
  }
  table.insertBefore(bridgeClientRow, keyRow);
  const bridgePairSlot = document.createElement('div');
  bridgePairSlot.className = 'mt-pair-slot';
  bridgeClientRow.after(bridgePairSlot);

  // Saved-key controls get their own row so the API key input keeps the full width.
  const savedKeyRow = document.createElement('div');
  savedKeyRow.className = 'list-row cfr-row ac-model-cfg-row ac-model-cfg-several list-item-static';
  savedKeyRow.innerHTML = `<span class="list-text"><span class="list-title">Saved key</span></span>`;
  const savedKeyCtrl = document.createElement('span');
  savedKeyCtrl.className = 'list-control ac-model-cfg-control';
  savedKeyCtrl.append(credentialSelect, credentialLabelInput, saveCredentialBtn, loadCredentialBtn, credentialSaveCheck);
  savedKeyRow.appendChild(savedKeyCtrl);
  table.appendChild(savedKeyRow);
  // PROVIDER-TEST: a passed test lifts the provider's "Not tested" mark for everyone.
  const providerTest = createProviderTest({
    state: () => {
      const custom = customProvider();
      return {
        preset: catalogReadOnly ? null : custom ? { ...CUSTOM, untested: !testedCustom.has(JSON.stringify(custom)) } : S.presets?.[S.currentProvider],
        input: { provider: custom ? 'custom' : S.currentProvider, api_key: keyInput.value.trim(), model: S.selectedModel, ...(custom ? { custom } : {}) },
      };
    },
    run: adapter.testProvider,
    onTested: ({ provider, custom }, untested) => {
      if (custom && !untested) testedCustom.add(JSON.stringify(custom));
      const preset = S.presets?.[provider];
      if (!preset) return;
      preset.untested = untested;
      const option = [...provSel.options].find(item => item.value === provider);
      if (option) option.textContent = optionText(preset);
    },
  });
  table.appendChild(providerTest.row);

  // OpenCode Bridge note removed per request.

  // Bridge-sharing warning removed per request.

  // OpenAI subscription account row. Issuing a code never opens a browser;
  // opening OpenAI is a separate, explicit user action.
  const subscriptionRow = document.createElement('div');
  subscriptionRow.className = 'list-row cfr-row ac-model-cfg-row list-item-static';
  subscriptionRow.style.display = 'none';
  subscriptionRow.innerHTML = '<span class="list-text"><span class="list-title">Connection</span></span>';
  const subscriptionCtrl = document.createElement('span');
  subscriptionCtrl.className = 'list-control ac-model-cfg-control';
  subscriptionCtrl.style.cssText = 'align-items:flex-end;flex-direction:column;';
  const subscriptionState = document.createElement('span');
  subscriptionState.className = 'ac-hint ac-subscription-auth';
  subscriptionState.style.margin = '0';
  const subscriptionConnect = document.createElement('button');
  subscriptionConnect.type = 'button';
  subscriptionConnect.className = 'btn btn-primary btn-sm';
  subscriptionConnect.textContent = 'Click to Issue verification code';
  const subscriptionActions = document.createElement('span');
  subscriptionActions.style.cssText = 'display:flex;align-items:center;gap:8px;flex-wrap:wrap;';
  const subscriptionReset = document.createElement('button');
  subscriptionReset.type = 'button';
  subscriptionReset.className = 'btn btn-sm';
  subscriptionReset.textContent = 'Reset connection';
  subscriptionReset.title = 'Clear this agent’s ChatGPT subscription credentials and cancel pending authorization';
  subscriptionActions.appendChild(subscriptionConnect);
  subscriptionActions.appendChild(subscriptionReset);
  subscriptionCtrl.append(subscriptionState, subscriptionActions);
  subscriptionRow.appendChild(subscriptionCtrl);
  table.appendChild(subscriptionRow);
  const displayNameHelp = 'Your own name for this model, shown to users wherever the model appears. '
    + 'Use a friendly name such as Basic or Pro, or rename it for a customer-facing agent. '
    + 'Leave blank to keep the model\'s own name.';


  // Optional nickname for the model row being added. The saved-row details
  // retain their existing editor so the name can also be changed later.
  const displayNameRow = document.createElement('div');
  displayNameRow.className = 'list-row cfr-row ac-model-cfg-row list-item-static';
  displayNameRow.innerHTML = '<span class="list-text"><span class="list-title">Display name</span></span>';
  const displayNameTip = tipBadge(displayNameHelp);
  if (displayNameTip) displayNameRow.querySelector('.list-title').append(' ', displayNameTip);
  const displayNameCtrl = document.createElement('span');
  displayNameCtrl.className = 'list-control ac-model-cfg-control';
  const displayNameInput = document.createElement('input');
  displayNameInput.type = 'text'; displayNameInput.className = 'ac-input ac-input-sm';
  displayNameInput.maxLength = 120;
  displayNameInput.placeholder = 'Optional';
  displayNameInput.autocomplete = 'off';
  displayNameCtrl.appendChild(displayNameInput); displayNameRow.appendChild(displayNameCtrl);
  if (inlineCatalogAdd) displayNameRow.style.display = 'none';
  table.appendChild(displayNameRow);
  // The v3 picker moves this one input into the selected catalog row.
  const inlineNameForm = document.createElement('div');
  inlineNameForm.className = 'ac-model-inline-add';
  const inlineNameLabel = document.createElement('label');
  inlineNameLabel.textContent = 'Display name';
  inlineNameLabel.title = displayNameHelp;
  const inlineAddBtn = document.createElement('button');
  inlineAddBtn.type = 'button';
  inlineAddBtn.className = 'ac-model-inline-plus';
  inlineAddBtn.setAttribute('aria-label', 'Add selected model');
  inlineAddBtn.title = 'Add selected model';
  inlineAddBtn.innerHTML = icon('plus-square', { size: '20px' });
  const inlineNameError = document.createElement('span');
  inlineNameError.className = 'ac-model-inline-error';
  inlineNameError.setAttribute('role', 'status');
  const inlinePairNote = document.createElement('span');
  inlinePairNote.className = 'ac-model-inline-pair';
  inlinePairNote.setAttribute('role', 'status');
  inlinePairNote.hidden = true;
  if (inlineCatalogAdd) inlineNameForm.append(inlineNameLabel, displayNameInput, inlineAddBtn, inlinePairNote, inlineNameError);
  // Default reasoning effort for the model being added, from its provider file.
  // Catalog-adopted models set theirs on the saved row, where the real transport is known.
  let pendingEffort = null;
  const addEffortWrap = document.createElement('div');
  addEffortWrap.className = 'chat-model-list-panel ac-model-effort';
  const addEffort = createEffortSlider({ defaultName: 'Provider default', onCommit: async (level) => { pendingEffort = level; } });
  addEffortWrap.appendChild(addEffort.element);
  addEffortWrap.addEventListener('click', (event) => event.stopPropagation());
  if (inlineCatalogAdd) inlineNameForm.append(addEffortWrap);
  // A manual model ID has no listing to read capabilities from, so the person adding it
  // says what it accepts; the saved entry keeps these like a listed model's.
  const manualCaps = document.createElement('div');
  manualCaps.className = 'ac-model-manual-caps';
  manualCaps.setAttribute('role', 'group');
  manualCaps.setAttribute('aria-label', 'Model capabilities');
  const manualCapsLabel = document.createElement('label');
  manualCapsLabel.textContent = 'Capabilities';
  manualCaps.appendChild(manualCapsLabel);
  const manualCapButtons = [['text', 'Text'], ['vision', 'Vision'], ['image', 'Image'], ['voice', 'Voice'], ['video', 'Video']]
    .map(([key, label]) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'ac-cap-badge ac-model-manual-cap';
      button.textContent = label;
      button.addEventListener('click', (event) => {
        event.stopPropagation();
        S.selCaps = { ...S.selCaps, [key]: !S.selCaps[key] };
        syncManualCaps();
      });
      manualCaps.appendChild(button);
      return [key, button];
    });
  const syncManualCaps = () => manualCapButtons.forEach(([key, button]) => {
    button.classList.toggle('on', !!S.selCaps[key]);
    button.setAttribute('aria-pressed', String(!!S.selCaps[key]));
  });
  manualCaps.hidden = true;
  if (inlineCatalogAdd) inlineNameForm.append(manualCaps);
  const updateAddEffort = () => {
    const { levels, providerDefault } = modelEfforts(S.presets?.[S.currentProvider], S.selectedModel);
    pendingEffort = null;
    addEffortWrap.hidden = !S.selectedModel || !levels.length;
    addEffort.set({ levels, value: null, defaultEffort: providerDefault });
  };
  displayNameInput.addEventListener('click', (event) => event.stopPropagation());
  inlineNameForm.addEventListener('click', (event) => event.stopPropagation());
  const updateInlineNameState = () => {
    const duplicate = displayNameConflict(displayNameInput.value, null, pickedModelName());
    inlineNameError.textContent = duplicate;
    inlineAddBtn.disabled = catalogAddBusy || !!duplicate;
  };
  displayNameInput.addEventListener('input', updateInlineNameState);

  // Model row (search + caps + Add/Clear)
  const modelRow = document.createElement('div');
  modelRow.className = 'list-row ac-model-cfg-row ac-model-cfg-model list-item-static';
  const modelLabel = document.createElement('span');
  modelLabel.className = 'list-text';
  const searchWrap = document.createElement('span');
  searchWrap.className = 'ac-model-search-wrap ac-model-catalog-control';
  const capFilters = document.createElement('div');
  capFilters.className = 'ac-model-cap-filters';
  capFilters.setAttribute('aria-label', 'Filter models by capability');
  // The chips are CAPABILITIES — Text / Vision / Image / Voice / Video — never
  // roster roles. A text model can serve several roles at once (Text /
  // System), so those role names are neither chips nor result badges
  // here. Selecting several chips narrows the catalog to models that have ALL.
  const MODEL_CAPABILITY_FILTERS = [
    { key: 'decision', label: 'Decision', matches: (m) => !!m.decision_capable },
    { key: 'text',   label: 'Text',   matches: (m) => m.text_capable !== false },
    { key: 'vision', label: 'Vision', matches: (m) => !!m.vision_capable },
    { key: 'image',  label: 'Image',  matches: (m) => !!m.image_capable },
    { key: 'voice',  label: 'Voice',  matches: (m) => !!m.voice_capable },
    { key: 'video',  label: 'Video',  matches: (m) => !!m.video_capable },
  ];
  const capFilterByKey = new Map(MODEL_CAPABILITY_FILTERS.map((cap) => [cap.key, cap]));
  MODEL_CAPABILITY_FILTERS.forEach((cap) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ac-model-cap-filter';
    button.textContent = cap.label;
    button.setAttribute('aria-pressed', 'false');
    button.addEventListener('click', () => {
      const active = S.selectedCapFilters.has(cap.key);
      if (active) S.selectedCapFilters.delete(cap.key);
      else S.selectedCapFilters.add(cap.key);
      button.classList.toggle('active', !active);
      button.setAttribute('aria-pressed', String(!active));
      renderModelDropdown(modelSearch.value.toLowerCase());
    });
    capFilters.appendChild(button);
  });
  const modelSearch = document.createElement('input');
  modelSearch.type = 'search'; modelSearch.className = 'ac-input ac-input-sm';
  modelSearch.placeholder = 'Select or search by model name…'; modelSearch.autocomplete = 'off';
  modelSearch.name = 'model-catalog-query';
  modelSearch.setAttribute('aria-label', 'Filter models by name');
  // This field follows an API-key input, which can make browser/password-manager
  // heuristics misclassify it as a username field. It is only a catalog search.
  modelSearch.setAttribute('data-lpignore', 'true');
  modelSearch.setAttribute('data-1p-ignore', 'true');
  modelSearch.setAttribute('data-bwignore', 'true');
  modelSearch.setAttribute('data-form-type', 'other');
  modelSearch.setAttribute('spellcheck', 'false');
  // The model picker is a persistent, in-page catalog panel directly below the
  // search field. Unlike the Provider menu, it stays in the search wrapper,
  // never portals to the document body, and is always visible while this form is.
  const modelDd = document.createElement('div');
  modelDd.className = 'ac-model-results-panel';
  const modelSearchField = document.createElement('span');
  modelSearchField.className = 'ac-model-search-field';
  modelSearchField.appendChild(modelSearch);
  searchWrap.append(capFilters, modelSearchField, modelDd);
  const modelBar = document.createElement('div');
  modelBar.className = 'ac-model-cfg-modelbar';
  const capsEl = document.createElement('span');
  capsEl.className = 'ac-model-caps';
  const addControl = document.createElement('span');
  addControl.className = 'ac-model-cfg-control ac-model-add-control';
  const addBtn = document.createElement('button');
  addBtn.className = 'btn btn-primary btn-sm'; addBtn.textContent = 'Add';
  const freeBtn = document.createElement('button');
  freeBtn.type = 'button'; freeBtn.className = 'btn btn-sm';
  freeBtn.textContent = 'OpenRouter Free (Auto)';
  freeBtn.title = 'Add an F-number alias routed by OpenRouter to its current free model pool.';
  // Hide synchronously for catalog mounts; renderSubscriptionAuth keeps this
  // invariant during later provider changes.
  if (userCatalog) freeBtn.style.display = 'none';
  const clearBtn = document.createElement('button');
  clearBtn.className = 'btn btn-sm'; clearBtn.textContent = 'Clear';
  const modelCheck = makeCheck();
  addControl.appendChild(addBtn); addControl.appendChild(freeBtn); addControl.appendChild(clearBtn); addControl.appendChild(modelCheck);
  if (inlineCatalogAdd) addControl.hidden = true;
  modelBar.appendChild(capsEl); modelBar.appendChild(addControl);
  modelLabel.appendChild(searchWrap); modelLabel.appendChild(modelBar);
  modelRow.appendChild(modelLabel);
  table.appendChild(modelRow);

  // Advanced / + action row
  const advRow = document.createElement('div');
  advRow.className = 'list-item'; advRow.dataset.role = 'mt-advanced-row';
  const advHead = document.createElement('div');
  advHead.className = 'list-row ac-model-advanced-head';
  const advActions = document.createElement('span');
  advActions.className = 'ac-model-row-actions';
  const advToggle = document.createElement('button');
  advToggle.type = 'button'; advToggle.className = 'ac-model-icon-btn';
  advToggle.title = 'Advanced options'; advToggle.setAttribute('aria-label', 'Advanced options');
  advToggle.innerHTML = `<i data-lucide="sliders-horizontal" class="lucide-icon" style="width:16px;height:16px;"></i>`;
  // Spinner beside the Add button while the provider's available-model list loads
  // (the one genuinely slow fetch — it powers the "Search models…" box). Hidden
  // until it carries `.loading`.
  const addSpin = document.createElement('span');
  addSpin.className = 'ac-model-add-spinner'; addSpin.setAttribute('aria-hidden', 'true');
  addControl.prepend(addSpin);
  advActions.appendChild(advToggle);
  advHead.appendChild(advActions);
  const advBody = document.createElement('div');
  advBody.className = 'list-body';
  advRow.appendChild(advHead); advRow.appendChild(advBody);

  // Advanced body content: caller extras only (parallel model racing removed —
  // the agent runs a single default model, switchable per-chat by the user).
  if (typeof opts.advancedExtra === 'function') opts.advancedExtra(advBody);
  const savedCredentialsSection = document.createElement('div');
  savedCredentialsSection.className = 'list-item ac-saved-credentials';
  const savedCredentialsHead = document.createElement('div');
  savedCredentialsHead.className = 'list-row';
  savedCredentialsHead.innerHTML = '<span class="list-text"><span class="list-title">Saved credentials</span><span class="list-hint">API keys and connected subscriptions saved in this model table’s vault.</span></span>';
  const savedCredentialsBody = document.createElement('div');
  savedCredentialsBody.className = 'list-body';
  savedCredentialsSection.append(savedCredentialsHead, savedCredentialsBody);
  advBody.appendChild(savedCredentialsSection);

  // ── Skeleton placeholder — shown while saved-models data loads ────────────
  // Mimics the saved-models header + 3 phantom rows with sk-shimmer so the user
  // sees structure (not just the Advanced/+ buttons) during the async fetch.
  const GRID = detailCols.length ? 'var(--dt-main) var(--dt-last)' : '20px minmax(0, 1fr) 38px 20px';
  const skelRoot = document.createElement('div');
  skelRoot.className = 'ac-model-skeleton';
  skelRoot.style.display = 'none';
  // Header
  const skelHead = document.createElement('div');
  skelHead.className = 'list-row ac-saved-head ac-saved-row datatable-row';
  skelHead.style.gridTemplateColumns = GRID;
  skelHead.innerHTML = '<span></span><span class="list-text"><span class="ac-saved-th">Model</span></span>'
    + '<span class="ac-saved-th ac-saved-usage-th">Usage</span>'
    + (detailCols.length ? '<span></span>' : '<span class="ac-saved-cap ac-saved-th" style="font-size:10px;font-weight:700;letter-spacing:0.4px;color:var(--fg-3);">More</span>');
  skelRoot.appendChild(skelHead);
  // Phantom rows — variable-width shimmer lines for model names, a short line for
  // the flags, stacked short lines for usage, and a line for the More button.
  const SKEL_NAMES = ['gpt-4o', 'claude-sonnet-4', 'claude-3-haiku'];
  for (let i = 0; i < 3; i++) {
    const row = document.createElement('div');
    row.className = 'list-row ac-saved-row datatable-row';
    row.style.gridTemplateColumns = GRID;
    const nmSpan = 50 + Math.round((SKEL_NAMES[i].length / 14) * 40);
    row.innerHTML = '<span></span>'
      + `<span class="list-text"><span class="sk-shimmer sk-line" style="width:${nmSpan}%"></span></span>`
      + '<span class="ac-saved-usage" style="display:flex;flex-direction:column;align-items:flex-end;gap:4px">'
      + '<span class="sk-shimmer sk-line" style="width:70%;height:8px"></span>'
      + '<span class="sk-shimmer sk-line" style="width:55%;height:8px"></span>'
      + '<span class="sk-shimmer sk-line" style="width:40%;height:8px"></span></span>'
      + '<span class="ac-saved-cap"><span class="sk-shimmer sk-line" style="width:18px;height:12px"></span></span>';
    skelRoot.appendChild(row);
  }
  saved.appendChild(skelRoot);

  (footer || saved).appendChild(advRow);
  // What the saved rows go in front of; null puts them at the end of the list.
  const listEnd = footer ? null : advRow;
  if (catalogReadOnly) {
    // Keep the hidden configurator as the insertion anchor for saved rows, but
    // remove every authoring affordance from the user-facing catalog surface.
    table.querySelectorAll('.ac-model-cfg-row').forEach(row => {
      row.hidden = true;
      // `.list-row { display:flex }` is intentionally high-specificity in
      // shared CSS, so the HTML hidden attribute alone is not sufficient here.
      row.style.display = 'none';
    });
    advRow.hidden = true;
    advRow.style.display = 'none';
    addWrap.hidden = true;
  }
  addWrap.appendChild(table);
  root.append(savedCard, addWrap);
  if (detailCols.length && !(opts.addToggle === true && !catalogReadOnly)) savedCard.classList.add('datatable', 'has-lead', 'mt-table');

  // ADD-TOGGLE: opts.addToggle (the agent Models page) puts "Add a model" at the left of the
  // table's footer. The models list and the add panel share one box (`mt-unified`): the panel
  // slides open below the footer and closes back into it. With no models the list hides and the
  // box holds the panel alone. The first model added shows the list above the still open panel;
  // a page that loads with models starts with the panel closed.
  const addToggle = opts.addToggle === true && !catalogReadOnly;
  // PROVIDER-COMPUTERS: with the Providers view on, the caller's paired computers are listed there
  // (_buildProviderRows) instead of in an area above the table, and "Pair a computer" joins the
  // table's footer while that view shows. The setup prompt opens below the footer, or below the
  // add panel's "Runs on" when pressed there.
  const pairToggleBtn = document.createElement('button');
  pairToggleBtn.type = 'button'; pairToggleBtn.className = 'mt-add-toggle mt-pair-toggle'; pairToggleBtn.textContent = 'Pair a computer';
  const footerPairSlot = document.createElement('div');
  footerPairSlot.className = 'mt-pair-slot';
  function syncPairToggle() {
    const open = !pairing.element.hidden && pairing.element.parentNode === footerPairSlot;
    pairToggleBtn.textContent = open ? 'Hide pairing' : 'Pair a computer';
    pairToggleBtn.setAttribute('aria-expanded', String(open));
  }
  async function showPairing(slot) {
    slot.append(pairing.element);
    pairToggleBtn.disabled = true;
    await pairing.start();
    pairToggleBtn.disabled = false;
    syncPairToggle();
  }
  function hidePairing(text = '') { pairing.finish(text); syncPairToggle(); }
  if (computersInProviders) {
    pairing = createPairingPrompt({ pair: () => adapter.pairBridge() }, { onWait: () => loadBridgeClients() });
    syncPairToggle();
    pairToggleBtn.addEventListener('click', event => {
      requestTouchVibration(event);
      if (pairing.element.hidden || pairing.element.parentNode !== footerPairSlot) showPairing(footerPairSlot);
      else hidePairing();
    });
    advHead.prepend(pairToggleBtn);
    advHead.after(footerPairSlot);
  }
  let addOpen = false, addCount = null, unjoinTimer = null;
  const addToggleBtn = document.createElement('button');
  addToggleBtn.type = 'button'; addToggleBtn.className = 'mt-add-toggle';
  const unified = document.createElement('div');
  unified.className = 'mt-unified' + (opts.frameless ? ' mt-frameless' : '');
  const addInner = document.createElement('div');
  addInner.className = 'mt-add-slide-inner';
  // Opens or closes the panel; `animate` false jumps straight there (first load, no models).
  function setAddOpen(open, animate = true) {
    addOpen = open;
    addWrap.classList.toggle('mt-add-instant', !animate);
    addWrap.classList.remove('is-settled');
    addWrap.classList.toggle('is-open', open);
    unified.classList.toggle('is-open', open);
    // The two parts stay joined (square where they meet) until the panel has finished closing.
    if (open || !animate) unified.classList.toggle('is-joined', open);
    else {
      // A close with no animation to wait for (reduced motion, or a missed transition end) still unjoins.
      clearTimeout(unjoinTimer);
      unjoinTimer = setTimeout(() => { if (!addOpen) unified.classList.remove('is-joined'); }, motion().closeMs + 200);
    }
    addWrap.inert = !open;
    addWrap.setAttribute('aria-hidden', String(!open));
    // Once fully open the panel may overflow its box (the model search list drops below it).
    if (open && !animate) addWrap.classList.add('is-settled');
    if (!animate) requestAnimationFrame(() => addWrap.classList.remove('mt-add-instant'));
    addToggleBtn.textContent = open ? 'Hide new model panel' : 'Add a model';
    addToggleBtn.setAttribute('aria-expanded', String(open));
  }
  function syncAddToggle() {
    if (!addToggle) return;
    const count = S.providers.length;
    saved.style.display = count ? '' : 'none';
    if (footer) footer.style.display = saved.style.display;
    unified.classList.toggle('mt-add-only', !count);
    if (!count) setAddOpen(true, addCount !== null && addOpen === false);
    else if (addCount === null) setAddOpen(false, false);
    addCount = count;
  }
  if (addToggle) {
    addToggleBtn.addEventListener('click', (event) => { requestTouchVibration(event); setAddOpen(!addOpen); });
    addWrap.addEventListener('transitionend', (event) => {
      if (event.target !== addWrap || event.propertyName !== 'grid-template-rows') return;
      if (addOpen) addWrap.classList.add('is-settled');
      else unified.classList.remove('is-joined');
    });
    advHead.prepend(addToggleBtn);
    addWrap.classList.add('mt-add-slide');
    addInner.appendChild(table);
    addWrap.appendChild(addInner);
    savedCard.insertBefore(unified, saved);
    unified.classList.toggle('mt-split', splitFooter);
    if (detailCols.length) unified.classList.add('datatable', 'has-lead', 'mt-table');
    unified.append(saved, ...(footer ? [footer] : []), addWrap);
    setAddOpen(false, false);
  }

  // Status line lives INSIDE the table (as a footer row of the .list) so it
  // reads as part of the model table and hides together with it while loading —
  // never floats as orphan text above/below a not-yet-visible table.
  const statusEl = document.createElement('div');
  statusEl.className = 'ac-status ac-model-cfg-status'; statusEl.style.cssText = 'display:none;padding:8px 14px;';
  table.appendChild(statusEl);

  host.appendChild(root);
  // BRIDGE-COMPUTERS: pages that own computers (Model Catalog, My models) pair and list them here;
  // other pages load them for the route picker and the Providers view.
  const bridgeComputers = !computersInProviders && typeof adapter.pairBridge === 'function' && typeof adapter.bridgeClients === 'function'
    ? mountBridgeComputers(root.insertBefore(document.createElement('div'), root.firstChild), {
      clients: () => adapter.bridgeClients(), pair: () => adapter.pairBridge(), revoke: id => adapter.revokeBridgeClient(id),
    }, { presets: () => S.presets, onChange: clients => { S.bridgeClients = clients; renderBridgeClients(); paintOverLimit(); } })
    : null;
  if (!bridgeComputers) loadBridgeClients();

  if (window.lucide && advRow.querySelector('[data-lucide]:not(.lucide)')) {
    try { window.lucide.createIcons({ nodes: Array.from(advRow.querySelectorAll('[data-lucide]:not(.lucide)')) }); } catch {}
  }

  // ─────────────────────────────────────────────────────────────────────────
  // ── Behaviour ──────────────────────────────────────────────────────────────
  // ─────────────────────────────────────────────────────────────────────────
  function setModelStatus(text, ok) {
    // No dedicated status line in the configurator; reuse the caps area's title.
    modelSearch.title = text || '';
    if (text) { statusEl.textContent = text; statusEl.style.display = 'block'; statusEl.style.color = ok ? 'var(--success)' : 'var(--fg-3)'; }
    else { statusEl.style.display = 'none'; }
  }

  function renderDetectedCaps(m) {
    if (!m) { capsEl.innerHTML = ''; return; }
    // Detected CAPABILITIES only — never roster roles. One text model can serve
    // several roles, so no Text/System badge belongs in this strip.
    const caps = [
      ['Decision', !!m.decision_capable],
      ['Text', m.text_capable !== false],
      ['Vision', !!m.vision_capable],
      ['Image', !!m.image_capable],
      ['Voice', !!m.voice_capable],
      ['Video', !!m.video_capable],
    ];
    capsEl.innerHTML = caps.map(([label, on]) => `<span class="ac-cap-badge ${on ? 'on' : 'off'}">${label}</span>`).join('');
  }

  function renderModelDropdown(filter) {
    providerTest.refresh();
    modelDd.innerHTML = '';
    const manualRow = inlineCatalogAdd && opts.manualModelEntry && !listProvider()
      && !isSubscriptionProvider() && !!S.currentProvider;
    const manualId = manualRow ? modelSearch.value.trim() : '';
    if (!S.allModels.length && !manualRow) {
      modelDd.innerHTML = '<div class="ac-model-results-empty">Models will appear here when available.</div>';
      return;
    }
    const selectedCaps = [...S.selectedCapFilters]
      .map((key) => capFilterByKey.get(key))
      .filter(Boolean);
    const filtered = S.allModels.filter((m) => {
      const matchesText = !filter || m.id.toLowerCase().includes(filter) || (m.name || '').toLowerCase().includes(filter);
      return matchesText && selectedCaps.every((cap) => cap.matches(m));
    });
    // Always offer a model the list does not have: its ID is the search text, and the
    // person adding it sets its capabilities. Capability chips never hide this row.
    if (manualRow && !S.allModels.some(m => m.id.toLowerCase() === manualId.toLowerCase())) {
      filtered.unshift({id:manualId,name:'Manual model ID',text_capable:true,manual:true});
    }
    if (!filtered.length) {
      modelDd.innerHTML = '<div class="ac-model-results-empty">No models match your search.</div>';
      return;
    }
    filtered.forEach(m => {
      const item = document.createElement('div');
      item.className = 'ac-model-item';
      if (inlineCatalogAdd) item.classList.add('ac-model-item-selectable');
      if (m.id && m.id === S.selectedModel) item.style.background = 'rgba(var(--brand-rgb),0.12)';
      const isPlatformCatalogModel = m.catalog_origin === 'platform';
      const ctx = fmtContext(m.context);
      const out = (typeof m.max_output === 'number') ? 'out ' + fmtContext(m.max_output).replace(' ctx', '') : '';
      const price = isPlatformCatalogModel ? fmtRate(m.rate) : fmtPrice(m.cost_input, m.cost_output);
      // Provider files mark models usable on the harness's free plan (`free`).
      const free = m.free ? 'limited free usage' : '';
      const badges = [ctx, out, price, free].filter(Boolean).map(t => `<span class="ac-model-badge">${esc(t)}</span>`).join('');
      // MODEL-CATALOG-IDENTITY: catalog items are labelled by the catalog name only —
      // never the real "provider / model" string.
      const visibleModelName = m.manual && !m.id ? 'Manual model ID'
        : isPlatformCatalogModel
        ? (m.display_name || `${brand.name} Catalog model`)
        : (listProvider() ? (m.name || m.id) : m.id);
      // List-provider ids are opaque (platform:/byo:), so their rows show the saved name only.
      const secondaryModelName = m.manual
        ? (m.id ? 'Manual model ID' : 'Type the provider’s model ID in the search box, then choose this row')
        : isPlatformCatalogModel || listProvider() ? '' : (m.name || '');
      const capBadges = m.manual ? '' : [
        ['Decision', !!m.decision_capable],
        ['Text', m.text_capable !== false],
        ['Vision', !!m.vision_capable],
        ['Image', !!m.image_capable],
        ['Voice', !!m.voice_capable],
        ['Video', !!m.video_capable],
      ].filter(([, capable]) => capable)
        .map(([label]) => `<span class="ac-cap-badge on" style="font-size:9px;">${label}</span>`)
        .join('');
      item.innerHTML = `<div class="ac-model-item-row"><span style="font-weight:500;">${esc(visibleModelName)}</span>`
        + (secondaryModelName ? `<span style="color:var(--fg-3);font-size:11px;margin-left:6px;">${esc(secondaryModelName)}</span>` : '')
        + `</div>`
        + (badges ? `<div class="ac-model-item-badges">${badges}</div>` : '')
        + `<div class="ac-model-item-caps">${capBadges}</div>`;
      if (m.locked) item.firstElementChild.append(lockedBadge(m.locked));
      if (S.currentProvider === 'my_models' && adapter.deleteMyModel && !catalogReadOnly) {
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'btn btn-sm ac-model-item-delete';
        remove.textContent = 'Delete from My Models';
        remove.style.color = 'var(--danger)';
        remove.addEventListener('click', async (event) => {
          event.stopPropagation();
          if (!await confirmDeleteModel(visibleModelName)) return;
          remove.disabled = true;
          try {
            await adapter.deleteMyModel(m.id);
            if (S.selectedModel === m.id) S.selectedModel = '';
            await reload();
            // Reload reopens the configured provider; return to the list the user was editing.
            provSel.value = 'my_models';
            provSel.dispatchEvent(new Event('change'));
            setModelStatus(`Deleted ${visibleModelName} from My Models.`, true);
          } catch (error) {
            remove.disabled = false;
            setModelStatus(error.message || 'Could not delete the model.');
          }
        });
        item.querySelector('.ac-model-item-caps').after(remove);
      }
      if (inlineCatalogAdd) {
        item.tabIndex = catalogReadOnly ? -1 : 0;
        item.setAttribute('role', 'group');
        item.setAttribute('aria-label', visibleModelName);
        const choose = () => {
          if (catalogReadOnly || catalogAddBusy) return;
          if (m.locked) { setModelStatus(`${visibleModelName}: ${m.locked.toLowerCase().replace('plus', 'Plus')}.`); return; }
          if (m.manual && !m.id) {
            setModelStatus('Type the model ID in the search box first.');
            modelSearch.focus();
            return;
          }
          S.selectedModel = S.selectedModel === m.id ? '' : m.id;
          displayNameInput.value = '';
          updateAddEffort();
          S.selCaps = { text: m.text_capable !== false, vision: !!m.vision_capable, image: !!m.image_capable, voice: !!m.voice_capable, video: !!m.video_capable };
          manualCaps.hidden = !m.manual;
          syncManualCaps();
          setModelStatus('');
          renderModelDropdown(modelSearch.value.toLowerCase());
          if (S.selectedModel) displayNameInput.focus();
        };
        item.addEventListener('click', choose);
        item.addEventListener('keydown', (event) => {
          if (event.target === item && (event.key === 'Enter' || event.key === ' ')) {
            event.preventDefault();
            choose();
          }
        });
        if (m.id && S.selectedModel === m.id && !catalogReadOnly) {
          item.firstElementChild.after(inlineNameForm);
          updateInlineNameState();
        }
      } else {
        item.addEventListener('click', () => {
          S.selectedModel = m.id; modelSearch.value = isPlatformCatalogModel ? visibleModelName : (m.name || visibleModelName);
          S.selCaps = { text: m.text_capable !== false, vision: !!m.vision_capable, image: !!m.image_capable, voice: !!m.voice_capable, video: !!m.video_capable };
          renderDetectedCaps(m);
          setModelStatus(`Selected: ${visibleModelName}`, true);
          autosaveSingle(modelCheck);
          renderSubscriptionAuth();
          renderModelDropdown(modelSearch.value.toLowerCase());
        });
      }
      modelDd.appendChild(item);
    });
  }

  // Show the in-flight provider-model fetch beside the Add button (counter-based so
  // overlapping debounced calls don't clear the spinner early).
  function setAddBusy(on) {
    modelsBusy = Math.max(0, modelsBusy + (on ? 1 : -1));
    addSpin.classList.toggle('loading', modelsBusy > 0);
  }
  function isSubscriptionProvider() {
    return S.currentProvider === 'openai_subscription';
  }
  // Every bridge provider (Claude, OpenCode, Kilo, ...) shares one form: its preset base URL is bridge://<harness>.
  function isBridgeProvider() {
    return (S.presets[S.currentProvider]?.base_url || '').startsWith('bridge://');
  }
  // ADD-PAIR-HINT: a bridge model needs a paired computer and route. The row's +
  // says what is missing only when pressed (no computer, no route for the provider, none chosen); any
  // change to the clients or the choice clears that notice. An unloaded list blocks
  // nothing, so a slow fetch never shows a false warning.
  function bridgeAddBlocker() {
    const loaded = S.bridgeClients;
    if (!isBridgeProvider() || typeof adapter.bridgeClients !== 'function' || !loaded) return '';
    if (!loaded.length) return 'Pair a computer first';
    if (!loaded.some(c => bridgeRoutesFor(c, S.currentProvider).length)) {
      return `Add a route for ${S.presets[S.currentProvider]?.name || S.currentProvider} first`;
    }
    return S.bridgeChoice.client && S.bridgeChoice.route ? '' : 'Choose a computer and route first';
  }
  function refreshAddPairHint() {
    if (!bridgeAddBlocker()) inlinePairNote.hidden = true;
  }
  // Local models are reached through the server's relay (base URL relay://...), which holds their keys.
  function isRelayProvider() {
    return (S.presets[S.currentProvider]?.base_url || '').startsWith('relay://');
  }
  async function subscriptionRequest(path, entryId = '', options = {}) {
    const joiner = path.includes('?') ? '&' : '?';
    const rowPath = entryId
      ? `${path}${joiner}entry_id=${encodeURIComponent(entryId)}`
      : path;
    if (adapter.subscriptionRequest) return adapter.subscriptionRequest(rowPath, options);
    const scopeJoiner = rowPath.includes('?') ? '&' : '?';
    return fetchFn(apiPath(`${rowPath}${scopeJoiner}scope=${encodeURIComponent(subscriptionScope)}`), options);
  }
  function clearSubscriptionCountdown(target) {
    const timer = subscriptionCountdowns.get(target);
    if (timer) {
      clearInterval(timer);
      subscriptionCountdownHandles.delete(timer);
    }
    subscriptionCountdowns.delete(target);
  }
  function renderSubscriptionAuthorization(target, data, {
    onCheck = async () => {},
    onReset = async () => {},
    onExpire = async () => {},
  } = {}) {
    clearSubscriptionCountdown(target);
    target.textContent = '';

    const codeLine = document.createElement('span');
    codeLine.style.cssText = 'display:flex;align-items:center;gap:6px;flex-wrap:wrap;';
    const code = document.createElement('span');
    code.textContent = data.user_code;
    code.title = 'Copy verification code';
    code.tabIndex = 0;
    code.setAttribute('role', 'button');
    code.setAttribute('aria-label', 'Copy verification code ' + data.user_code);
    code.style.cssText = 'font-family:var(--font-mono,monospace);font-weight:600;cursor:pointer;user-select:all;';
    const copy = document.createElement('button');
    copy.type = 'button';
    copy.title = 'Copy verification code';
    copy.setAttribute('aria-label', 'Copy verification code');
    copy.style.cssText = 'border:0;background:none;padding:0;display:inline-flex;align-items:center;color:var(--fg-3);cursor:pointer;';
    copy.innerHTML = '<i data-lucide="copy" style="width:15px;height:15px;"></i>';
    const countdown = document.createElement('span');
    countdown.className = 'ac-hint';
    countdown.style.margin = '0';

    const copyCode = async () => {
      try {
        await copyText(data.user_code);
        countdown.textContent = 'Copied';
      } catch {
        countdown.textContent = 'Copy failed';
      }
    };
    code.addEventListener('click', copyCode);
    code.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        copyCode();
      }
    });
    copy.addEventListener('click', copyCode);
    codeLine.append(code, copy, countdown);

    const open = document.createElement('a');
    open.href = data.verification_url;
    open.target = '_blank';
    open.rel = 'noopener noreferrer';
    open.textContent = 'Open Verification page and paste code';

    const actions = document.createElement('span');
    actions.style.cssText = 'display:flex;gap:8px;flex-wrap:wrap;';
    const check = document.createElement('button');
    check.type = 'button';
    check.className = 'btn btn-primary btn-sm';
    check.textContent = 'Check Authorization';
    const reset = document.createElement('button');
    reset.type = 'button';
    reset.className = 'btn btn-sm';
    reset.textContent = 'Reset';
    check.addEventListener('click', async () => {
      check.disabled = true;
      try { await onCheck(); } finally { check.disabled = false; }
    });
    reset.addEventListener('click', async () => {
      reset.disabled = true;
      try { await onReset(); } finally { reset.disabled = false; }
    });
    actions.append(check, reset);
    target.append(codeLine, open, actions);

    if (window.lucide) {
      try { window.lucide.createIcons({ nodes: Array.from(target.querySelectorAll('[data-lucide]:not(.lucide)')) }); } catch {}
    }

    const ttlSeconds = Math.max(1, Number(data.expires_in_seconds) || 900);
    const expiresAt = Number(data.expires_at) > 0
      ? Number(data.expires_at) * 1000
      : Date.now() + (ttlSeconds * 1000);
    let expired = false;
    const tick = () => {
      const remaining = Math.max(0, Math.ceil((expiresAt - Date.now()) / 1000));
      if (!remaining) {
        if (expired) return;
        expired = true;
        clearSubscriptionCountdown(target);
        Promise.resolve(onExpire()).catch(() => {});
        return;
      }
      const minutes = Math.floor(remaining / 60);
      const seconds = String(remaining % 60).padStart(2, '0');
      countdown.textContent = 'Use within ' + minutes + ':' + seconds;
    };
    tick();
    const timer = setInterval(tick, 1000);
    subscriptionCountdowns.set(target, timer);
    subscriptionCountdownHandles.add(timer);
  }
  function matchingSubscriptionRow() {
    if (pendingSubscriptionRow) return pendingSubscriptionRow;
    const rows = S.providers.filter(row => row.provider === 'openai_subscription');
    if (S.selectedModel) {
      const matches = rows.filter(row => row.model === S.selectedModel);
      if (matches.length) return matches[matches.length - 1];
    }
    return rows.find(row => row.credential_configured) || null;
  }
  let subscriptionVerification = null;
  let subscriptionCheckBusy = false;
  let subscriptionLoginBusy = false;
  let subscriptionDestroyed = false;
  function activeSubscriptionVerification(row = matchingSubscriptionRow()) {
    return row?.entry_id && subscriptionVerification?.entry_id === row.entry_id
      ? subscriptionVerification
      : null;
  }
  function renderSubscriptionAuth(message = '') {
    // OpenRouter Free is an App → Model Catalog authoring shortcut. It must not
    // appear in the user's Available models flow, regardless of provider.
    if (userCatalog) freeBtn.style.display = 'none';
    if (userCatalog && listProvider()) {
      [urlRow, styleRow.row, keyRow, bridgeClientRow, savedKeyRow, subscriptionRow].forEach(row => { row.hidden = true; row.style.display = 'none'; });
      return;
    }
    if (!userCatalog) freeBtn.style.display = '';
    if (catalogReadOnly) {
      // This helper is also called after the initial catalog hide pass. Keep it
      // from restoring Base URL/API Key while reconciling subscription state.
      [urlRow, styleRow.row, keyRow, bridgeClientRow, savedKeyRow, subscriptionRow].forEach(row => { row.hidden = true; row.style.display = 'none'; });
      return;
    }
    const subscription = isSubscriptionProvider();
    // Reuse the API row's credential controls, feedback, and picker in the
    // subscription row; the OAuth secret stays entirely server-side.
    const credentialHost = subscription ? subscriptionActions : savedKeyCtrl;
    [credentialSelect, credentialLabelInput, saveCredentialBtn, loadCredentialBtn, credentialSaveCheck].forEach(control => credentialHost.appendChild(control));
    // Subscription credentials are saved under a fixed name; only API keys take a display name.
    credentialLabelInput.hidden = subscription;
    // API keys and bridge links are saved to the user's own vault and load on any agent they manage.
    const vaultName = !subscription ? 'your personal' : subscriptionScope === 'agent' ? "this agent's" : subscriptionScope === 'platform' ? "the app's" : 'your personal';
    saveCredentialBtn.title = `Save this validated credential to ${vaultName} vault`;
    updateCredentialSaveState();
    [urlRow, styleRow.row, keyRow, savedKeyRow, subscriptionRow].forEach(row => { row.hidden = false; });
    // A bridge's base URL is fixed by its provider; its key is the generated link token.
    const bridge = isBridgeProvider();
    bridgeClientRow.hidden = !bridge;
    // The read-only and catalog paths above hide it with display:none too; restore it here.
    bridgeClientRow.style.display = bridge ? '' : 'none';
    keyRow.querySelector('.list-title').textContent = bridge ? 'Link token' : 'API Key';
    const keyless = subscription || bridge || isRelayProvider();
    urlRow.style.display = keyless ? 'none' : '';
    styleRow.row.style.display = customProvider() ? '' : 'none';
    keyRow.style.display = keyless ? 'none' : '';
    // No named-key library on this page (for example the admin Model Catalog): hide the row.
    savedKeyRow.style.display = keyless || !adapter.listCredentials ? 'none' : '';
    subscriptionRow.style.display = subscription ? '' : 'none';
    if (!subscription) {
      clearSubscriptionCountdown(subscriptionState);
      return;
    }
    const row = matchingSubscriptionRow();
    const verification = activeSubscriptionVerification(row);
    const connected = !!row?.credential_configured;
    const email = row?.credential_email || '';
    subscriptionReset.style.display = adapter.resetSubscriptionCredentials && !verification ? '' : 'none';
    subscriptionConnect.disabled = false;
    if (verification) {
      subscriptionConnect.style.display = 'none';
      renderSubscriptionAuthorization(subscriptionState, verification, {
        onCheck: () => refreshSubscriptionAccount(row),
        onReset: () => resetSubscriptionCredentials(),
        onExpire: () => resetSubscriptionLogin(row, { expired: true }),
      });
      return;
    }
    clearSubscriptionCountdown(subscriptionState);
    subscriptionConnect.style.display = '';
    subscriptionConnect.textContent = connected
      ? 'Use other account'
      : 'Retry verification code';
    const connectedLabel = connected
      ? 'Connected to ' + (email || 'ChatGPT account')
        + (row.credential_plan_type ? ' (' + row.credential_plan_type + ')' : '')
      : '';
    subscriptionState.textContent = [connectedLabel, message].filter(Boolean).join(' · ');
  }
  async function refreshSubscriptionAccount(row = matchingSubscriptionRow()) {
    if (subscriptionCheckBusy || subscriptionDestroyed) return;
    if (!row?.entry_id) {
      renderSubscriptionAuth('Issue a verification code first.');
      return;
    }
    subscriptionCheckBusy = true;
    try {
      const response = await subscriptionRequest(
        '/api/v1/openai-subscription/auth/status', row.entry_id,
      );
      const state = response && await response.json().catch(() => ({}));
      if (!response || !response.ok) throw new Error(state.detail || 'Could not check authorization.');
      if (subscriptionDestroyed || row !== matchingSubscriptionRow() || !isSubscriptionProvider()) return;
      row.credential_configured = !!state.chatgpt_authorized;
      row.credential_email = state?.account?.email || '';
      row.credential_plan_type = state?.plan_type || '';
      if (row.credential_configured) {
        subscriptionVerification = null;
        await loadModels();
        setModelStatus('');
        renderSaved();
      } else {
        setModelStatus(state.detail || 'Authorization is not complete yet.');
      }
      if (row.credential_configured) renderSubscriptionAuth();
    } catch (error) {
      setModelStatus(error?.message || 'Could not check authorization.');
    } finally {
      subscriptionCheckBusy = false;
    }
  }
  async function resetSubscriptionLogin(row = matchingSubscriptionRow(), { expired = false } = {}) {
    if (!row?.entry_id) {
      subscriptionVerification = null;
      renderSubscriptionAuth();
      return;
    }
    try {
      const response = await subscriptionRequest(
        '/api/v1/openai-subscription/login/reset', row.entry_id, { method: 'POST' },
      );
      const data = response && await response.json().catch(() => ({}));
      if (!response || (!response.ok && response.status !== 404)) {
        throw new Error(data.detail || 'Could not reset authorization.');
      }
      if (pendingSubscriptionRow?.entry_id === row.entry_id
          && !S.providers.some(item => item.entry_id === row.entry_id)) {
        pendingSubscriptionRow = null;
      }
      subscriptionVerification = null;
      renderSubscriptionAuth(expired ? 'Verification code expired.' : '');
    } catch (error) {
      renderSubscriptionAuth(error?.message || 'Could not reset authorization.');
    }
  }
  async function resetSubscriptionCredentials() {
    if (!adapter.resetSubscriptionCredentials) return;
    subscriptionReset.disabled = true;
    try {
      const cleared = new Set(await adapter.resetSubscriptionCredentials());
      for (const row of S.providers) {
        if (!cleared.has(row.connection_id)) continue;
        row.credential_configured = false;
        row.credential_email = '';
        row.credential_plan_type = '';
      }
      pendingSubscriptionRow = null;
      subscriptionVerification = null;
      renderSaved();
      await loadModels();
      renderSubscriptionAuth('ChatGPT connection reset. Use Retry verification code to reconnect.');
    } catch (error) {
      renderSubscriptionAuth(error?.message || 'Could not reset connection.');
      setModelStatus(error?.message || 'Could not reset connection.');
    } finally {
      subscriptionReset.disabled = false;
    }
  }
  subscriptionReset.addEventListener('click', resetSubscriptionCredentials);
  async function startSubscriptionLogin() {
    if (subscriptionLoginBusy || subscriptionDestroyed) return;
    subscriptionLoginBusy = true;
    subscriptionConnect.disabled = true;
    subscriptionConnect.style.display = 'none';
    subscriptionState.textContent = 'Issuing verification code…';
    try {
      // The add form always authorizes a fresh connection. A matching model
      // name in the saved roster must never rotate that connection's credential.
      let row = pendingSubscriptionRow;
      const response = await subscriptionRequest(
        '/api/v1/openai-subscription/login/start', row?.entry_id || '', { method: 'POST' },
      );
      const data = response && await response.json().catch(() => ({}));
      if (!response || !response.ok) throw new Error(data.detail || 'Could not issue verification code.');
      if (!data.entry_id || !data.verification_url || !data.user_code) {
        throw new Error('Device authorization details were missing');
      }
      if (!row) {
        pendingSubscriptionRow = {
          entry_id: data.entry_id,
          provider: 'openai_subscription',
          auth_mode: 'chatgpt',
          credential_scope: subscriptionScope,
          credential_configured: false,
          credential_email: '',
          credential_plan_type: '',
        };
        row = pendingSubscriptionRow;
      }
      subscriptionVerification = { ...data, entry_id: row.entry_id };
      renderSubscriptionAuth();
    } catch (error) {
      renderSubscriptionAuth(error?.message || 'Authorization failed');
    } finally {
      subscriptionLoginBusy = false;
      subscriptionConnect.disabled = false;
    }
  }
  subscriptionConnect.addEventListener('click', startSubscriptionLogin);
  async function loadModels() {
    const revision = ++modelLoadRevision;
    const provider = currentCredentialProvider(), custom = customProvider();
    const key = keyInput.value.trim();
    const base = urlInput.value.trim() || S.presets[S.currentProvider]?.base_url || '';
    const platformCatalog = userCatalog && listProvider();
    if (!isSubscriptionProvider() && !platformCatalog && !isRelayProvider() && provider !== 'deepseek' && !key) {
      setModelStatus('Enter an API key to see available models.');
      S.allModels = [];
      renderModelDropdown(modelSearch.value.toLowerCase());
      return;
    }
    if (custom && !custom.base_url) {
      setModelStatus('Enter a base URL to see available models.');
      return;
    }
    setModelStatus('Loading models…');
    setAddBusy(true);
    try {
      const data = await fetchModels({ provider, api_key: key, base_url: base, ...custom,
        entry_id: isSubscriptionProvider() ? matchingSubscriptionRow()?.entry_id : undefined });
      if (revision !== modelLoadRevision) return;
      if (!data || data.error) {
        setModelStatus(data && data.error === 'No API key configured' ? 'Enter an API key to see available models.' : `Error: ${(data && data.error) || 'failed'}`);
        S.allModels = [];
        renderModelDropdown(modelSearch.value.toLowerCase());
        return;
      }
      S.allModels = data.models || [];
      const open = S.allModels.filter(m => !m.locked).length;
      setModelStatus(data.preview
        ? (data.preview_message || 'Current GPT-6 models. Connect ChatGPT to confirm account access.')
        : open ? (open + ' models available. Type to filter.')
        : S.allModels.length ? S.allModels[0].locked + ' to use these models.'
        : isSubscriptionProvider() ? 'No models available for this ChatGPT account.' : 'No models available.');
      if (S.selectedModel) {
        const sel = S.allModels.find(m => m.id === S.selectedModel);
        if (sel) { S.selCaps = { text: sel.text_capable !== false, vision: !!sel.vision_capable, image: !!sel.image_capable, voice: !!sel.voice_capable, video: !!sel.video_capable }; renderDetectedCaps(sel); }
      }
      renderModelDropdown(modelSearch.value.toLowerCase());
    } catch (error) {
      if (revision !== modelLoadRevision) return;
      S.allModels = [];
      setModelStatus(error?.message || 'Could not load models');
      renderModelDropdown(modelSearch.value.toLowerCase());
    } finally {
      setAddBusy(false);
    }
  }
  function scheduleFetch() { clearTimeout(fetchDebounce); fetchDebounce = setTimeout(loadModels, 500); }

  // Remember the configurator's current single config under its provider key.
  function rememberProvider(key) {
    if (!key || key === '_custom') return;
    S.providerConfigs[key] = { api_key: keyInput.value || '', model: S.selectedModel, base_url: urlInput.value.trim() || '' };
  }

  // Auto-save the configurator (provider/url/key/model + detected caps) as the
  // single "default" config. Debounced; flashes `checkEl` on confirm.
  function autosaveSingle(checkEl) {
    rememberProvider(S.currentProvider);
    if (!adapter.saveSingle) return;
    const single = {
      provider: S.currentProvider === '_custom' ? 'custom' : S.currentProvider,
      auth_mode: isSubscriptionProvider() ? 'chatgpt' : 'api_key',
      base_url: urlInput.value.trim(),
      api_key: keyInput.value.trim(),
      model: S.selectedModel || '',
      providers: S.providerConfigs,
      text_capable: S.selCaps.text, vision_capable: S.selCaps.vision,
      image_capable: S.selCaps.image,
      voice_capable: S.selCaps.voice,
    };
    if (!single.api_key && !isSubscriptionProvider()) return; // nothing persistable yet
    if (isSubscriptionProvider() && !single.model) return;
    markSaving(checkEl);
    Promise.resolve(adapter.saveSingle(single))
      .then(() => flashCheck(checkEl, SAVED))
      .catch(e => flashCheck(checkEl, false, e.message));
  }
  function scheduleAutosave(checkEl) { clearTimeout(autosaveDebounce); autosaveDebounce = setTimeout(() => autosaveSingle(checkEl), 700); }

  async function credentialResponse(response) {
    const data = response && await response.json().catch(() => ({}));
    if (!response || !response.ok) throw new Error(data?.detail?.message || data?.detail || `HTTP ${response?.status || 0}`);
    return data;
  }
  async function listSavedCredentials() {
    if (adapter.listCredentials) return adapter.listCredentials();
    return credentialResponse(await subscriptionRequest('/api/v1/entitlements/me/model-credentials'));
  }
  async function loadSavedCredential(label) {
    if (adapter.loadCredential) return adapter.loadCredential(label);
    return credentialResponse(await subscriptionRequest(`/api/v1/entitlements/me/model-credentials/${encodeURIComponent(label)}`));
  }
  async function saveSavedCredential(payload) {
    if (adapter.saveCredential) return adapter.saveCredential(payload);
    return credentialResponse(await subscriptionRequest('/api/v1/entitlements/me/model-credentials', '', {
      method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload),
    }));
  }
  async function deleteSavedCredential(label) {
    if (adapter.deleteCredential) return adapter.deleteCredential(label);
    return credentialResponse(await subscriptionRequest(`/api/v1/entitlements/me/model-credentials/${encodeURIComponent(label)}`, '', { method: 'DELETE' }));
  }
  const currentCredentialProvider = () => S.currentProvider === '_custom' ? 'custom' : S.currentProvider;
  async function renderSavedCredentials() {
    savedCredentialsBody.replaceChildren();
    const loading = document.createElement('span'); loading.className = 'ac-hint'; loading.textContent = 'Loading saved credentials…';
    savedCredentialsBody.appendChild(loading);
    let credentials = [];
    try {
      const data = await listSavedCredentials();
      credentials = Array.isArray(data?.credentials) ? data.credentials : [];
    } catch (error) {
      loading.textContent = `Unable to load saved credentials: ${error.message || 'request failed'}`;
      return [];
    }
    savedCredentialsBody.replaceChildren();
    if (!credentials.length) {
      const empty = document.createElement('span'); empty.className = 'ac-hint'; empty.textContent = 'No saved credentials yet.';
      savedCredentialsBody.appendChild(empty);
      return credentials;
    }
    credentials.forEach((credential) => {
      const row = document.createElement('div');
      row.className = 'list-row list-item-static';
      const label = document.createElement('span'); label.className = 'list-text';
      const name = document.createElement('span'); name.className = 'list-title'; name.textContent = credential.label || 'Unnamed credential';
      const details = document.createElement('span'); details.className = 'list-hint';
      if (credential.kind === 'subscription') {
        details.textContent = `ChatGPT subscription${credential.credential_email ? ` · ${credential.credential_email}` : ''}${credential.credential_plan_type ? ` · ${credential.credential_plan_type}` : ''}${credential.credential_configured ? ' · Connected' : ' · Not connected'}`;
      } else {
        details.textContent = `${credential.provider || 'Provider'}${credential.base_url ? ` · ${credential.base_url}` : ''}${credential.credential_suffix ? ` · ••••${credential.credential_suffix}` : ''}`;
      }
      label.append(name, details); row.appendChild(label);
      if (credential.kind === 'api_key') {
        const remove = document.createElement('button'); remove.type = 'button'; remove.className = 'btn btn-sm'; remove.textContent = 'Remove';
        remove.addEventListener('click', async () => {
          if (!await confirmDialog({ title: `Remove the saved credential “${credential.label}”?`, approveLabel: 'Remove', danger: true })) return;
          remove.disabled = true;
          try { await deleteSavedCredential(credential.label); await renderSavedCredentials(); setModelStatus('Saved credential removed.', true); }
          catch (error) { setModelStatus(error.message || 'Could not remove credential.'); remove.disabled = false; }
        });
        row.appendChild(remove);
      }
      savedCredentialsBody.appendChild(row);
    });
    return credentials;
  }
  // quiet: offered automatically on provider selection, so stay hidden and silent when empty.
  async function showCredentialPicker(options = {}) {
    const quiet = options.quiet === true;
    const provider = currentCredentialProvider();
    if (!provider || LIST_PROVIDERS.has(provider)) {
      if (!quiet) setModelStatus('Select a provider to load its saved credentials.');
      return;
    }
    loadCredentialBtn.disabled = true;
    try {
      const data = isSubscriptionProvider()
        ? await credentialResponse(await subscriptionRequest('/api/v1/openai-subscription/credentials'))
        : await listSavedCredentials();
      const kind = isSubscriptionProvider() ? 'subscription' : 'api_key';
      const matches = (Array.isArray(data?.credentials) ? data.credentials : []).filter((credential) => credential.kind === kind && credential.provider === provider);
      if (quiet && (!matches.length || provider !== currentCredentialProvider())) return;
      credentialSelect.replaceChildren();
      const placeholder = document.createElement('option'); placeholder.value = ''; placeholder.textContent = matches.length ? 'Use a saved key or enter a new one…' : `No saved ${provider} credentials`;
      credentialSelect.appendChild(placeholder);
      matches.forEach((credential) => {
        const option = document.createElement('option'); option.value = credential.label;
        option.textContent = `${credential.label}${credential.api_style ? ` (${hostOf(credential.base_url)})` : ''}${credential.credential_email ? ` (${credential.credential_email})` : ''}${credential.credential_suffix ? ` (••••${credential.credential_suffix})` : ''}`;
        credentialSelect.appendChild(option);
      });
      credentialSelect.hidden = false;
      if (!matches.length) setModelStatus(`No saved credentials for ${provider}.`);
      else if (!quiet) credentialSelect.focus();
    } catch (error) { if (!quiet) setModelStatus(error.message || 'Could not load saved credentials.'); }
    finally { loadCredentialBtn.disabled = false; }
  }
  async function applySavedCredential(label) {
    if (!label) return;
    credentialSelect.disabled = true;
    try {
      if (isSubscriptionProvider()) {
        const data = await credentialResponse(await subscriptionRequest(
          '/api/v1/openai-subscription/credentials/load', '', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ label }),
          },
        ));
        if (!data.entry_id || !data.credential?.credential_configured) throw new Error('Saved subscription is unavailable.');
        pendingSubscriptionRow = {
          entry_id: data.entry_id, provider: 'openai_subscription', auth_mode: 'chatgpt',
          credential_scope: subscriptionScope, credential_configured: true,
          credential_email: data.credential.credential_email || '',
          credential_plan_type: data.credential.credential_plan_type || '',
        };
        subscriptionVerification = null;
        credentialSelect.hidden = true; credentialSelect.value = '';
        renderSubscriptionAuth();
        setModelStatus(`Loaded saved credential “${data.credential.label}”.`, true);
        await loadModels();
        return;
      }
      const data = await loadSavedCredential(label);
      const credential = data?.credential || {};
      if (!data?.api_key) throw new Error('Saved credential is unavailable.');
      keyInput.value = data.api_key;
      credentialLabelInput.value = credential.label || '';
      if (credential.base_url) urlInput.value = credential.base_url;
      if (credential.api_style) styleRow.control.value = credential.api_style;
      credentialSelect.hidden = true; credentialSelect.value = '';
      keyInput.dispatchEvent(new Event('input', { bubbles: true }));
      if (credential.base_url) urlInput.dispatchEvent(new Event('input', { bubbles: true }));
      setModelStatus(`Loaded saved credential “${credential.label}”.`, true);
    } catch (error) { setModelStatus(error.message || 'Could not load saved credential.'); }
    finally { credentialSelect.disabled = false; }
  }
  function pulseAdvancedCredential() {
    clearTimeout(advToggle._credentialPulseT);
    advToggle.classList.remove('ac-model-credential-pulse');
    // Restart the animation when a user saves again before its previous cue ends.
    void advToggle.offsetWidth;
    advToggle.classList.add('ac-model-credential-pulse');
    advToggle._credentialPulseT = setTimeout(() => advToggle.classList.remove('ac-model-credential-pulse'), 1800);
  }
  function credentialFingerprint() {
    return JSON.stringify([S.currentProvider, urlInput.value.trim(), styleRow.control.value, keyInput.value.trim()]);
  }
  function updateCredentialSaveState() {
    saveCredentialBtn.disabled = isSubscriptionProvider()
      ? !matchingSubscriptionRow()?.credential_configured || !!activeSubscriptionVerification()
      : !keyInput.value.trim() || !urlInput.value.trim() || validatedCredential !== credentialFingerprint();
  }
  function scheduleCredentialValidation() {
    validatedCredential = '';
    updateCredentialSaveState();
    clearTimeout(credentialValidationTimer);
    if (isSubscriptionProvider() || !keyInput.value.trim() || !urlInput.value.trim()) return;
    const fingerprint = credentialFingerprint();
    credentialValidationTimer = setTimeout(async () => {
      try {
        const data = await credentialResponse(await subscriptionRequest(
          '/api/v1/entitlements/me/model-credentials/validate', '', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              label: 'Credential validation', provider: currentCredentialProvider(),
              base_url: urlInput.value.trim(), ...customProvider(), api_key: keyInput.value.trim(),
            }),
          },
        ));
        if (data.validated && credentialFingerprint() === fingerprint) validatedCredential = fingerprint;
      } catch (_) { /* Save remains disabled until this exact credential validates. */ }
      if (credentialFingerprint() === fingerprint) updateCredentialSaveState();
    }, 500);
  }

  async function saveCurrentSubscriptionCredential() {
    const row = matchingSubscriptionRow();
    if (!row?.entry_id || !row.credential_configured || activeSubscriptionVerification(row)) return setModelStatus('Connect and validate the subscription before saving its credential.');
    const label = `${S.presets[S.currentProvider]?.name || 'ChatGPT Subscription'} credential`;
    saveCredentialBtn.disabled = true;
    try {
      const data = await credentialResponse(await subscriptionRequest(
        '/api/v1/openai-subscription/credentials/save', row.entry_id, {
          method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ label }),
        },
      ));
      flashCheck(credentialSaveCheck, SAVED);
      pulseAdvancedCredential();
      setModelStatus(`Saved credential “${data?.credential?.label || label}”.`, true);
      if (advRow.classList.contains('expanded')) await renderSavedCredentials();
    } catch (error) {
      row.credential_configured = false;
      renderSubscriptionAuth();
      setModelStatus(error.message || 'Could not save subscription credential.');
    }
    finally { updateCredentialSaveState(); }
  }

  async function saveCurrentCredential() {
    if (isSubscriptionProvider()) return saveCurrentSubscriptionCredential();
    const apiKey = keyInput.value.trim();
    const provider = currentCredentialProvider();
    if (!apiKey || validatedCredential !== credentialFingerprint()) return setModelStatus('Enter and validate the provider credential before saving.');
    if (!provider || LIST_PROVIDERS.has(provider) || isSubscriptionProvider()) return setModelStatus('Select an API-key provider before saving.');
    const label = credentialLabelInput.value.trim() || `${provider === 'custom' ? hostOf(urlInput.value.trim()) : S.presets[provider]?.name || provider} key`;
    saveCredentialBtn.disabled = true;
    try {
      const data = await saveSavedCredential({ label, provider, base_url: urlInput.value.trim(), ...customProvider(), api_key: apiKey });
      flashCheck(credentialSaveCheck, SAVED);
      pulseAdvancedCredential();
      setModelStatus(`Saved credential “${data?.credential?.label || label}”.`, true);
      if (advRow.classList.contains('expanded')) await renderSavedCredentials();
    } catch (error) {
      scheduleCredentialValidation();
      setModelStatus(error.message || 'Could not save credential.');
    }
    finally { updateCredentialSaveState(); }
  }

  // ── Saved-models (roster) rendering ──
  // readOnly rows are inherited app-default models (shown for reference on the
  // per-agent table): their capability boxes are disabled and they carry no
  // delete control.
  function capCell(capable, checked, title, onChange, readOnly) {
    const cell = document.createElement('span');
    cell.className = 'ac-saved-cap';
    cell.addEventListener('click', e => e.stopPropagation());
    const cb = document.createElement('input');
    cb.type = 'checkbox'; cb.checked = capable && checked; cb.title = title;
    cb.style.cssText = 'width:15px;height:15px;accent-color:var(--accent);cursor:pointer;';
    // A model that doesn't support this capability (or an inherited app-default row)
    // shows the box GREYED + disabled rather than an empty slot, so every column
    // reads as a real (just locked) control.
    if (!capable) { cb.disabled = true; cb.checked = false; cb.style.cursor = 'default'; cb.style.opacity = '0.4'; cb.title = title + ' (not supported by this model)'; }
    else if (readOnly) { cb.disabled = true; cb.style.cursor = 'default'; cb.style.opacity = '0.4'; cb.title = title + ' (app default — read-only)'; }
    else cb.addEventListener('change', () => onChange(cb.checked, cb));
    cell.appendChild(cb); return cell;
  }
  function usageLine(title, extraClass) {
    const line = document.createElement('span'); line.className = 'ac-saved-usage-line' + (extraClass ? ' ' + extraClass : ''); line.title = title;
    const val = document.createElement('span'); val.className = 'ac-saved-usage-v'; val.textContent = '—';
    line.appendChild(val); return { line, val };
  }
  // USAGE-CELL: a row's usage cell is its total tokens, a bar for its share of
  // the busiest row's tokens, and its cost. The input/output split stays in the
  // row's details.
  function usageCellParts() {
    const cell = document.createElement('span'); cell.className = 'ac-saved-usage';
    const tokens = usageLine('Total tokens (input + output)', 'ac-saved-usage-tokens');
    const bar = document.createElement('span'); bar.className = 'ac-saved-usage-bar'; bar.setAttribute('aria-hidden', 'true');
    bar.appendChild(document.createElement('i'));
    const cost = usageLine('Total cost', 'ac-saved-usage-cost');
    cell.append(tokens.line, bar, cost.line);
    return { cell, stat: { tokens: tokens.val, cost: cost.val } };
  }
  function refreshUsageBars() {
    const cells = [...(saved?.querySelectorAll('.ac-saved-usage[data-tokens]') || [])];
    const max = Math.max(0, ...cells.map(cell => Number(cell.dataset.tokens) || 0));
    cells.forEach(cell => {
      const share = max > 0 ? (Number(cell.dataset.tokens) || 0) / max : 0;
      const fill = cell.querySelector('.ac-saved-usage-bar i');
      if (fill) fill.style.width = `${(share * 100).toFixed(1)}%`;
    });
  }
  // Canonical cost string: prefer the published-price total_cost_usd (computed
  // per call at its own model's rate, summed across chat + background), falling
  // back to the provider-billed cents only when no USD figure is present.
  // A catalog model's cost is the app's own, so the server says it only to administrators: not "$0".
  function fmtUsageCost(u, hidden = false) {
    const usd = u && typeof u.total_cost_usd === 'number' && u.total_cost_usd > 0
      ? u.total_cost_usd
      : ((u && u.total_cost_cents) || 0) / 100;
    if (!usd) return hidden ? '—' : '$0';
    if (usd < 0.01) return `$${usd.toFixed(4)}`;
    return `$${usd.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
  }
  // Build one role toggle row inside the floating popover: label + capability checkbox.
  // Mirrors the look of the session-dropdown more-menu info rows.
  // `locked` disables the checkbox; `lockHint` explains WHY it's locked (or, for
  // an editable inherited row, what editing it does).
  // The default roles: role key, title, list marker, toggle tooltip, capability the model needs,
  // and whether the default may be left empty (only the Decision default).
  const DEFAULT_ROLES = [
    ['standard', 'Modes default', '★', 'Modes without their own model run on this model. Mark another model to move it.', 'text', false],
    ['system_default', 'System default', '⚙', 'System tasks and compaction without their own model run on this model, and the critical guard when no Decision default is set. Mark another model to move it.', 'text', false],
    ['decision_default', 'Decision default', '◆', 'Decision jobs (the critical guard and Scout) without their own model run on this model. Optional.', 'decision', true],
  ];
  const roleCapable = (p, cap) => cap === 'decision' ? !!p.decision_capable : p.text_capable !== false;
  // #384: when one model holds both the Modes and System defaults and the roster has other text
  // models, name the cheapest of them as a possible System default. Only a suggestion: no role
  // changes. Prices are the provider's published price (v3 rows carry no own price).
  async function suggestCheaperSystemDefault() {
    const id = String(S.roleAssignments.system_default || '');
    if (!id || id !== String(S.roleAssignments.standard || '')) return;
    const text = S.providers.filter(row => row.text_capable !== false && row.entry_id);
    const current = text.find(row => String(row.entry_id) === id);
    if (!current || text.length < 2) return;
    const price = async (row) => {
      const key = `${row.provider || ''}|${row.model || ''}`;
      try { metaCache[key] ??= await fetchModelInfo(row.model, row.provider); } catch { return null; }
      const meta = metaCache[key] || {};
      return typeof meta.cost_input === 'number' ? meta.cost_input + (meta.cost_output || 0) : null;
    };
    const currentPrice = await price(current);
    if (currentPrice == null) return;
    let best = null, bestPrice = currentPrice;
    for (const row of text) {
      if (row === current) continue;
      const rowPrice = await price(row);
      if (rowPrice != null && rowPrice < bestPrice) { best = row; bestPrice = rowPrice; }
    }
    if (!best) return;
    setModelStatus(`${current.display_name || current.model} serves both Modes and System tasks. ${best.display_name || best.model} costs less: mark it System default to run system tasks and compaction on it.`);
  }
  function _buildRoleToggle(parent, capable, checked, label, tooltip, onChange, locked, lockHint, incapableHint) {
    const row = document.createElement('div'); row.className = 'ac-saved-role-row';
    const lbl = document.createElement('span'); lbl.className = 'ac-saved-role-label';
    lbl.textContent = label;
    const cb = document.createElement('input');
    cb.type = 'checkbox'; cb.checked = capable && checked; cb.title = tooltip;
    cb.style.cssText = 'width:15px;height:15px;accent-color:var(--accent);cursor:pointer;flex-shrink:0;';
    if (!capable) { cb.disabled = true; cb.checked = false; cb.style.cursor = 'default'; cb.style.opacity = '0.4'; cb.title = tooltip + ' (' + (incapableHint || 'not supported by this model') + ')'; }
    else if (locked) { cb.disabled = true; cb.style.cursor = 'default'; cb.style.opacity = '0.4'; cb.title = tooltip + (lockHint || ' (app default — read-only)'); }
    else cb.addEventListener('change', () => onChange(cb.checked, cb));
    row.appendChild(lbl); row.appendChild(cb);
    parent.appendChild(row);
  }

  // usagePending holds the request in flight, so a row re-rendered before its answer
  // arrives waits for it instead of asking again.
  const usageCache = {}, usagePending = {}, metaCache = {};
  // A model can appear as BOTH an inherited (app-wide) row and the agent's own
  // row. Those are separate usage calculations — the inherited row reports the
  // app-wide total, the own row reports just this agent's spend — so the cache
  // key (and the fetch) are scoped by `inherited` to keep them apart.
  // MODEL-ROW-USAGE: identity is the saved row's entry_id, NOT provider+model.
  // The same model can be saved twice with different credentials / effort /
  // injected prompts, and each row must accrue its own tokens and cost. A row
  // with no persisted entry_id (still unsaved) falls back to provider+model —
  // it has no identity to split on yet.
  function _usageKey(p, inherited) {
    const id = String(p?.entry_id || '');
    const scope = inherited ? 'inh' : 'own';
    return id
      ? `usage|${scope}|id|${id}`
      : `usage|${scope}|mp|${p?.provider || ''}|${p?.model || ''}`;
  }
  async function fillUsage(p, stat, inherited) {
    const k = _usageKey(p, inherited);
    if (!usageCache[k]) {
      // Rows written before entry_id existed carry no row identity. Fold those
      // legacy events in only when this is the ONLY roster row for the model —
      // with two same-model rows the unassigned bucket would be double-counted.
      const sameModel = (S.providers || []).filter(row =>
        String(row.provider || '') === String(p.provider || '')
        && String(row.model || '') === String(p.model || ''));
      const includeUnassigned = !!p.entry_id && sameModel.length <= 1;
      let pending = usagePending[k];
      if (!pending) {
        pending = usagePending[k] = fetchModelUsage({
          model: p.model, provider: p.provider, entry_id: p.entry_id || '',
          inherited: !!inherited, include_unassigned: includeUnassigned,
        });
        pending.finally(() => { if (usagePending[k] === pending) delete usagePending[k]; }).catch(() => {});
      }
      const d = await pending;
      if (d) usageCache[k] = d;
    }
    const u = usageCache[k] || {};
    if (u.total_input_tokens != null && stat) {
      const inT = u.total_input_tokens || 0, outT = u.total_output_tokens || 0;
      if (stat.tokens) {
        stat.tokens.textContent = fmtTokens(inT + outT);
        stat.tokens.parentElement.title = `${fmtTokens(inT)} input · ${fmtTokens(outT)} output tokens`;
        const cell = stat.tokens.closest('.ac-saved-usage');
        if (cell) { cell.dataset.tokens = String(inT + outT); refreshUsageBars(); }
      }
      if (stat.cost) stat.cost.textContent = fmtUsageCost(u, isCatalogRow(p) && !catalogOnly);
    }
  }

  // Saved rows are rebuilt when their role-based sort order changes. Keep their
  // stable _uid positions so those rebuilds can use a FLIP-style transition:
  // existing rows slide to their new slots while a newly added row fades in.
  // The advanced action row is included because it moves with the list length.
  const SAVED_MOTION_MS = 220;
  function _savedMotionEnabled() {
    return typeof window !== 'undefined'
      && typeof window.matchMedia === 'function'
      && !window.matchMedia('(prefers-reduced-motion: reduce)').matches
      && typeof advRow.animate === 'function';
  }
  function _savedMotionNodes() {
    return [
      ...saved.querySelectorAll('.ac-saved-injected[data-mt-uid]'),
      advRow,
    ];
  }
  function _savedMotionKey(node) {
    return node === advRow ? '__advanced__' : String(node.dataset.mtUid || '');
  }
  function _snapshotSavedLayout() {
    const positions = new Map();
    _savedMotionNodes().forEach(node => positions.set(_savedMotionKey(node), node.getBoundingClientRect()));
    return positions;
  }
  function _animateSavedLayout(before, enteringUids = []) {
    if (!_savedMotionEnabled()) return;
    const entering = new Set(enteringUids.map(String));
    _savedMotionNodes().forEach(node => {
      const key = _savedMotionKey(node);
      if (entering.has(key)) {
        node.animate(
          [{ opacity: 0, transform: 'translateY(6px)' }, { opacity: 1, transform: 'translateY(0)' }],
          { duration: SAVED_MOTION_MS, easing: 'ease-out' },
        );
        return;
      }
      const previous = before.get(key);
      if (!previous) return;
      const current = node.getBoundingClientRect();
      const deltaY = previous.top - current.top;
      if (Math.abs(deltaY) < 0.5) return;
      node.animate(
        [{ transform: `translateY(${deltaY}px)` }, { transform: 'translateY(0)' }],
        { duration: SAVED_MOTION_MS, easing: 'cubic-bezier(.2,.8,.2,1)' },
      );
    });
  }
  function _fadeSavedRow(node, fadeIn = false) {
    if (!node || !_savedMotionEnabled()) return Promise.resolve();
    node.getAnimations().forEach(animation => animation.cancel());
    const frames = fadeIn
      ? [{ opacity: 0, transform: 'translateX(-8px)' }, { opacity: 1, transform: 'translateX(0)' }]
      : [{ opacity: 1, transform: 'translateX(0)' }, { opacity: 0, transform: 'translateX(-8px)' }];
    const animation = node.animate(frames, {
      duration: 180,
      easing: 'ease-out',
      fill: fadeIn ? 'none' : 'forwards',
    });
    return animation.finished.catch(() => {});
  }
  // A rename happens INSIDE an expanded detail, but renderSaved() rebuilds every
  // row collapsed. Re-find the row by uid, re-expand it and re-open its detail —
  // the same re-open the roles popover uses — returning the rebuilt Display-name
  // line so the caller can settle its ✓ on the fresh DOM (null when unreachable).
  async function _reopenSavedRow(uid) {
    const wrap = saved.querySelector(`.ac-saved-injected[data-mt-uid="${uid}"]`);
    const provider = S.providers.find(x => x._uid === uid);
    const body = wrap && wrap.querySelector('.list-body');
    if (!wrap || !provider || !body) return null;
    wrap.classList.add('expanded');
    const stats = wrap.querySelectorAll('.ac-saved-usage-v');
    await loadSavedDetail(provider, body, { tokens: stats[0], cost: stats[1] }, false);
    return body.querySelector('.ac-model-meta-nameline');
  }
  // BRIDGE-ROUTE-CHOICE: the computer and route a saved bridge row runs on, with its sandbox warning.
  /** The computer and route model `p` runs on, in words, with the route itself when it is known. */
  function bridgeRouteText(p) {
    const clientId = (p.bridge_clients || [])[0] || '';
    const client = (S.bridgeClients || []).find(c => c.id === clientId);
    const route = (client?.routes || []).find(r => r.id === p.bridge_route);
    return { route, text: !clientId ? 'any paired computer'
      : !S.bridgeClients ? `${clientId}${p.bridge_route ? ' · ' + p.bridge_route : ''}`
        : !client ? 'a computer that was revoked: add the model again on a paired computer'
          : `${client.name} · ${route ? routeLabel(route, S.presets) : (p.bridge_route ? p.bridge_route + ' (not reported now)' : 'any route')}` };
  }
  function bridgeRouteLine(p) {
    const line = document.createElement('div'); line.className = 'ac-model-meta-line model-bridge-route';
    line.innerHTML = '<span class="ac-model-meta-k">Runs on:</span>';
    const value = document.createElement('span'); value.className = 'ac-model-meta-v';
    const { text, route } = bridgeRouteText(p);
    value.textContent = text;
    line.append(value);
    const badge = routeWarningBadge(route);
    if (badge) line.append(badge);
    return line;
  }
  /** A provider's accounts for model `p`: computers, routes, limits and the other models on them. */
  const providerDetailsHtml = p => providerTipHtml(rowProviderName(p), accountsOf(p), key => S.providers
    .filter(o => o !== p && showsProviderDetails(o) && accountsOf(o).some(a => a.key === key)).map(rowDisplayName));

  async function loadSavedDetail(p, body, stat, readOnly) {
    await fillUsage(p, stat, readOnly);
    const usage = usageCache[_usageKey(p, readOnly)] || {};
    if (body.dataset.loaded === '1') return;
    body.dataset.loaded = '1';
    if (catalogReadOnly) {
      const origin = p.catalog_origin === 'byo' ? 'Your BYO catalog' : 'Your entitled app catalog';
      body.innerHTML = `<div class="ac-hint" style="margin:0;">${esc(origin)} entry. Add it to an agent from that agent’s Config → Model page; roles and credentials are never configured here.</div>`;
      return;
    }
    if (readOnly) {
      body.innerHTML = '<div class="ac-hint" style="margin:0;">Inherited model details are managed by the app administrator.</div>';
      return;
    }
    const subscriptionAuth = p.provider === 'openai_subscription' || p.auth_mode === 'chatgpt';
    if (subscriptionAuth && p.entry_id && !p.credential_email) {
      try {
        const response = await subscriptionRequest(
          '/api/v1/openai-subscription/auth/status', p.entry_id,
        );
        const state = response && await response.json().catch(() => ({}));
        if (response?.ok) {
          p.credential_configured = !!state.chatgpt_authorized;
          p.credential_email = state?.account?.email || '';
          p.credential_plan_type = state?.plan_type || '';
        }
      } catch (_) {
        // The detail still renders a useful disconnected state when status fails.
      }
    }
    const ck = `${p.provider || ''}|${p.model || ''}`;
    let meta = metaCache[ck];
    if (!meta) { meta = await fetchModelInfo(p.model, p.provider); metaCache[ck] = meta; }
    // ── MODEL-META-LINES ────────────────────────────────────────────────────
    // The identity trio below (Actual model / Provider / Auth) is the REFERENCE
    // format for this entire panel: a muted grey label followed by the value in
    // the bright detail tone. Specs, token usage + cost, capabilities and the
    // editable Display name all render through these two helpers, so a new field
    // can never grow its own look. Styles: MODEL-META-LINES in legacy shared/models/model-table.css.
    const metaLine = (label, valueHtml) =>
      `<div class="ac-model-meta-line"><span class="ac-model-meta-k">${esc(label)}</span> ${valueHtml}</div>`;
    const metaValue = (text, cls) => `<span class="ac-model-meta-v${cls || ''}">${esc(text)}</span>`;

    const ctx = (typeof meta.context === 'number') ? fmtContext(meta.context).replace(' ctx', '') : '';
    const out = (typeof meta.max_output === 'number') ? fmtContext(meta.max_output).replace(' ctx', '') : '';
    // `price` is the raw meta price, never an override.
    const price = fmtPrice(meta.cost_input, meta.cost_output);
    // ── MODEL-PRICE-EDIT ────────────────────────────────────────────────────
    // The price is a REFERENCE figure, and who owns it decides its unit and whether
    // it can be changed at all:
    //   • a catalog row's price is what the owner pays, from the billing service —
    //     the owner may read it and can never edit it;
    //   • a bring-your-own row's price is the owner's own estimate, shown in dollars
    //     and click-to-edit, stored on the row as reference_cost_input/_output.
    const catalogRow = isCatalogRow(p);
    const refIn = numericCost(p.reference_cost_input);
    const refOut = numericCost(p.reference_cost_output);
    const ownPrice = fmtPrice(refIn, refOut);
    const priceLine = (valueHtml) =>
      `<div class="ac-model-meta-line ac-model-meta-priceline"><span class="ac-model-meta-k">Price:</span> ${valueHtml}</div>`;
    let priceHtml = '';
    if (catalogRow) {
      // Unknown while billing is off or away: then nothing is said about a price.
      const rate = await adapter.fetchCatalogRate?.(p.entry_id), shown = fmtRate(rate), more = fmtRateDetails(rate);
      if (shown) priceHtml = priceLine(metaValue(shown) + (more ? `<span class="ac-model-price-note">${esc(more)}</span>` : ''));
    } else {
      priceHtml = priceLine(
        '<span class="ac-model-meta-v ac-model-meta-editable" role="button" tabindex="0"'
        + ' title="Click to set your own reference price">'
        + `${esc(ownPrice || price || '—')}</span>`);
    }
    // The old spec pills became labelled lines: the label now carries the meaning
    // ("Max output"), the value only the number — the same shape as the trio above.
    // Context and output maximums are the provider's own; the app never overrides them.
    const ratio = typeof meta.characters_per_token === 'number' ? meta.characters_per_token + ' bytes per token' : '';
    // MODEL-CTX-LINES: an agent's Model page replaces these two with its Context section.
    const ctxLine = (label, valueHtml) =>
      `<div class="ac-model-meta-line ac-model-meta-ctxline"><span class="ac-model-meta-k">${esc(label)}</span> ${valueHtml}</div>`;
    const specHtml = [
      ctx ? ctxLine('Context:', metaValue(ctx)) : '',
      out ? ctxLine('Max output:', metaValue(out)) : '',
      ratio ? metaLine('Token estimate:', metaValue(ratio)) : '',
      priceHtml,
    ].filter(Boolean).join('');
    // Usage is a plain summary value. The per-row cost-trend chart that used to
    // expand from this line is gone — the row's own totals already sit in the
    // Usage column, and the app-wide trend lives on the Models analytics chart.
    let usageHtml = '';
    if (usage.total_input_tokens != null) {
      const inT = usage.total_input_tokens || 0, outT = usage.total_output_tokens || 0;
      const scopeLabel = (usageScope === 'global' || readOnly) ? ' (all agents & users)' : '';
      const usageSummary = `${fmtTokens(inT)} in · ${fmtTokens(outT)} out · ${fmtUsageCost(usage, catalogRow && !catalogOnly)}`;
      usageHtml = metaLine(`Usage${scopeLabel}:`, metaValue(usageSummary));
    }
    // Capabilities are the five user-facing classes — Text / Vision / Image /
    // Voice / Video. They are NOT roster roles (one text model can serve several
    // roles at once), so no Text/System or "Text +" label belongs
    // here. The on/off meaning stays: a supported capability is a bright value,
    // an unsupported one drops to the muted label tone.
    const capHtml = CAPABILITY_NAMES.map(([name, on]) => metaValue(name, on(p) ? '' : ' is-off')).join('<span class="ac-model-meta-sep"> · </span>');
    const capsHtml = metaLine('Capabilities:', capHtml);
    const desc = meta.description ? `<div class="ac-model-meta-desc" style="margin-top:8px;">${esc(meta.description)}</div>` : '';
    // Provider and true model identifiers are visible only in the owning row's
    // expanded details. Inherited rows return above before either is rendered.
    // MODEL-CATALOG-IDENTITY: catalog rows are branded as the WebAgent Catalog and never
    // disclose the real upstream provider, except on the Model Catalog page that manages them.
    const provName = rowProviderName(p);
    const automaticRouting = p.routing_mode === 'openrouter_free'
      ? '<div class="ac-hint" style="margin:8px 0 0;"><strong>Automatically routed:</strong> OpenRouter selects a currently available free model for each request. This slot is not pinned to a static model.</div>'
      : '';
    // MODEL-NAME-LEVELS: the Model name line is the model's canonical name — the
    // catalog's alias for a catalog row, the real model id for a BYO row. A catalog
    // row never prints its real upstream id. The Auth line is gone: catalog
    // credentials are app-managed and a BYO key belongs to its own credential
    // control, so this panel only names models.
    const identityHtml = metaLine('Model name:', metaValue(modelNameOf(p)))
      + metaLine('Provider:', metaValue(provName, showsProviderDetails(p) ? ' ac-model-provider' : ''))
      + (subscriptionAuth ? metaLine('Credentials:', metaValue(
        p.credential_email || (p.credential_configured ? 'Email unavailable' : 'Not connected'))) : '');
    // One continuous list — model name → provider → specs → usage/cost →
    // capabilities → the editable Display name — so every row shares the same
    // grey-label / bright-value pair. The Display name is the user's own alias
    // layered over the model name; the value is a click target (startAliasEdit).
    const aliasLineHtml = `<div class="ac-model-meta-line ac-model-meta-nameline">`
      + `<span class="ac-model-meta-k">Display name:</span> `
      + `<span class="ac-model-meta-v ac-model-meta-editable" role="button" tabindex="0" title="Click to rename">`
      + `${esc(userDisplayName(p) || '—')}</span></div>`;
    // DEFAULT-FOR-NEW-AGENTS (grep MODEL-DEFAULT-ACCOUNT): the account-level
    // catalog default — which model a newly created agent starts on — is a
    // per-user choice, not a roster role, so it no longer shares the ⋯ roles
    // popover. It renders as one more line in this unified detail list, directly
    // under Display name, on every user-catalog mount (an individual agent's
    // Model page and the account catalog alike).
    const defaultLineHtml = userCatalog
      ? `<div class="ac-model-meta-line ac-model-meta-defaultline">`
        + `<span class="ac-model-meta-k">Default for new agents:</span> `
        + `<label class="ac-model-default-choice" title="New agents will start with this model selected">`
        + `<input type="checkbox" class="ac-model-default-check" data-entry-id="${esc(String(p.entry_id || ''))}"`
        + `${S.defaultEntryId === String(p.entry_id || '') ? ' checked' : ''}>`
        + `<span>New agents start on this model</span></label></div>`
      : '';
    // The "no data" hint keys off the model's own published figures, not off the
    // price line: a BYO row always renders that line so its owner can set an estimate.
    const hasModelSpec = !!(ctx || out || price || (catalogRow && priceHtml));
    body.innerHTML = automaticRouting + `<div class="ac-model-meta-list">${identityHtml + specHtml + usageHtml + capsHtml + aliasLineHtml + defaultLineHtml}</div>` + desc
      + (hasModelSpec ? '' : '<div class="ac-hint" style="margin:8px 0 0;">No token or cost data available for this model.</div>');

    // PROVIDER-DETAILS: the provider name opens its accounts' details (computer, route, limits,
    // the other models on them). Built when opened, so limits reported after this render show.
    if (showsProviderDetails(p)) {
      const provValue = body.querySelector('.ac-model-provider');
      provValue.setAttribute('aria-label', 'Provider details: ' + provName);
      tipAnchor(provValue, () => ({ html: providerDetailsHtml(p) }));
    }

    // MODEL-ALIASES: an agent model's ordered backups. A call that fails on this model moves
    // down the list, under the agent's backup policy, to each alias able to do that call.
    if (!catalogOnly && p.entry_id) renderAliases(p, body);
    // CATALOG-BACKUPS: a catalog model's ordered catalog backups, tried before an agent's aliases.
    if (catalogOnly && p.entry_id) renderAliases(p, body, 'backups');
    // USAGE-RESUME: only where the model's owner edits it (the catalog page, or your own model).
    if (p.entry_id && isBridgeRow(p) && (catalogOnly || p.own_entry)) renderUsageResume(p, body);

    // ── MODEL-PRICE-EDIT: the BYO price is click-to-edit ────────────────────
    // One click swaps the value for a PAIR of rate fields, because a price is a pair
    // (RENAME-FIELD PATTERN: Enter commits, Escape cancels, blur commits, and a `done`
    // guard stops a double commit). Clearing both drops the override, so the line
    // falls back to whatever the model catalog itself publishes. Catalog rows never
    // reach here — their price line carries no editable value.
    const priceLineEl = body.querySelector('.ac-model-meta-priceline');
    const priceValueEl = priceLineEl ? priceLineEl.querySelector('.ac-model-meta-editable') : null;
    if (priceValueEl) {
      const startPriceEdit = () => {
        if (priceLineEl.querySelector('.ac-model-meta-edit-input')) return;   // already editing
        const current = { in: numericCost(p.reference_cost_input), out: numericCost(p.reference_cost_output) };
        const group = document.createElement('span');
        group.className = 'ac-model-meta-edit-group';
        const makeField = (label, value) => {
          const wrap = document.createElement('label');
          wrap.className = 'ac-model-meta-edit-field';
          const input = document.createElement('input');
          input.type = 'number';
          input.min = '0';
          input.step = '0.0001';
          input.autocomplete = 'off';
          input.className = 'ac-input ac-model-meta-edit-input';
          input.placeholder = '0';
          input.value = value == null ? '' : String(value);
          const unit = document.createElement('span');
          unit.textContent = label;
          wrap.append(input, unit);
          return { wrap, input };
        };
        const inField = makeField('USD / 1M in', current.in);
        const outField = makeField('USD / 1M out', current.out);
        const note = document.createElement('span');
        note.className = 'ac-model-meta-edit-note';
        note.textContent = 'your reference estimate';
        group.append(inField.wrap, outField.wrap, note);
        priceValueEl.replaceWith(group);
        inField.input.focus();
        inField.input.select();
        const readRate = (input) => {
          const raw = input.value.trim();
          if (!raw) return null;                        // blank = no override
          const n = Number(raw);
          return Number.isFinite(n) && n >= 0 ? n : NaN;
        };
        let done = false;
        const finish = async (commit) => {
          if (done) return;                             // Escape, then the trailing blur
          done = true;
          const nextIn = readRate(inField.input);
          const nextOut = readRate(outField.input);
          const invalid = Number.isNaN(nextIn) || Number.isNaN(nextOut);
          if (!commit || invalid) {
            if (commit && invalid) _flashSaveCheck(priceLineEl, false, 'Enter a positive number, or leave blank');
            group.replaceWith(priceValueEl);
            return;
          }
          if (nextIn === current.in && nextOut === current.out) {
            group.replaceWith(priceValueEl);            // nothing to save
            return;
          }
          const previous = { in: p.reference_cost_input, out: p.reference_cost_output };
          if (nextIn == null) delete p.reference_cost_input; else p.reference_cost_input = nextIn;
          if (nextOut == null) delete p.reference_cost_output; else p.reference_cost_output = nextOut;
          _markSaving(priceLineEl);
          try {
            await saveRoster();
            renderSaved();                              // the row is rebuilt collapsed
            const reopened = await _reopenSavedRow(p._uid);
            if (reopened) _flashSaveCheck(reopened, SAVED);
          } catch (error) {
            if (previous.in == null) delete p.reference_cost_input; else p.reference_cost_input = previous.in;
            if (previous.out == null) delete p.reference_cost_output; else p.reference_cost_output = previous.out;
            group.replaceWith(priceValueEl);
            _flashSaveCheck(priceLineEl, false, error?.message || 'Save failed');
          }
        };
        [inField.input, outField.input].forEach((input) => {
          input.addEventListener('keydown', (event) => {
            if (event.key === 'Enter') { event.preventDefault(); finish(true); }
            else if (event.key === 'Escape') { event.preventDefault(); finish(false); }
          });
          input.addEventListener('click', (event) => event.stopPropagation());
        });
        // The pair behaves as ONE control: stepping between the two fields must not
        // commit, so only a blur that leaves the group finishes the edit.
        outField.input.addEventListener('blur', () => finish(true));
        inField.input.addEventListener('blur', () => {
          if (document.activeElement !== outField.input) finish(true);
        });
      };
      priceValueEl.addEventListener('click', (event) => { event.stopPropagation(); startPriceEdit(); });
      priceValueEl.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); startPriceEdit(); }
      });
    }

    if (typeof adapter.canDeleteConnectionKey === 'function' && adapter.canDeleteConnectionKey(p)) {
      const credentialRow = document.createElement('div'); credentialRow.className = 'model-credential-row';
      const credentialState = document.createElement('span');
      credentialState.className = `model-credential-state ${p.credential_configured ? 'is-configured' : 'is-missing'}`;
      credentialState.textContent = p.credential_configured ? 'Provider credential configured' : 'Provider credential missing';
      const removeCredential = document.createElement('button');
      removeCredential.type = 'button'; removeCredential.className = 'btn btn-sm';
      removeCredential.style.color = 'var(--danger)'; removeCredential.textContent = 'Remove credential';
      removeCredential.disabled = !p.credential_configured;
      removeCredential.addEventListener('click', async event => {
        event.stopPropagation();
        if (!await confirmDialog({ title: `Remove the stored credential for ${rowDisplayName(p) === '—' ? 'this model' : rowDisplayName(p)}?`, approveLabel: 'Remove', danger: true })) return;
        removeCredential.disabled = true;
        try {
          await adapter.deleteConnectionKey(p);
          renderSaved();
        } catch (error) {
          removeCredential.disabled = false;
          _flashSaveCheck(credentialRow, false, error?.message || 'Credential removal failed');
        }
      });
      credentialRow.append(credentialState, removeCredential); body.appendChild(credentialRow);
    }

    // BRIDGE-ROUTE-CHOICE: the computer and route this model runs on. A catalog model on an
    // agent runs on the catalog's computers, which this agent's page does not list.
    if (p.provider?.endsWith('_bridge') && typeof adapter.bridgeClients === 'function' && (catalogOnly || !isCatalogRow(p))) {
      body.appendChild(bridgeRouteLine(p));
    }

    // Display name lives in the unified list above as ONE editable row. Clicking
    // its value swaps in an input (RENAME-FIELD PATTERN: Enter commits, Escape
    // cancels, blur commits, a `done` guard stops a double commit). The save
    // re-renders the table collapsed, so the row is re-opened afterwards and the
    // ✓ settles on the rebuilt line — a rename reads as an edit IN PLACE.
    const aliasLine = body.querySelector('.ac-model-meta-nameline');
    const aliasValue = aliasLine.querySelector('.ac-model-meta-editable');
    const aliasTip = tipBadge(displayNameHelp);
    if (aliasTip) aliasLine.querySelector('.ac-model-meta-k').appendChild(aliasTip);
    const startAliasEdit = () => {
      if (aliasLine.querySelector('.ac-model-meta-edit-input')) return;   // already editing
      // MODEL-NAME-LEVELS: this field is the user's OWN display name, so edit the
      // value they set — never the stored fallback copy of the catalog model name.
      const current = userDisplayName(p);
      const aliasInput = document.createElement('input');
      aliasInput.type = 'text';
      aliasInput.className = 'ac-input ac-model-meta-edit-input';
      aliasInput.maxLength = 120;
      aliasInput.placeholder = 'Optional';
      aliasInput.autocomplete = 'off';
      aliasInput.value = current;
      aliasValue.replaceWith(aliasInput);
      aliasInput.focus();
      aliasInput.select();
      let done = false;
      const finish = async (commit) => {
        if (done) return;                        // Escape, then the trailing blur
        done = true;
        const next = aliasInput.value.trim();
        if (commit && next !== current) {
          const conflict = displayNameConflict(next, p, modelNameOf(p));
          if (conflict) {
            aliasInput.replaceWith(aliasValue);
            _flashSaveCheck(aliasLine, false, conflict);
            return;
          }
          const previous = current;
          p.display_name = next;
          _markSaving(aliasLine);
          try {
            await saveRoster();
            renderSaved();                       // the row header carries the new name
            const reopened = await _reopenSavedRow(p._uid);
            if (reopened) _flashSaveCheck(reopened, SAVED);
          } catch (error) {
            p.display_name = previous;
            aliasInput.replaceWith(aliasValue);
            _flashSaveCheck(aliasLine, false, error?.message || 'Save failed');
          }
          return;
        }
        aliasInput.replaceWith(aliasValue);      // cancelled, or the name is unchanged
      };
      aliasInput.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') { event.preventDefault(); finish(true); }
        else if (event.key === 'Escape') { event.preventDefault(); finish(false); }
      });
      aliasInput.addEventListener('blur', () => finish(true));
      aliasInput.addEventListener('click', (event) => event.stopPropagation());
    };
    // DEFAULT-EFFORT: this agent's default reasoning effort for the entry. It preselects
    // the chat footer for new conversations; levels come from the live provider file.
    const savedEfforts = modelEfforts(S.presets?.[p.provider], p.model);
    if (savedEfforts.levels.length) {
      const effortLine = document.createElement('div');
      effortLine.className = 'ac-model-meta-line ac-model-meta-effortline';
      const effortKey = document.createElement('span');
      effortKey.className = 'ac-model-meta-k'; effortKey.textContent = 'Default effort:';
      const effortWrap = document.createElement('div');
      effortWrap.className = 'chat-model-list-panel ac-model-effort';
      // A Model Catalog model's default is the catalog's effort when it sets one.
      const effortControl = createEffortSlider({ defaultName: p.catalog_effort ? 'Catalog default' : 'Provider default', onCommit: level => saveRowEffort(p, level, effortLine) });
      trackRowEffort(p, effortControl);
      effortWrap.appendChild(effortControl.element);
      effortWrap.addEventListener('click', (event) => event.stopPropagation());
      effortLine.append(effortKey, effortWrap);
      aliasLine.after(effortLine);
    }
    aliasValue.addEventListener('click', (event) => { event.stopPropagation(); startAliasEdit(); });
    aliasValue.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); startAliasEdit(); }
    });
    // ── DEFAULT-FOR-NEW-AGENTS (grep MODEL-DEFAULT-ACCOUNT) ─────────────────
    // The account catalog default persists through the adapter's dedicated
    // user-catalog write when it has one (an individual agent's Model page owns
    // only that agent's roster), otherwise through the shared roster save (the
    // account catalog mount). Exactly one entry can hold it, so after a
    // successful write every row's box is re-synced in place — no full re-render,
    // so the expanded detail the user is reading stays open.
    const defaultCheck = body.querySelector('.ac-model-default-check');
    if (defaultCheck) wireDefaultCheck(p, defaultCheck, defaultCheck.closest('.ac-model-meta-defaultline') || defaultCheck);
    if (typeof opts.rowDetailExtra === 'function') opts.rowDetailExtra(body, p, saveRoster);
    const delWrap = document.createElement('div'); delWrap.className = 'ac-saved-del-row';
    const delBtn = document.createElement('button'); delBtn.className = 'btn btn-danger ac-saved-del-btn';
    const removeLabel = agentLocalRoster ? 'Remove from agent' : 'Remove model';
    delBtn.textContent = removeLabel; delBtn.style.color = 'var(--danger)';
    const resetAgentRemoval = () => {
      clearTimeout(delBtn._armTimer);
      delete delBtn.dataset.state;
      delBtn.classList.remove('warning', 'deleting', 'undoing');
      delBtn.disabled = false;
      delBtn.title = removeLabel;
      delBtn.setAttribute('aria-label', removeLabel);
      delBtn.textContent = removeLabel;
    };
    const removeFromRoster = () => {
      delBtn.disabled = true;
      return removeSavedRow(p, () => { if (agentLocalRoster) resetAgentRemoval(); else delBtn.disabled = false; });
    };
    if (agentLocalRoster) {
      delBtn.title = removeLabel;
      delBtn.setAttribute('aria-label', removeLabel);
      delBtn.addEventListener('click', event => {
        event.stopPropagation();
        advanceDeleteBtn(delBtn, {
          armTitle: 'Click again to remove from this agent',
          armLabel: 'Confirm removal from this agent',
          busyTitle: 'Removing from agent…',
          busyLabel: 'Removing model from this agent',
          onConfirm: removeFromRoster,
        });
      });
    } else {
      delBtn.addEventListener('click', async event => {
        event.stopPropagation();
        await removeFromRoster();
      });
    }
    delWrap.appendChild(delBtn); body.appendChild(delWrap);
  }
  /** Saves the box that makes `p` the model new agents start on; `line` shows how saving goes. */
  function wireDefaultCheck(p, box, line) {
    box.addEventListener('click', event => event.stopPropagation());
    box.addEventListener('change', async () => {
      const before = S.defaultEntryId;
      S.defaultEntryId = box.checked ? String(p.entry_id || '') : '';
      box.disabled = true;
      _markSaving(line);
      try {
        if (typeof adapter.saveDefaultEntryId === 'function') await adapter.saveDefaultEntryId(S.defaultEntryId);
        else await saveRoster();
        saved.querySelectorAll('.ac-model-default-check').forEach(other => { other.checked = String(other.dataset.entryId || '') === S.defaultEntryId; });
        _flashSaveCheck(line, SAVED);
      } catch (error) {
        S.defaultEntryId = before;
        box.checked = before === String(p.entry_id || '');
        _flashSaveCheck(line, false, (error && error.message) || 'Save failed');
      } finally {
        box.disabled = false;
      }
    });
  }
  // Removes saved row `p` from the roster and saves; on failure the row fades back in and
  // `onFail` resets whichever control asked.
  async function removeSavedRow(p, onFail = () => {}) {
    // A model holding a default may leave only once the default moved, unless no other
    // text model could take it.
    const held = DEFAULT_ROLES.filter(([role, , , , , optional]) => !optional && hasRole(p, role)).map(([, title]) => title);
    const heir = S.providers.some(x => x._uid !== p._uid && x.text_capable !== false);
    if (held.length && heir) {
      const node = saved.querySelector(`.ac-saved-injected[data-mt-uid="${p._uid}"]`);
      _flashSaveCheck(node, false, `Assign the ${held.join(' and ')} to another model before removing this one`);
      onFail();
      return;
    }
    const removedIndex = S.providers.findIndex(x => x._uid === p._uid);
    const removed = S.providers[removedIndex];
    S.providers = S.providers.filter(x => x._uid !== p._uid);
    const node = saved.querySelector(`.ac-saved-injected[data-mt-uid="${p._uid}"]`);
    const fade = _fadeSavedRow(node);
    try {
      await saveRoster();
      await fade;
      // Rebuild after the faded row leaves so every remaining row animates to
      // its new position, including role-sorted rows above/below the deletion.
      renderSaved({ animate: true });
    } catch (err) {
      await fade;
      // Restore the exact roster position and fade the still-present row back
      // in when persistence fails.
      if (removed) S.providers.splice(Math.max(0, removedIndex), 0, removed);
      await _fadeSavedRow(node, true);
      onFail();
      _flashSaveCheck(node, false, (err && err.message) || 'Remove failed');
    }
  }
  // DEFAULT-EFFORT: saves row `p`'s default effort (null: the default) and repaints every
  // effort control and column showing it; `line` shows the save state.
  const rowEffortControls = new WeakMap();
  function trackRowEffort(p, control) {
    let controls = rowEffortControls.get(p);
    if (!controls) rowEffortControls.set(p, controls = new Set());
    controls.add(control);
    paintRowEffort(p, control);
  }
  function paintRowEffort(p, control) {
    const efforts = modelEfforts(S.presets?.[p.provider], p.model);
    control.set({ levels: efforts.levels, value: p.default_effort || null, defaultEffort: p.catalog_effort || efforts.providerDefault });
  }
  async function saveRowEffort(p, level, line) {
    const previous = p.default_effort;
    if (level) p.default_effort = level; else delete p.default_effort;
    _markSaving(line);
    try { await saveRoster(); _flashSaveCheck(line, SAVED); }
    catch (error) {
      if (previous) p.default_effort = previous; else delete p.default_effort;
      _flashSaveCheck(line, false, error?.message || 'Save failed');
      throw error;
    }
    for (const control of rowEffortControls.get(p) || []) paintRowEffort(p, control);
    refreshColumns();
  }
  // MODEL-DETAIL-COLUMNS: fills one row's detail cells; a blank value shows a dash.
  function fillDetailCells(entry) {
    const { p } = entry, info = entry.info || {};
    for (const [col, cell] of entry.cells) {
      if (col.paint) { col.paint(cell, p, info); continue; }
      let text = '';
      try { text = String(col.value?.(p, info) ?? ''); } catch (_) { text = ''; }
      cells.value(cell, p, { text, title: (col.title || col.label || '') + (text ? ': ' + text : ''), edit: col.edit?.(p, saveRoster) });
    }
  }
  /** Repaints every row's detail columns from the latest data (a page calls it after a draft change). */
  function refreshColumns() {
    for (const entry of detailCells) {
      if (!entry.wrap.isConnected) detailCells.delete(entry);
      else fillDetailCells(entry);
    }
  }
  function paintNotice({ p, mark }) {
    const notices = noticesFor(p), error = notices.some(notice => notice.error);
    mark.hidden = !notices.length;
    if (mark.hidden) return;
    mark.setAttribute('aria-label', `${rowDisplayName(p)}: ${notices.map(notice => notice.title).join('. ')}`);
    if (mark.childElementCount && mark.classList.contains('is-error') === error) return;
    mark.classList.toggle('is-error', error);
    mark.innerHTML = error ? ERROR_ICON : NOTICE_ICON;
  }
  /** Repaints the notice icons after the page's notices changed. */
  function refreshNotices() {
    for (const entry of noticeIcons) {
      if (!entry.mark.isConnected) noticeIcons.delete(entry);
      else paintNotice(entry);
    }
  }
  function colCells(parent, cols) {
    for (const [label, title] of cols) {
      const cell = document.createElement('span'); cell.className = 'ac-saved-cap ac-saved-th';
      cell.textContent = label; cell.title = title; parent.appendChild(cell);
    }
  }

  // Column template shared by the saved-list header and every row.
  // The "More" column is a ⋮ button that opens a floating popover with
  // role toggles and space for future per-model controls. Order: Drag · Model · Role icons · Usage · More
  const SAVED_GRID = '20px minmax(0, 1fr) 38px 20px';
  // PROVIDER-VIEW: opts.providerView (the agent Models page) lets the list show one row per
  // provider instead of one per model: its models, whether its account is connected, and the
  // usage and cost of its models added up. The header's Models / Providers switches between them.
  let savedViewNow = 'models';
  function setSavedView(view) {
    savedViewNow = view === 'providers' ? 'providers' : 'models';
    for (const part of [saved, footer]) part?.classList.toggle('mt-view-providers', savedViewNow === 'providers');
    saved.querySelectorAll('.mt-view-btn').forEach(b => {
      const current = b.dataset.view === savedViewNow;
      b.classList.toggle('is-current', current);
      b.disabled = current;
      b.setAttribute('aria-pressed', String(current));
      b.title = current ? '' : (b.dataset.view === 'providers' ? 'Show the providers' : 'Show the models');
    });
    // A provider has none of the model details, so that view leaves their columns out.
    dataTable?.showExtra(savedViewNow !== 'providers');
    if (savedViewNow === 'providers') _releaseModelFocus();
    else if (pairing?.element.parentNode === footerPairSlot) hidePairing();
  }
  const NOTICE_ICON = '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4M12 17h.01"/></svg>';
  const ERROR_ICON = '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="m15 9-6 6M9 9l6 6"/></svg>';
  const COMPUTER_ICON = '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>';
  // The models only one paired computer can answer, by `computer id:route id`. A model several
  // computers can answer, or whose computer is not in the caller's list, stays a plain provider row.
  function modelsByRoute() {
    const byRoute = new Map();
    if (!computersInProviders || !S.bridgeClients) return byRoute;
    for (const p of S.providers) {
      if (!showsProviderDetails(p)) continue;
      const accounts = accountsOf(p).filter(a => a.key.startsWith('route:'));
      if (accounts.length !== 1) continue;
      const key = accounts[0].key.slice('route:'.length);
      if (!byRoute.has(key)) byRoute.set(key, []);
      byRoute.get(key).push(p);
    }
    return byRoute;
  }
  function refreshProviderRows() {
    if (!providerView || !S.providers.length || !saved.querySelector('.ac-saved-head.ac-saved-injected')) return;
    // A More menu open on one of these rows goes with it.
    if (document.querySelector('.popover .mt-computer-menu')) closeRolesPopover?.();
    saved.querySelectorAll('.mt-provider-row').forEach(n => n.remove());
    _buildProviderRows(listEnd);
    if (order) arrangeCells(saved, order.get());
  }
  function _buildProviderRows(cfgAnchor) {
    const cells = [];
    // One row of the view, in the table's own columns: {lead, label, end} are nodes; `models`
    // fills Usage with their own usage added up.
    const addRow = ({ cls = '', lead = null, label, models = [], end = null }) => {
      const wrap = document.createElement('div'); wrap.className = 'list-item ac-saved-injected datatable-item mt-provider-row' + cls;
      const row = document.createElement('div'); row.className = 'list-row ac-saved-row datatable-row';
      if (!detailCols.length) row.style.gridTemplateColumns = SAVED_GRID;
      const { cell, stat } = usageCellParts();
      if (!models.length) cell.replaceChildren();
      if (!end) { end = document.createElement('span'); end.className = 'ac-saved-more-th'; }
      if (!lead) lead = document.createElement('span');
      lead.classList.add('datatable-lead'); label.classList.add('datatable-main'); end.classList.add('datatable-end');
      if (cells) cell.dataset.col = 'usage';
      row.append(lead, label, cell);
      for (const col of detailCols) { const c = document.createElement('span'); c.className = 'ac-saved-col datatable-extra'; c.dataset.col = col.key; row.appendChild(c); }
      row.appendChild(end);
      wrap.appendChild(row);
      saved.insertBefore(wrap, cfgAnchor);
      if (!models.length) return wrap;
      cells.push(cell);
      // The provider's usage: its models' own usage added up, once each has loaded.
      Promise.all(models.map(m => fillUsage(m, null, false).catch(() => {}))).then(() => {
        let inT = 0, outT = 0, usd = 0, seen = false;
        for (const m of models) {
          const u = usageCache[_usageKey(m, false)];
          if (!u || u.total_input_tokens == null) continue;
          seen = true; inT += u.total_input_tokens || 0; outT += u.total_output_tokens || 0;
          usd += (typeof u.total_cost_usd === 'number' && u.total_cost_usd > 0) ? u.total_cost_usd : (u.total_cost_cents || 0) / 100;
        }
        if (!seen) return;
        stat.tokens.textContent = fmtTokens(inT + outT);
        stat.tokens.parentElement.title = `${fmtTokens(inT)} input · ${fmtTokens(outT)} output tokens`;
        stat.cost.textContent = fmtUsageCost({ total_cost_usd: usd }, models.some(isCatalogRow));
        cell.dataset.providerTokens = String(inT + outT);
        const max = Math.max(0, ...cells.map(c => Number(c.dataset.providerTokens) || 0));
        cells.forEach(c => { const fill = c.querySelector('.ac-saved-usage-bar i'); if (fill) fill.style.width = `${max > 0 ? ((Number(c.dataset.providerTokens) || 0) / max * 100).toFixed(1) : 0}%`; });
      });
      return wrap;
    };
    // A name with its badges, over one muted line.
    const labelOf = (name, badges, metaHtml) => {
      const label = document.createElement('span'); label.className = 'list-text';
      label.innerHTML = `<span class="list-title ac-saved-model-name"><span class="ac-saved-model-text"><bdi dir="ltr">${esc(name)}</bdi></span></span><span class="mt-provider-meta">${metaHtml}</span>`;
      label.firstElementChild.append(...badges.filter(Boolean));
      return label;
    };
    const overBadge = (text, title) => {
      const badge = document.createElement('span'); badge.className = 'ac-saved-over'; badge.textContent = text; badge.title = title; return badge;
    };
    const modelList = models => `${models.length} ${models.length === 1 ? 'model' : 'models'}: ${models.map(m => esc(rowDisplayName(m))).join(', ')}`;

    const byRoute = modelsByRoute();
    const onComputers = new Set([...byRoute.values()].flat());
    const groups = new Map();
    for (const p of S.providers) {
      if (onComputers.has(p)) continue;
      const name = rowProviderName(p);
      if (!groups.has(name)) groups.set(name, []);
      groups.get(name).push(p);
    }
    for (const [name, models] of groups) {
      const details = models.some(showsProviderDetails);
      const connected = models.every(m => m.credential_configured);
      let status = !details ? '' : (connected ? 'Connected' : 'Not connected'), ok = connected;
      if (computersInProviders && S.bridgeClients && models.every(m => showsProviderDetails(m) && String(m.provider || '').endsWith('_bridge'))) {
        // Bridge models left here: more than one computer answers them, or none of the caller's.
        const ids = new Set(models.flatMap(accountsOf).filter(a => a.key.startsWith('route:')).map(a => a.key.split(':')[1]));
        const names = S.bridgeClients.filter(c => ids.has(c.id)).map(c => c.name);
        ok = names.length > 0;
        status = ok ? 'Runs on ' + names.join(' or ') : 'Its computer is not paired with you';
      }
      const over = details && models.some(m => showsProviderDetails(m) && overLimit(accountsOf(m)));
      addRow({ models, label: labelOf(name, [over && overBadge('Over limit', 'The provider reports an account is over its usage limit.')],
        modelList(models) + (status ? ` · <span class="${ok ? 'mt-provider-ok' : 'mt-provider-off'}">${esc(status)}</span>` : '')) });
    }
    if (!computersInProviders || !S.bridgeClients) return;

    // PROVIDER-COMPUTERS: each paired computer heads the providers it answers for: a row with its
    // name, state and Revoke, then one row per route in the same columns as the other providers.
    const clients = [...S.bridgeClients].sort((a, b) => (b.processes > 0) - (a.processes > 0));
    for (const client of clients) {
      const online = client.processes > 0, state = computerState(client);
      const label = document.createElement('span'); label.className = 'list-text mt-computer-label';
      label.innerHTML = `<span class="mt-computer-name"><bdi dir="ltr">${esc(client.name)}</bdi></span> <span class="mt-computer-state${online ? ' is-online' : ''}">${esc(state.charAt(0).toUpperCase() + state.slice(1))}</span>`;
      const lead = document.createElement('span'); lead.className = 'mt-computer-icon'; lead.title = 'Paired computer'; lead.innerHTML = COMPUTER_ICON;
      const head = addRow({ cls: ' mt-computer-row', lead, label, end: _computerMenu(client, label) });
      head.dataset.computer = client.id;
      const routes = client.routes || [];
      const twice = provider => routes.filter(r => r.provider === provider).length > 1;
      if (!routes.length) addRow({ cls: ' mt-route-row', label: labelOf('No routes yet', [], 'Add one on that computer with add-route.') });
      for (const route of routes) {
        const models = byRoute.get(`${client.id}:${route.id}`) || [];
        const limits = route.limits, over = limits?.status === 'over';
        const used = limits ? limitsText(limits) : '';
        const meta = [models.length ? modelList(models) : 'No model here uses it yet',
          route.agents?.length ? esc(`only for ${route.agents.join(', ')}`) : '',
          !over && used ? `<span title="${esc(limitsText(limits, { long: true }).join('\n'))}">${esc('used ' + used)}</span>` : ''];
        const name = (S.presets?.[route.provider]?.name || route.provider) + (twice(route.provider) ? ` (${route.id})` : '');
        const row = addRow({ cls: ' mt-route-row' + (models.length ? '' : ' is-unused'), models,
          label: labelOf(name, [over && overBadge(used.charAt(0).toUpperCase() + used.slice(1), limitsText(limits, { long: true }).join('\n')), routeWarningBadge(route)],
            meta.filter(Boolean).join(' · ')) });
        row.dataset.computer = client.id;
      }
    }
  }
  // A paired computer's More menu: Revoke, asked once more before it happens.
  function _computerMenu(client, label) {
    const cell = document.createElement('span'); cell.className = 'ac-saved-cap ac-saved-roles-cell';
    const button = document.createElement('button'); button.type = 'button'; button.className = 'ac-saved-roles-btn';
    button.title = `Options for ${client.name}`; button.setAttribute('aria-label', button.title); button.innerHTML = MORE_ICON;
    const popover = document.createElement('div'); popover.className = 'ac-saved-roles-popover mt-computer-menu';
    const revoke = document.createElement('button'); revoke.type = 'button'; revoke.className = 'popover-item is-danger'; revoke.textContent = 'Revoke this computer';
    revoke.addEventListener('click', async event => {
      event.stopPropagation(); requestTouchVibration(event);
      closeRolesPopover?.();
      if (!await confirmRevoke(client)) return;
      button.disabled = true;
      try { await adapter.revokeBridgeClient(client.id); await loadBridgeClients(); } catch (error) {
        button.disabled = false;
        const state = label.querySelector('.mt-computer-state');
        state.textContent = error?.message || 'Revoke failed'; state.className = 'mt-computer-state mt-provider-off';
      }
    });
    popover.appendChild(revoke); cell.append(button);
    _wireMorePopover(button, popover);
    return cell;
  }

  // Build + insert ONE saved-model row (just before the configurator anchor) and
  // kick off its usage fetch. Capability toggles and the
  // default radio persist IN PLACE — no list rebuild — so editing a row never
  // collapses the table or disturbs the scroll position.
  function _buildSavedRow(p, readOnly, checked, cfgAnchor, rolesEditable) {
    const isRoleAssigned = DEFAULT_ROLES.some(([role]) => hasRole(p, role));
    const rowWrap = document.createElement('div'); rowWrap.className = 'list-item ac-saved-injected datatable-item' + (readOnly ? ' ac-saved-inherited' : ' ac-saved-own') + (isRoleAssigned ? ' ac-saved-role' : '');
    rowWrap.dataset.mtUid = p._uid;
    rowWrap.dataset.id = String(p._uid);  // for makeRowsReorderable's rowIdList()
    rowWrap.dataset.entryId = String(p.entry_id || '');  // a page's draft tint finds its model's row
    const row = document.createElement('div'); row.className = 'list-row ac-saved-row datatable-row';
    if (!detailCols.length) row.style.gridTemplateColumns = SAVED_GRID;
    // Every writable roster row shares one persisted order. Role assignment is
    // metadata shown beside its model name, never a separate fixed row class.
    if (!readOnly) {
      const grip = document.createElement('span');
      grip.className = 'ac-saved-drag-handle datatable-lead';
      grip.title = 'Drag to reorder';
      grip.innerHTML = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="8" y1="6" x2="16" y2="6"/><line x1="8" y1="12" x2="16" y2="12"/><line x1="8" y1="18" x2="16" y2="18"/></svg>';
      row.appendChild(grip);
    } else {
      const slot = document.createElement('span'); slot.className = 'datatable-lead'; row.appendChild(slot); // read-only slot
    }
    // Single-line label: just the model name (the provider moved into the expanded
    // detail panel, so the row stays one line tall).
    const label = document.createElement('span'); label.className = 'list-text datatable-main' + (cells ? '' : ' ac-saved-name-click');
    if (!cells) label.title = 'Show usage details';
    const badge = readOnly
      ? ' <span class="ac-cap-badge on" title="Inherited from the app default — read-only reference" style="margin-left:6px;">Inherited</span>'
      : (catalogReadOnly
        ? ` <span class="ac-cap-badge on" title="${p.catalog_origin === 'byo' ? 'Your bring-your-own model' : 'Available through your app entitlement'}" style="margin-left:6px;">${p.catalog_origin === 'byo' ? 'BYO' : 'App catalog'}</span>`
        : '');
    const subscriptionMeta = p.provider === 'openai_subscription' && !catalogReadOnly
      ? `<span class="ac-model-credential-email">${readOnly ? 'Managed by app admin' : esc(p.credential_email || (p.credential_configured ? 'ChatGPT account connected' : 'ChatGPT account not connected'))}</span>`
      : '';
    label.innerHTML = `<span class="list-title ac-saved-model-name"><span class="ac-saved-model-text"><bdi dir="ltr">${esc(rowDisplayName(p))}</bdi></span>${badge}</span>${subscriptionMeta}`;
    row.appendChild(label);

    // Compact role markers follow the model name, keeping the usage column clear.
    const flagsCell = document.createElement('span');
    flagsCell.className = 'ac-saved-flags';
    // Only the two defaults are marked here; modes, compaction and system tasks pick theirs below the list.
    DEFAULT_ROLES.forEach(([role, title, symbol]) => {
      if (!hasRole(p, role)) return;
      const flag = document.createElement('span');
      flag.className = 'ac-role-flag';
      flag.title = title;
      flag.textContent = symbol;
      flagsCell.appendChild(flag);
    });
    if (flagsCell.childElementCount) label.querySelector('.ac-saved-model-name').appendChild(flagsCell);
    if (rowNotice || p.health) {
      const mark = document.createElement('span');
      mark.className = 'ac-saved-notice';
      mark.title = '';   // keeps the name's own hover title off the icon
      tipAnchor(mark, () => {
        const notices = noticesFor(p);
        return notices.length ? { wide: true, html: notices.map(notice => `<div class="ac-saved-notice-part"><b>${esc(notice.title)}</b>` + notice.lines.map(line => `<div class="ac-saved-notice-line">${esc(line)}</div>`).join('') + '</div>').join('') } : null;
      });
      mark.addEventListener('click', event => requestTouchVibration(event));
      label.querySelector('.ac-saved-model-name').appendChild(mark);
      const entry = { p, mark };
      noticeIcons.add(entry);
      paintNotice(entry);
    }
    if (p.health && !p.health.active && !lockSays(p)) {
      const badge = document.createElement('span');
      badge.className = 'ac-health-badge';
      badge.textContent = p.health.checking ? 'Checking\u2026' : 'Inactive';
      label.querySelector('.ac-saved-model-name').appendChild(badge);
    }
    // On its own line: beside the name it would push the name out on a phone.
    if (p.locked) label.appendChild(lockedBadge(p.locked));
    // PROVIDER-DETAILS: shown while every account the model runs on reports it is over its limit.
    if (!readOnly && showsProviderDetails(p)) {
      const overFlag = document.createElement('span');
      overFlag.className = 'ac-saved-over';
      overFlag.textContent = 'Over limit';
      overFlag.title = 'The provider reports this model\'s account is over its usage limit.';
      overFlag.hidden = !overLimit(accountsOf(p));
      label.querySelector('.ac-saved-model-name').appendChild(overFlag);
    }
    // The model's context limit (its hard cap for compaction), filled once its catalog info loads.
    // MODEL-DETAIL-COLUMNS: one cell per detail column, between Usage and More; the table's width decides
    // whether they sit beside the name or scroll in from the right.
    const detailEntry = { p, wrap: rowWrap, info: null, cells: detailCols.map(col => {
      const cell = document.createElement('span'); cell.className = 'ac-saved-col datatable-extra'; cell.dataset.col = col.key;
      return [col, cell];
    }) };
    if (detailEntry.cells.length) { detailCells.add(detailEntry); fillDetailCells(detailEntry); }
    const ctxCell = document.createElement('span');
    ctxCell.className = 'ac-saved-ctx';
    ctxCell.title = 'Context limit and maximum output';
    label.querySelector('.ac-saved-model-name').appendChild(ctxCell);
    const ctxKey = `${p.provider || ''}|${p.model || ''}`;
    Promise.resolve(metaCache[ctxKey] || fetchModelInfo(p.model, p.provider)).then(info => {
      metaCache[ctxKey] = info;
      const ctx = (typeof info?.context === 'number') ? fmtContext(info.context).replace(' ctx', '') : '';
      const out = (typeof info?.max_output === 'number') ? fmtContext(info.max_output).replace(' ctx', '') : '';
      ctxCell.textContent = ctx && out ? `${ctx} · out ${out}` : ctx || (out ? `out ${out}` : '');
      detailEntry.info = info || {};
      fillDetailCells(detailEntry);
    });

    // Roles more-button — opens a floating popover with the Default toggle. The account-level
    // "Default for new agents" choice is NOT a roster role: it lives in the
    // expanded detail below Display name (see loadSavedDetail), so this popover
    // stays roles-only.
    const rolesCell = document.createElement('span');
    rolesCell.className = 'ac-saved-cap ac-saved-roles-cell datatable-end';
    if (!catalogOnly) {
    // Build a badge string showing assigned roles
    const roleLabels = DEFAULT_ROLES.filter(([role]) => hasRole(p, role)).map(([, title]) => title);
    const rolesBtn = document.createElement('button');
    rolesBtn.type = 'button';
    rolesBtn.className = 'ac-saved-roles-btn';
    rolesBtn.title = roleLabels.length ? roleLabels.join(' and ') : 'Not a default model';
    rolesBtn.innerHTML = MORE_ICON;
    rolesCell.appendChild(rolesBtn);
    // Floating popover — section-based like the chat header more-menu,
    // so future per-model controls can be added as their own sections.
    const popover = document.createElement('div');
    popover.className = 'ac-saved-roles-popover';

    // ── Roles section ──
    const rolesSection = document.createElement('div');
    rolesSection.className = 'ac-pm-section';
    const rolesHead = document.createElement('div');
    rolesHead.className = 'ac-pm-section-head';
    const rolesTitle = document.createElement('span');
    rolesTitle.className = 'ac-pm-section-title';
    rolesTitle.textContent = 'Defaults';
    rolesHead.appendChild(rolesTitle);
    rolesSection.appendChild(rolesHead);

    // ── Popover content ──
    // Roles belong only to this explicit local roster row.
    const persistRole = async (role, v, cb) => {
      const target = p;
      const before = { ...S.roleAssignments };
      if (v) S.roleAssignments[role] = String(target.entry_id || '');
      else delete S.roleAssignments[role];
      cb.disabled = true;
      _markSaving(cb.closest('.ac-saved-cap'));
      try {
        if (S.providers.length) await saveRoster();
        _flashSaveCheck(cb.closest('.ac-saved-cap'), SAVED);
        suggestCheaperSystemDefault();
        renderSaved();
        // Re-open this row's popover — renderSaved destroys the DOM, so we
        // re-find the new row by uid and open its popover.
        const newRow = saved.querySelector(`.ac-saved-injected[data-mt-uid="${target._uid}"]`);
        newRow?.querySelector('.ac-saved-roles-btn')?._openRoles?.();
      } catch (e) {
        S.roleAssignments = before;
        _flashSaveCheck(cb.closest('.ac-saved-cap'), false, e.message || 'Save failed');
        cb.disabled = false;
      }
    };
    // Inherited rows are read-only references to the app default; their role
    // toggles stay locked (the lock hint explains why).
    const locked = readOnly && !rolesEditable;
    const lockHint = ' (app default — read-only)';
    // Exactly one model holds each default: marking this one moves it here. The Modes and System
    // defaults are never unchecked, only moved by marking another model; the optional Decision
    // default may be unchecked.
    DEFAULT_ROLES.forEach(([role, title, , tooltip, cap, optional]) => {
      _buildRoleToggle(rolesSection, roleCapable(p, cap), hasRole(p, role), title, tooltip,
        (v, cb) => { if (!v && !optional) { cb.checked = true; return; } persistRole(role, v, cb); }, locked, lockHint,
        cap === 'decision' ? 'decision models only' : undefined);
    });
    popover.appendChild(rolesSection);
    _buildHealthActions(popover, p);

    _wireMorePopover(rolesBtn, popover);
    } else {
      // catalogOnly rows have no roles or menu; an inactive model still gets Check now and Clear.
      _mountCatalogHealthMenu(p, rolesCell);
    } // end !catalogOnly role-popover block
    const { cell: usageCell, stat: usageStat } = usageCellParts();
    row.appendChild(usageCell);
    for (const [, cell] of detailEntry.cells) row.appendChild(cell);
    row.appendChild(rolesCell);
    if (cells) {
      usageCell.dataset.col = 'usage';
      wireUsageFocus(usageCell, p);
      if (opts.editable !== false && !readOnly) {
        label.classList.add('mt-rename');
        cells.renames(label, p, { current: () => userDisplayName(p), placeholder: modelNameOf(p), save: text => renameModel(p, text) });
      }
      rowWrap.appendChild(row);
      saved.insertBefore(rowWrap, cfgAnchor);
      fillUsage(p, usageStat, readOnly);
      return rowWrap;
    }
    const body = document.createElement('div'); body.className = 'list-body datatable-body';
    body.innerHTML = '<div class="ac-hint" style="margin:0;">Loading details…</div>';
    label.addEventListener('click', () => {
      const open = rowWrap.classList.toggle('expanded');
      // MODEL-ROW-FOCUS: the chart above follows the row the user just opened, and
      // closing the row that owns the focus hands the whole group back. A row with no
      // model id has no series to plot, so it never moves the chart.
      const focusKey = String(p.model || '').trim();
      if (focusKey && (open || S.focusedModel === focusKey)) {
        if (open) _publishModelFocus(focusKey);
        else _releaseModelFocus();
      }
      if (open) loadSavedDetail(p, body, usageStat, readOnly);
      unfold(body, open);
    });
    rowWrap.appendChild(row); rowWrap.appendChild(body);
    saved.insertBefore(rowWrap, cfgAnchor);
    fillUsage(p, usageStat, readOnly);
    return rowWrap;
  }

  // MODEL-ROW-FOCUS where rows have no details: pressing a model's usage shows only that model in the
  // chart above, and pressing it again shows them all.
  function wireUsageFocus(cell, p) {
    const model = String(p.model || '').trim();
    if (!onModelFocus || !model) return;
    cell.classList.add('mt-usage-focus');
    cell.setAttribute('role', 'button');
    cell.tabIndex = 0;
    const paint = () => {
      for (const one of saved.querySelectorAll('.mt-usage-focus')) one.setAttribute('aria-pressed', String(one === cell && S.focusedModel === model));
    };
    const toggle = () => { if (cell.getAttribute('aria-pressed') === 'true') _releaseModelFocus(); else _publishModelFocus(model); paint(); };
    cell.setAttribute('aria-pressed', 'false');
    cell.setAttribute('aria-label', `Show only ${rowDisplayName(p)} in the chart`);
    cell.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); toggle(); });
    cell.addEventListener('keydown', event => { if (['Enter', ' '].includes(event.key)) { event.preventDefault(); toggle(); } });
  }
  /** Gives `p` the user's own name `text` (blank: the model's name again) and shows it everywhere. */
  async function renameModel(p, text) {
    const row = () => saved.querySelector(`.ac-saved-injected[data-mt-uid="${p._uid}"]`);
    const before = p.display_name, conflict = displayNameConflict(text, p, modelNameOf(p));
    if (conflict) { _flashSaveCheck(row(), false, conflict); return; }
    p.display_name = text;
    _markSaving(row());
    try { await saveRoster(); renderSaved(); _flashSaveCheck(row(), SAVED); }
    catch (error) { p.display_name = before; _flashSaveCheck(row(), false, error?.message || 'Save failed'); }
  }
  /** Deletes the caller's own model from My Models, once they confirm. */
  async function deleteOwnModel(p) {
    const name = rowDisplayName(p);
    if (!await confirmDeleteModel(name)) return;
    try {
      await adapter.deleteMyModel('byo:' + p.entry_id);
      await reload();
      setModelStatus(`Deleted ${name} from My Models.`, true);
    } catch (error) {
      setModelStatus(error?.message || 'Could not delete the model.');
    }
  }

  // Opens and closes a row's More popover from its button; one is open at a time.
  function _wireMorePopover(button, popover) {
    let shown = null;
    const openRoles = () => {
      const close = () => shown?.close();
      shown = openPopover({ anchor: button, content: popover, label: 'Model actions', placement: 'auto', align: 'end', width: 260, closeOnScroll: true, onClose: () => {
        shown = null;
        button.classList.remove('open');
        if (closeRolesPopover === close) closeRolesPopover = null;
      } });
      button.classList.add('open');
      closeRolesPopover = close;
    };
    button._openRoles = openRoles;
    button._popover = popover;
    button._placePopover = () => shown?.place?.();
    button.addEventListener('click', (e) => {
      e.stopPropagation();
      if (shown) shown.close();
      else openRoles();
    });
  }

  // MODEL-HEALTH: Check now and Clear live in their own section so every Models page can use
  // them, including catalog-only rows without a roles menu. Credit-refused rows get no actions.
  function _hasHealthActions(p) {
    return !!(p && p.health && !p.health.active && !p.health.credit);
  }
  function _fillHealthActions(section, p) {
    section.replaceChildren();
    const head = document.createElement('div'); head.className = 'ac-pm-section-head';
    const label = document.createElement('span'); label.className = 'ac-pm-section-title'; label.textContent = 'Health';
    head.appendChild(label); section.appendChild(head);
    const healthButton = (text, onClick) => {
      const btn = document.createElement('button'); btn.type = 'button';
      btn.className = 'popover-item'; btn.textContent = text;
      btn.addEventListener('click', event => { event.stopPropagation(); onClick(btn); });
      section.appendChild(btn); return btn;
    };
    const checking = p.health.checking;
    const check = healthButton(checking ? 'Checking\u2026' : 'Check now', async btn => {
      btn.disabled = true;
      try { await adapter.checkModelHealth(p.entry_id); closeRolesPopover?.(); await reload(); }
      catch (error) { btn.disabled = false; setModelStatus(error.message || 'Check could not start.', true); }
    });
    if (checking) check.disabled = true;
    if (p.health.can_clear) {
      const clear = healthButton(checking ? 'Checking\u2026' : 'Clear', async btn => {
        btn.disabled = true;
        try { await adapter.clearModelHealth(p.entry_id); closeRolesPopover?.(); await reload(); }
        catch (error) { btn.disabled = false; setModelStatus(error.message || 'Clear failed.', true); }
      });
      if (checking) clear.disabled = true;
    }
  }
  function _buildHealthActions(popover, p) {
    if (!_hasHealthActions(p)) return false;
    const section = document.createElement('div');
    section.className = 'ac-pm-section ac-health-section';
    _fillHealthActions(section, p);
    popover.appendChild(section);
    return true;
  }
  function _syncHealthSection(popover, p) {
    if (!popover) return;
    const existing = popover.querySelector('.ac-health-section');
    if (!_hasHealthActions(p)) { existing?.remove(); return; }
    if (existing) { _fillHealthActions(existing, p); return; }
    const section = document.createElement('div');
    section.className = 'ac-pm-section ac-health-section';
    _fillHealthActions(section, p);
    popover.appendChild(section);
  }
  function _mountCatalogHealthMenu(p, cell) {
    const existing = cell.querySelector('.ac-health-only-btn');
    if (!_hasHealthActions(p)) {
      if (existing) {
        if (existing.classList.contains('open')) closeRolesPopover?.();
        existing.remove();
      }
      return;
    }
    if (existing) {
      _syncHealthSection(existing._popover, p);
      existing._placePopover?.();
      return;
    }
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ac-saved-roles-btn ac-health-only-btn';
    button.title = 'Model health actions';
    button.innerHTML = MORE_ICON;
    const popover = document.createElement('div');
    popover.className = 'ac-saved-roles-popover';
    _buildHealthActions(popover, p);
    _wireMorePopover(button, popover);
    cell.appendChild(button);
  }
  function _syncRowHealth(p, wrap) {
    if (!wrap || !wrap.isConnected) return;
    const name = wrap.querySelector('.ac-saved-model-name');
    if (!name) return;
    let mark = wrap.querySelector('.ac-saved-notice');
    if (!mark && (rowNotice || p.health)) {
      mark = document.createElement('span');
      mark.className = 'ac-saved-notice';
      mark.title = '';
      tipAnchor(mark, () => {
        const notices = noticesFor(p);
        return notices.length ? { wide: true, html: notices.map(notice => `<div class="ac-saved-notice-part"><b>${esc(notice.title)}</b>` + notice.lines.map(line => `<div class="ac-saved-notice-line">${esc(line)}</div>`).join('') + '</div>').join('') } : null;
      });
      mark.addEventListener('click', event => requestTouchVibration(event));
      name.appendChild(mark);
      noticeIcons.add({ p, mark });
    }
    if (mark) {
      paintNotice({ p, mark });
      if (![...noticeIcons].some(entry => entry.mark === mark)) noticeIcons.add({ p, mark });
    }
    let badge = wrap.querySelector('.ac-health-badge');
    if (p.health && !p.health.active && !lockSays(p)) {
      if (!badge) {
        badge = document.createElement('span');
        badge.className = 'ac-health-badge';
        name.appendChild(badge);
      }
      badge.textContent = p.health.checking ? 'Checking\u2026' : 'Inactive';
    } else if (badge) badge.remove();
    const cell = wrap.querySelector('.ac-saved-roles-cell');
    if (!cell) return;
    if (catalogOnly) {
      _mountCatalogHealthMenu(p, cell);
    } else {
      const button = cell.querySelector('.ac-saved-roles-btn');
      const popover = button?._popover || cell.querySelector('.ac-saved-roles-popover');
      if (popover) {
        _syncHealthSection(popover, p);
        button?._placePopover?.();
      }
    }
  }
  function scheduleHealthPoll() {
    clearTimeout(healthPoll);
    healthPoll = !subscriptionDestroyed && typeof adapter.refreshHealth === 'function' && S.providers.some(p => p.health?.checking)
      ? setTimeout(() => { void pollHealth(); }, 4000)
      : null;
  }
  async function pollHealth() {
    clearTimeout(healthPoll);
    healthPoll = null;
    if (subscriptionDestroyed) return;
    let rows = null;
    try {
      if (typeof adapter.refreshHealth === 'function') {
        const fresh = await adapter.refreshHealth();
        rows = Array.isArray(fresh) ? fresh : fresh?.roster;
      }
    } catch (_) {
      rows = null;
    }
    if (subscriptionDestroyed) return;
    if (Array.isArray(rows)) {
      const health = new Map(rows.map(row => [String(row.entry_id || ''), row.health || null]));
      for (const p of S.providers) {
        const id = String(p.entry_id || '');
        if (!health.has(id)) continue;
        p.health = health.get(id);
        _syncRowHealth(p, saved.querySelector(`.ac-saved-injected[data-mt-uid="${p._uid}"]`));
      }
    }
    scheduleHealthPoll();
  }

  // Build the saved-list header (Model · Usage · (empty for More)) once.
  function _buildSavedHead(cfgAnchor) {
    const head = document.createElement('div');
    head.className = 'list-row ac-saved-head ac-saved-row ac-saved-injected datatable-item datatable-head datatable-row';
    if (!detailCols.length) head.style.gridTemplateColumns = SAVED_GRID;
    // Empty slot for the drag-handle column
    const headLead = document.createElement('span'); headLead.className = 'datatable-lead'; head.appendChild(headLead);
    const headName = document.createElement('span'); headName.className = 'list-text datatable-main';
    if (providerView) {
      // PROVIDER-VIEW: "Models / Providers" switches the list; the view not shown is the link.
      const th = document.createElement('span'); th.className = 'ac-saved-th mt-view-switch';
      const link = (view, text) => {
        const b = document.createElement('button'); b.type = 'button'; b.className = 'mt-view-btn'; b.dataset.view = view; b.textContent = text;
        b.addEventListener('click', (event) => { requestTouchVibration(event); setSavedView(view);
          // Computers come and go: ask again each time their view opens.
          if (view === 'providers' && computersInProviders) loadBridgeClients(); }); return b;
      };
      th.append(link('models', 'Models'), document.createTextNode(' / '), link('providers', 'Providers'));
      headName.appendChild(th); head.appendChild(headName);
    } else { headName.innerHTML = '<span class="ac-saved-th">Model</span>'; head.appendChild(headName); }
    const headUsage = document.createElement('span'); headUsage.className = 'ac-saved-th ac-saved-usage-th';
    headUsage.textContent = 'Usage'; headUsage.title = 'Total tokens in / out and provider cost' + (cells && onModelFocus ? '. Press a model’s usage to show only that model in the chart' : ''); head.appendChild(headUsage);
    const moreHead = document.createElement('span'); moreHead.className = 'ac-saved-more-th datatable-end'; // empty — More button has no header label
    for (const col of detailCols) {
      const th = document.createElement('span'); th.className = 'ac-saved-th ac-saved-col ac-saved-col-th datatable-extra';
      th.dataset.col = col.key; th.textContent = col.label || col.key; th.title = col.title || col.label || '';
      head.appendChild(th);
    }
    head.appendChild(moreHead);
    if (mover) {
      headUsage.dataset.col = 'usage';
      for (const th of head.querySelectorAll('[data-col]')) th.dataset.move = '';
      moreHead.classList.add('has-reset');
      moreHead.append(mover.resetButton());
    }
    saved.insertBefore(head, cfgAnchor);
  }

  // Full (re)build of the saved list. Initial loads render immediately; role,
  // add, and remove changes can opt into keyed layout animation.
  // MODEL-ROW-FOCUS: the usage chart above the table follows whichever saved row the
  // user opens, so the widening box answers "what did THIS model cost over time" —
  // the read the removed per-row chart used to give — and falls back to the whole
  // group once no row is open. Fire-and-forget with a swallowed error: a mount with
  // no sibling chart (or a page whose chart is not up yet) simply has no subscriber.
  function _publishModelFocus(model) {
    // A subscriber refuses the focus when it has nothing to show for that model — the
    // usage chart does that for a model with no recorded usage, keeping its baseline
    // series and showing a note instead of going empty. The row is still open, but the
    // table does not claim the focus, so closing it releases nothing on the chart.
    if (onModelFocus) {
      try { if (onModelFocus(model) === false) return false; } catch (_) {}
    }
    S.focusedModel = model;
    return true;
  }

  function _releaseModelFocus() {
    if (!S.focusedModel) return;
    S.focusedModel = '';
    for (const cell of saved.querySelectorAll('.mt-usage-focus')) cell.setAttribute('aria-pressed', 'false');
    if (onModelFocus) { try { onModelFocus(''); } catch (_) {} }
  }

  // MODEL-ALIASES: a model can stand in for another only for a capability both have.
  const capable = (row, key) => key === 'text_capable' ? row[key] !== false : !!row[key];
  const sharesCapability = (a, b) => [...CAPABILITY_FLAGS.map(flag => flag[3]), 'transcription_capable']
    .some(key => capable(a, key) && capable(b, key));
  // Ordered aliases (or, on the catalog page, catalog backups) of saved model `p`: one line each
  // with up/down/remove, then a dropdown of the other models and a + that appends the chosen one.
  function renderAliases(p, body, key = 'aliases') {
    const backups = key === 'backups';
    // The rows are rebuilt after a change; this one is opened again so that the editor stays in view.
    const editor = aliasEditor(p, key, () => {
      renderSaved();
      saved.querySelector(`.ac-saved-injected[data-mt-uid="${p._uid}"] .ac-saved-name-click`)?.click();
    });
    const label = document.createElement('span');
    label.className = 'ac-model-meta-k'; label.textContent = 'Backups:';
    editor.prepend(label);
    body.querySelector('.ac-model-meta-list').appendChild(editor);
  }
  // The editor itself; `changed` runs after each saved change, to draw it again.
  function aliasEditor(p, key, changed) {
    const backups = key === 'backups';
    const saved = new Map(S.providers.filter(row => row.entry_id).map(row => [String(row.entry_id), row]));
    const aliases = (p[key] || []).filter(id => saved.has(id));
    const button = (label, html, onClick) => {
      const element = document.createElement('button');
      element.type = 'button'; element.className = 'btn btn-sm ac-model-alias-btn';
      element.setAttribute('aria-label', label); element.title = label; element.innerHTML = html;
      element.style.webkitTapHighlightColor = 'transparent';
      element.addEventListener('click', event => { requestTouchVibration(event); onClick(element); });
      return element;
    };
    const save = async (next, control) => {
      const before = p[key];
      p[key] = next; control.disabled = true; _markSaving(control);
      try {
        await saveRoster();
        changed();
      } catch (error) {
        p[key] = before; control.disabled = false;
        _flashSaveCheck(control, false, error?.message || 'Not saved');
      }
    };
    const section = document.createElement('div');
    section.className = 'ac-model-meta-line ac-model-meta-aliases';
    const list = document.createElement('div');
    list.className = 'ac-model-alias-list';
    list.setAttribute('aria-label', `Backups of ${rowDisplayName(p)}`);
    aliases.forEach((id, index) => {
      const row = document.createElement('div');
      row.className = 'ac-model-alias-row';
      const name = document.createElement('span');
      name.className = 'ac-model-alias-name';
      name.textContent = `${index + 1}. ${rowDisplayName(saved.get(id))}`;
      const move = (from, to) => { const next = [...aliases]; next.splice(to, 0, next.splice(from, 1)[0]); return next; };
      const up = button('Move up', icon('chevron-up', { size: '15px' }), el => save(move(index, index - 1), el));
      const down = button('Move down', icon('chevron-down', { size: '15px' }), el => save(move(index, index + 1), el));
      const remove = button('Remove backup', icon('x', { size: '15px' }), el => save(aliases.filter(other => other !== id), el));
      up.disabled = index === 0; down.disabled = index === aliases.length - 1;
      row.append(name, up, down, remove);
      list.appendChild(row);
    });
    const addRow = document.createElement('div');
    addRow.className = 'ac-model-alias-add-row';
    const select = document.createElement('select');
    select.className = 'ac-input ac-model-alias-select';
    select.setAttribute('aria-label', `Model to add as a backup of ${rowDisplayName(p)}`);
    select.add(new Option('Choose a model…', ''));
    for (const [id, row] of saved) {
      if (row === p || aliases.includes(id)) continue;
      const fits = sharesCapability(p, row);
      const option = new Option(rowDisplayName(row) + (fits ? '' : ' (no shared capability)'), id);
      option.disabled = !fits;
      select.add(option);
    }
    const add = button('Add backup', icon('plus', { size: '15px' }), el => save([...aliases, select.value], el));
    add.disabled = true;
    select.addEventListener('change', () => { add.disabled = !select.value; });
    addRow.append(select, add);
    const hint = document.createElement('div');
    hint.className = 'ac-hint';
    hint.textContent = backups
      ? 'When a call on this model fails, it tries these catalog models in order, before the agent\'s own backups, under the agent\'s backup policy.'
      : 'When a call on this model fails, it moves down this list to the next model able to do that call, under the agent\'s backup policy.';
    // No backup-model warning; bridge availability is handled by runtime fallback/backup configuration.
    section.append(list, addRow, hint);
    return section;
  }

  // A bridge model's own switch: when it hits its usage limit with no backup left, the run waits
  // and resumes 60 s after the limit resets. It applies to every agent that uses this model.
  function usageResumeSwitch(p) {
    const toggle = createSwitch({ label: `Resume ${rowDisplayName(p)} after its usage limit resets`,
      value: !!p.auto_resume_on_usage_reset,
      onChange: async on => {
        const before = !!p.auto_resume_on_usage_reset;
        p.auto_resume_on_usage_reset = on; _markSaving(toggle.element);
        try { await saveRoster(); _flashSaveCheck(toggle.element, SAVED); }
        catch (error) {
          p.auto_resume_on_usage_reset = before; toggle.setValue(before);
          _flashSaveCheck(toggle.element, false, error?.message || 'Not saved');
        }
      } });
    return toggle;
  }
  function renderUsageResume(p, body) {
    const section = document.createElement('div');
    section.className = 'ac-model-meta-line ac-model-meta-usage-resume';
    const label = document.createElement('span');
    label.className = 'ac-model-meta-k'; label.textContent = 'Resume after usage limit:';
    const toggle = usageResumeSwitch(p);
    const hint = document.createElement('div');
    hint.className = 'ac-hint';
    hint.textContent = 'When this model reaches its usage limit and no backup is left, the run waits and resumes 60 s after the limit resets, on a fresh session. Applies to every agent using this model.';
    section.append(label, toggle.element, hint);
    body.querySelector('.ac-model-meta-list').appendChild(section);
  }

  function renderSaved({ animate = false, enteringUids = [] } = {}) {
    closeRolesPopover?.();   // its row is about to be rebuilt
    syncAddToggle();
    const before = animate ? _snapshotSavedLayout() : null;
    // MODEL-ROW-FOCUS: this rebuild collapses every row detail, so the chart's
    // single-model focus goes with them. Without this, saving the roster would leave
    // the chart narrowed to a model whose row no longer reads as open.
    _releaseModelFocus();
    saved.querySelectorAll('.ac-saved-injected, .ac-model-catalog-empty, .ac-model-bridge-sharing-standing').forEach(n => n.remove());
    // Every rendered row belongs to this mount's persisted roster.
    // The provider array is the single user-visible order. Roles remain row
    // metadata and are deliberately not used to sort or group models.
    const rows = S.providers.map(p => ({ p, readOnly: false, rolesEditable: !catalogOnly }));
    if (!rows.length) {
      if (catalogReadOnly) {
        const empty = document.createElement('div');
        empty.className = 'ac-model-catalog-empty ac-hint';
        empty.style.margin = '12px 0';
        empty.textContent = 'No models are available in your catalog yet. Add a BYO model or obtain an app entitlement to make models available to your agents.';
        saved.insertBefore(empty, listEnd);
      }
      if (before) _animateSavedLayout(before, enteringUids);
      return;
    }
    // Saved rows sit above the Advanced row, which stays last in its card (or in the footer's own box).
    const cfgAnchor = listEnd;
    _buildSavedHead(cfgAnchor);
    rows.forEach(({ p, readOnly, rolesEditable }) => _buildSavedRow(p, readOnly, false, cfgAnchor, rolesEditable));
    if (providerView) { _buildProviderRows(cfgAnchor); setSavedView(savedViewNow); }
    if (order) { arrangeCells(saved, order.get()); mover.dress(); }
    // Bridge-sharing standing warning removed per request.
    // keep the advanced row pinned last
    (footer || saved).appendChild(advRow);
    // Wire drag-to-reorder on the agent's own rows (not inherited/read-only).
    // The handle is `.ac-saved-drag-handle`; rows are identified by `data-mt-uid`.
    if (!catalogReadOnly) makeRowsReorderable(saved, {
      rowSelector: '.ac-saved-own[data-mt-uid]',
      handleSelector: '.ac-saved-drag-handle',
      dropBefore: listEnd,
      onReorder: (orderedUids) => {
        // Reorder S.providers to match the new DOM order. Inherited rows are
        // read-only and never have a drag handle, so they stay put; only the
        // agent's own rows (which carry _uid matching data-mt-uid) are reordered.
        const uidToIdx = new Map();
        S.providers.forEach((p, i) => uidToIdx.set(String(p._uid), i));
        const ownUids = orderedUids.filter(uid => uidToIdx.has(uid));
        if (!ownUids.length) return;
        // Build the new providers array in the dragged order.
        const reordered = ownUids.map(uid => S.providers[uidToIdx.get(uid)]);
        // Preserve any own-rows that somehow weren't in the DOM (shouldn't
        // happen, but defensive) at the end in their original order.
        const seen = new Set(ownUids);
        S.providers.forEach((p, i) => {
          if (!seen.has(String(p._uid))) reordered.push(p);
        });
        S.providers = reordered;
        saveRoster().catch(error => { setModelStatus(error.message); void reload(); });
      },
    });
    if (before) _animateSavedLayout(before, enteringUids);
  }

  // ── Add / Clear ──
  function nextFreeSlotLabel() {
    const used = [...S.providers]
      .map(p => /^F(\d+)$/i.exec(String(p.display_name || '').trim()))
      .filter(Boolean).map(match => Number(match[1]));
    return `F${(used.length ? Math.max(...used) : 0) + 1}`;
  }
  async function addModel({ free = false } = {}) {
    const platformCatalog = userCatalog && listProvider();
    const provider = free ? 'openrouter' : (platformCatalog ? S.currentProvider : (S.currentProvider === '_custom' ? 'custom' : S.currentProvider));
    const baseUrl = free ? 'https://openrouter.ai/api/v1' : urlInput.value.trim();
    const apiKey = keyInput.value.trim();
    const subscription = isSubscriptionProvider();
    if (free && S.currentProvider !== 'openrouter') return setModelStatus('Select OpenRouter and enter its API key before adding an automatic free slot.');
    if (!subscription && !platformCatalog && !baseUrl) return setModelStatus('Please enter a Base URL');
    if (!subscription && !platformCatalog && !isRelayProvider() && !apiKey) return setModelStatus('Please enter an API Key');
    if (!free && !S.selectedModel) return setModelStatus('Please select a model');
    if (subscription && !matchingSubscriptionRow()?.credential_configured) return setModelStatus('Connect ChatGPT before adding a model.');
    let savedRow = null;
    const capText = S.selCaps.text !== false, capVision = !!S.selCaps.vision, capImage = !!S.selCaps.image, capVoice = !!S.selCaps.voice;
    // The first agent-roster model claims Text so the app has an explicit chat
    // model. Catalog-only mounts have no roles, and subscription entries already
    // carry a server-reserved ID before they can be added.
    const becomesStandard = !catalogOnly && !subscription && capText && !S.providers.length;
    // Platform entries already have server-owned IDs; a catalog model already in this
    // roster is not added twice (see model-add-guard.js).
    const { message: guardMessage } = modelAddGuard({
      platformCatalog, providers: S.providers, selectedModel: S.selectedModel,
    });
    if (guardMessage) return setModelStatus(guardMessage);
    // BRIDGE-ROUTE-CHOICE: a bridge model runs on one computer + route; one row per model and route.
    const bridgeChoice = isBridgeProvider() && typeof adapter.bridgeClients === 'function' ? { ...S.bridgeChoice } : null;
    if (bridgeChoice) {
      if (!bridgeChoice.client || !bridgeChoice.route) return setModelStatus(bridgeAddBlocker() || 'Choose a computer and route first');
      const same = S.providers.find(row => row.provider === provider && row.model === S.selectedModel
        && (row.bridge_clients || [])[0] === bridgeChoice.client && row.bridge_route === bridgeChoice.route);
      if (same) return setModelStatus(`${same.display_name || same.model} already runs this model on that route.`);
    }
    {
      const requestedName = displayNameInput.value.trim() || (free ? nextFreeSlotLabel() : '');
      const conflict = displayNameConflict(requestedName, null, free ? 'openrouter/free' : pickedModelName());
      if (conflict) return setModelStatus(conflict);
      const chosen = S.allModels.find(row => row.id === S.selectedModel) || {};
      const subscriptionConnection = subscription ? matchingSubscriptionRow() : null;
      // Persisted IDs are owned by the server. `_uid` is the only client-side row
      // identity; adapters hydrate `entry_id` into this same object after save.
      const newP = { entry_id: platformCatalog ? S.selectedModel : (subscription && pendingSubscriptionRow?.entry_id ? pendingSubscriptionRow.entry_id : ''), connection_id: subscriptionConnection?.connection_id || '', catalog_source_id: platformCatalog ? S.selectedModel : '', display_name: requestedName, provider, auth_mode: subscription ? 'chatgpt' : 'api_key', base_url: platformCatalog ? '' : (subscription ? 'codex://chatgpt' : baseUrl), api_key: platformCatalog ? '' : apiKey, model: free ? 'openrouter/free' : S.selectedModel, catalog_origin: platformCatalog && provider === 'webagent_catalog' ? 'platform' : 'byo', catalog_name: platformCatalog ? (chosen.catalog_name || chosen.display_name || '') : '', routing_mode: free ? 'openrouter_free' : '', text_capable: free || capText, vision_capable: free ? false : capVision, image_capable: free ? false : capImage, voice_capable: free ? false : capVoice, high_effort_capable: false, credential_scope: subscription ? subscriptionScope : '', credential_configured: subscription ? !!subscriptionConnection?.credential_configured : true, credential_email: subscription ? (subscriptionConnection?.credential_email || '') : '', credential_plan_type: subscription ? (subscriptionConnection?.credential_plan_type || '') : '', _uid: ++S.uid };
      const custom = customProvider();
      if (custom) Object.assign(newP, custom, { untested: !testedCustom.has(JSON.stringify(custom)) });
      newP.video_capable = free ? false : !!chosen.video_capable;
      newP.decision_capable = !!chosen.decision_capable;
      if (pendingEffort) newP.default_effort = pendingEffort;
      if (bridgeChoice) { newP.bridge_clients = [bridgeChoice.client]; newP.bridge_route = bridgeChoice.route; }
      const previousRoles = { ...S.roleAssignments };
      S.providers.push(newP);
      try {
        await saveRoster();
        // Role assignments may only reference persistent IDs. Save the new row
        // first, let the adapter merge the server UUID, then persist Text.
        if (becomesStandard) {
          if (!newP.entry_id) throw new Error('The server did not assign a model entry ID');
          for (const [role, , , , , optional] of DEFAULT_ROLES) if (!optional) S.roleAssignments[role] ??= String(newP.entry_id);
          await saveRoster();
        }
        // #383: the first decision-capable model becomes the Decision default (it can be unmarked).
        if (newP.decision_capable && !S.roleAssignments.decision_default && newP.entry_id
            && !S.providers.some(row => row !== newP && row.decision_capable)) {
          S.roleAssignments.decision_default = String(newP.entry_id);
          await saveRoster();
        }
      } catch (error) {
        S.providers = S.providers.filter(row => row !== newP);
        S.roleAssignments = previousRoles;
        throw error;
      }
      renderSaved({ animate: true, enteringUids: [newP._uid] });
      savedRow = newP;
    }
    if (subscription && pendingSubscriptionRow?.entry_id === savedRow?.entry_id) {
      pendingSubscriptionRow = null;
    }
    setModelStatus(inlineCatalogAdd ? '' : 'Saved', true);
    if (savedRow && !inlineCatalogAdd) suggestCheaperSystemDefault();
    displayNameInput.value = '';
    renderSubscriptionAuth();
    onModelChange();
    return savedRow;
  }
  async function clearModel() {
    keyInput.value = ''; modelSearch.value = ''; S.selectedModel = ''; renderDetectedCaps(null); setModelStatus('');
    displayNameInput.value = '';
    renderSubscriptionAuth();
    renderModelDropdown('');
    onModelChange();
  }

  // ── wire configurator events ──
  provSel.addEventListener('change', () => {
    rememberProvider(S.currentProvider);
    S.currentProvider = provSel.value;
    const saved = S.providerConfigs[S.currentProvider];
    urlInput.value = (saved && saved.base_url) || S.presets[S.currentProvider]?.base_url || '';
    const bridge = isBridgeProvider();
    keyInput.value = ''; keyInput.placeholder = bridge ? 'Generate a link token' : 'sk-...';
    generateLinkBtn.hidden = !bridge;
    // OpenCode bridge note row removed.
    // Bridge-sharing warning removed.
    validatedCredential = ''; clearTimeout(credentialValidationTimer);
    credentialSelect.hidden = true; credentialSelect.replaceChildren(); credentialLabelInput.value = '';
    S.selectedModel = inlineCatalogAdd ? '' : ((saved && saved.model) || '');
    modelSearch.value = inlineCatalogAdd ? '' : S.selectedModel;
    setModelStatus(inlineCatalogAdd ? '' : (S.selectedModel ? `Selected: ${S.selectedModel}` : ''), true);
    renderDetectedCaps(null); S.allModels = [];
    renderModelDropdown(modelSearch.value.toLowerCase());
    renderSubscriptionAuth();
    // The V3 connection bridge starts the device flow on the user's provider
    // selection. A failed request restores Retry verification code.
    if (isSubscriptionProvider() && !activeSubscriptionVerification()
        && !matchingSubscriptionRow()?.credential_configured) startSubscriptionLogin();
    // Offer this provider's saved API keys; typing a new key remains available.
    if (!isSubscriptionProvider() && !isBridgeProvider() && !isRelayProvider()) showCredentialPicker({ quiet: true });
    // A bridge's link secret is never typed or shown: generate it with the provider choice.
    if (isBridgeProvider()) generateLinkBtn.click();
    renderBridgeClients();
    loadModels();
    autosaveSingle(provCheck);
  });
  keyInput.addEventListener('input', () => { modelLoadRevision++; S.allModels = []; renderModelDropdown(modelSearch.value.toLowerCase()); scheduleCredentialValidation(); scheduleFetch(); scheduleAutosave(keyCheck); });
  urlInput.addEventListener('input', () => { modelLoadRevision++; S.allModels = []; renderModelDropdown(modelSearch.value.toLowerCase()); scheduleCredentialValidation(); scheduleFetch(); scheduleAutosave(urlCheck); });
  styleRow.control.addEventListener('change', () => urlInput.dispatchEvent(new Event('input')));
  loadCredentialBtn.addEventListener('click', showCredentialPicker);
  saveCredentialBtn.addEventListener('click', saveCurrentCredential);
  credentialSelect.addEventListener('change', () => applySavedCredential(credentialSelect.value));
  modelSearch.addEventListener('focus', async () => {
    // The panel is already visible; focus only retries the catalog load if needed.
    if (!S.allModels.length && listProvider()) await loadModels();
  });
  modelSearch.addEventListener('input', () => {
    if (opts.manualModelEntry && !listProvider() && !inlineCatalogAdd) {
      S.selectedModel = modelSearch.value.trim(); S.selCaps = {text:true,vision:false,image:false,voice:false}; renderDetectedCaps(null);
    } else if (inlineCatalogAdd) {
      S.selectedModel = '';
      displayNameInput.value = '';
    }
    renderModelDropdown(modelSearch.value.toLowerCase());
  });
  inlineAddBtn.addEventListener('click', async (event) => {
    event.stopPropagation();
    if (catalogAddBusy || !S.selectedModel) return;
    const blocker = bridgeAddBlocker();
    inlinePairNote.textContent = blocker;
    inlinePairNote.hidden = !blocker;
    if (blocker) return;
    catalogAddBusy = true;
    inlineAddBtn.disabled = true;
    try {
      const saved = await addModel();
      if (saved) {
        S.selectedModel = '';
        modelSearch.value = '';
        displayNameInput.value = '';
        renderDetectedCaps(null);
        setModelStatus('');
      }
    } catch (error) {
      setModelStatus(error?.message || 'Unable to add model');
    } finally {
      catalogAddBusy = false;
      renderModelDropdown(modelSearch.value.toLowerCase());
    }
  });
  async function submitModel(options = {}) {
    if (addBtn.disabled) return;
    addBtn.disabled = true; freeBtn.disabled = true;
    markSaving(modelCheck);
    try {
      const saved = await addModel(options);
      if (saved) flashCheck(modelCheck, SAVED);
      else { modelCheck.innerHTML = ''; }
    } catch (error) {
      setModelStatus(error?.message || 'Unable to save model');
      flashCheck(modelCheck, false, error?.message || 'Save failed');
    } finally { addBtn.disabled = false; freeBtn.disabled = false; }
  }
  addBtn.addEventListener('click', () => submitModel());
  freeBtn.addEventListener('click', () => submitModel({ free: true }));
  clearBtn.addEventListener('click', clearModel);
  advToggle.addEventListener('click', () => {
    const expanded = advRow.classList.toggle('expanded');
    if (expanded) void renderSavedCredentials();
    unfold(advBody, expanded);
  });

  // ── load / reload ──
  // Progressive load: show the table FRAME immediately (kept collapsed, so only
  // the slim +/advanced action row is visible) with a lightweight inline spinner
  // over the saved-models area — instead of hiding the whole panel behind one
  // centered spinner until the per-user config read returns.
  //
  // The provider list (fetchPresets — has an INSTANT local fallback) and the saved
  // config (the slow per-user vault+DB read) are INDEPENDENT, so they're fetched
  // together rather than one after the other; the config read, in turn, is a
  // single combined bundle (see the admin adapter) instead of two round-trips.
  async function reload() {
    // Usage can be cleared or reset between loads.
    for (const key of Object.keys(usageCache)) delete usageCache[key];
    for (const key of Object.keys(usagePending)) delete usagePending[key];
    table.style.display = '';
    refreshAddPairHint();
    // Show skeleton immediately so the user sees structure (header + phantom rows)
    // instead of just the Advanced/+ buttons during the async fetch.
    if (skelRoot) skelRoot.style.display = '';
    try {
      const [presets, cfg] = await Promise.all([
        Promise.resolve(fetchPresets()).catch(() => ({})),
        Promise.resolve(adapter.loadConfig()).catch((e) => { console.warn('DEBUG-TAG: model-table: load failed', e); return {}; }),
      ]);
      if (subscriptionDestroyed) return;
      // Hide skeleton before rendering real data so there's no overlap flash
      if (skelRoot) skelRoot.style.display = 'none';
      S.presets = presets || {};
      provSel.innerHTML = '';
      const appendProviderOption = (key, preset) => {
        if (preset.listed === false && key !== cfg.provider) return;
        const option = document.createElement('option');
        option.value = key;
        option.textContent = optionText(preset);
        option.disabled = preset.broken === true;
        provSel.appendChild(option);
      };
      if (userCatalog) {
        // User catalog ordering is intentional: app catalog first, Custom
        // second, then explicit BYO providers. Do not make all providers look
        // like platform catalog sources.
        if (S.presets.webagent_catalog) appendProviderOption('webagent_catalog', S.presets.webagent_catalog);
        if (S.presets.my_models) appendProviderOption('my_models', S.presets.my_models);
        const custom = document.createElement('option'); custom.value = '_custom'; custom.textContent = 'Custom'; provSel.appendChild(custom);
        for (const [key, preset] of Object.entries(S.presets)) {
          if (!LIST_PROVIDERS.has(key)) appendProviderOption(key, preset);
        }
      } else {
        for (const [key, preset] of Object.entries(S.presets)) appendProviderOption(key, preset);
        // The Model Catalog takes only providers with a settings file.
        if (adapter.customProvider !== false) {
          const custom = document.createElement('option'); custom.value = '_custom'; custom.textContent = 'Custom'; provSel.appendChild(custom);
        }
      }

      S.providerConfigs = cfg.providerConfigs || {};
      S.currentProvider = (cfg.provider && S.presets[cfg.provider])
        ? cfg.provider
        : (userCatalog && S.presets.webagent_catalog ? 'webagent_catalog' : adapter.customProvider === false ? provSel.options[0]?.value || '' : '_custom');
      provSel.value = S.currentProvider;
      urlInput.value = cfg.base_url || '';
      keyInput.value = cfg.api_key || '';
      S.selectedModel = inlineCatalogAdd ? '' : (cfg.model || '');
      modelSearch.value = inlineCatalogAdd ? '' : S.selectedModel;
      S.selCaps = { text: cfg.text_capable !== false, vision: !!cfg.vision_capable, image: !!cfg.image_capable, voice: !!cfg.voice_capable };
      renderDetectedCaps(S.selectedModel ? { text_capable: S.selCaps.text, vision_capable: S.selCaps.vision, image_capable: S.selCaps.image, voice_capable: S.selCaps.voice } : null);
      setModelStatus(S.selectedModel ? `Selected: ${S.selectedModel}` : '', true);

      const norm = (p) => ({
        entry_id: p.entry_id || '',
        connection_id: p.connection_id || '',
        catalog_source_id: p.catalog_source_id || '',
        aliases: Array.isArray(p.aliases) ? p.aliases.map(String) : [],
        // A catalog model's catalog backups (catalog page) and a bridge model's usage-limit resume.
        backups: Array.isArray(p.backups) ? p.backups.map(String) : [],
        auto_resume_on_usage_reset: !!p.auto_resume_on_usage_reset,
        // A catalog model that only administrators may pay for (catalog page).
        administrators_only: !!p.administrators_only,
        // The row's own default effort and compaction limits: a save writes every row's back,
        // so dropping them here would clear them on the next unrelated save.
        default_effort: p.default_effort || '',
        compaction: p.compaction && typeof p.compaction === 'object' ? { ...p.compaction } : null,
        catalog_effort: p.catalog_effort || '',
        bridge_clients: Array.isArray(p.bridge_clients) ? p.bridge_clients.map(String) : [],
        bridge_route: p.bridge_route || '',
        display_name: p.display_name || '',
        // MODEL-NAME-LEVELS: the catalog's own model name for a catalog row (its
        // authored alias). Blank on a BYO row, whose model name is the real model id.
        catalog_name: p.catalog_name || '',
        // MODEL-CATALOG-IDENTITY: keep the catalog marker on the normalized row.
        // Without it, catalog-adopted rows are indistinguishable from BYO rows in
        // S.providers, so catalog presentation never fires and the My Agents save
        // path computes an empty platform_entry_ids set.
        catalog_origin: p.catalog_origin || '',
        locked: p.locked || '',
        // An agent-derived BYO row is shown as available but is not part of the
        // account roster write lane (the adapter retains it for display only).
        catalog_entry_source: p.catalog_entry_source || '',
        // The caller's own saved model, which the row's More menu can delete from My Models.
        own_entry: !!p.own_entry,
        provider: p.provider || 'openrouter', auth_mode: p.auth_mode || (p.provider === 'openai_subscription' ? 'chatgpt' : 'api_key'), base_url: p.base_url || '', api_key: p.api_key || '', model: p.model || '',
        ...(p.api_style ? { api_style: p.api_style, untested: p.untested === true } : {}),
        decision_capable: !!p.decision_capable, text_capable: p.text_capable !== false, vision_capable: !!p.vision_capable,
        image_capable: !!p.image_capable,
        high_effort_capable: !!p.high_effort_capable, voice_capable: !!p.voice_capable, video_capable: !!p.video_capable,
        routing_mode: p.routing_mode || '',
        credential_scope: p.credential_scope || (p.provider === 'openai_subscription' ? subscriptionScope : ''),
        credential_configured: !!p.credential_configured,
        credential_suffix: p.credential_suffix || '',
        credential_email: p.credential_email || '',
        credential_plan_type: p.credential_plan_type || '',
        use_for_system: !!p.use_for_system,
        use_for_voice: !!p.use_for_voice,
        health: p.health || null, _uid: ++S.uid,
      });
      S.providers = (Array.isArray(cfg.roster) ? cfg.roster : []).map(norm);
      scheduleHealthPoll();
      // MODEL-LEGEND-ALIAS: publish the normalised roster so the sibling analytics
      // chart can replace raw model ids with the display names shown on these rows.
      if (onRoster) { try { onRoster(S.providers); } catch (_) {} }
      S.roleAssignments = (cfg.role_assignments && typeof cfg.role_assignments === 'object')
        ? { ...cfg.role_assignments } : {};
      S.defaultEntryId = userCatalog ? String(cfg.default_entry_id || '') : '';
      // Per-agent table: inherited (app-default) rows ALWAYS stay visible, even
      // when the agent also owns a row for the same (provider|base_url|model) —
      // the redundant pair is intentional, so the agent admin can see the app
      // default and their own copy side by side. The backend union keeps the
      // agent's own row authoritative for that model at runtime; editing roles
      // on the inherited row still materializes a per-agent override.
      renderSaved();
      refreshAddPairHint();
      renderSubscriptionAuth();
      if (userCatalog || isSubscriptionProvider() || keyInput.value) loadModels();
    } catch (e) {
      console.warn('DEBUG-TAG: model-table: render failed', e);
    } finally {
      table.style.display = '';   // frame was shown up front; nothing to un-hide
    }
  }

  function destroy() {
    subscriptionDestroyed = true;
    saved.__reorderCleanup?.();
    clearTimeout(fetchDebounce); clearTimeout(autosaveDebounce); clearTimeout(healthPoll);
    subscriptionCountdownHandles.forEach(timer => clearInterval(timer));
    subscriptionCountdownHandles.clear();
    closeRolesPopover?.();
    docListeners.forEach(([t, fn]) => document.removeEventListener(t, fn));
    modelDd.remove();
    clearTimeout(credentialValidationTimer);
    bridgeComputers?.destroy();
    pairing?.destroy();
    mover?.destroy();
    dataTable?.destroy();
    host.innerHTML = '';
  }

  reload();
  return { reload, destroy, refreshColumns, refreshNotices, getState: () => ({ ...S }) };
}
