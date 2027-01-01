'use strict';

import { advanceDeleteBtn, resetDeleteBtn } from './delete-control.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { isNarrow } from '../narrow/narrow.js';
import { createChartTouch } from './chart-touch.js';
import { HEIGHT, barMark, barPath, esc, formatTokens, niceStep, placePanel } from './chart-kit.js';

/**
 * Model usage chart: a standalone panel the Models pages mount beside the shared
 * model table. The chart is deliberately independent of model-table.js because
 * the admin catalog needs a cross-model comparison rather than one row's history.
 *
 * USAGE-CHART-LAYOUT: one header and one list. The header carries the range total
 * (or the focused day's total) and the range control; the list under the plot is
 * both the legend and the per-series figures, so nothing floats over the bars.
 * With `legendPanel` neither is drawn: one panel over the plot carries the total, the dates and the
 * figure per series, for the whole range at rest and for the bar being pointed at or pressed.
 */

const DRAG_THRESHOLD = 6;
// The theme's categorical chart hues (--chart-1 … --chart-6, checked for colour
// blindness in both themes). A chart shows at most this many named series; the
// rest share one grey "Other" series, so a colour never repeats.
const PALETTE_SIZE = 6;
const OTHER = '__other__';
const OTHER_COLOR = 'var(--fg-4)';
const PHONE_ROWS = 4;
const DAY_MS = 86_400_000;
const MAX_CUSTOM_DAYS = 3660;
// Plural / singular nouns per grouping, shared by the list's accessible name and
// the empty-state sentence so the two can never drift apart.
const GROUP_NOUNS = { models: 'Models', sessions: 'Sessions', agents: 'Agents' };
const GROUP_NOUN = { models: 'model', sessions: 'session', agents: 'agent' };

function formatCost(value) {
  const n = Number(value || 0);
  if (n === 0) return '$0';
  if (n < 0.01) return `$${n.toFixed(4)}`;
  return `$${n.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

// Scale labels must fit a narrow gutter: $1.2K, $50, $2.5, $0.05.
function formatAxisCost(value) {
  const n = Number(value || 0);
  if (n >= 1000) return `$${formatTokens(n)}`;
  if (n >= 1) return `$${Number(n.toFixed(1))}`;
  return `$${Number(n.toPrecision(2))}`;
}

function isoDay(ms) { return new Date(ms).toISOString().slice(0, 10); }
function dayMs(iso) { return Date.parse(`${iso}T00:00:00Z`); }
function shortDay(iso, weekday = false) {
  const ms = dayMs(iso);
  if (!Number.isFinite(ms)) return String(iso || '');
  return new Date(ms).toLocaleDateString('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', ...(weekday ? { weekday: 'short' } : {}) });
}
function rangeText(from, to) {
  if (from === to) return shortDay(from);
  const a = shortDay(from), b = shortDay(to);
  // "Dec 7 – 13" when both ends share a month, else "Nov 28 – Dec 4".
  return from.slice(0, 7) === to.slice(0, 7) ? `${a} – ${b.split(' ')[1]}` : `${a} – ${b}`;
}
function hash(text) {
  let h = 0;
  for (const ch of String(text)) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return h;
}

let analyticsInstanceCount = 0;

export function initModelAnalytics(host, { fetchFn, apiPath, scope = 'global', agentId = '', description = '', costNote = '', modelsOnly = false, legendPanel = false, frameless = false, onHistoryCleared = null }) {
  if (!host || host.dataset.modelAnalyticsMounted === '1') return null;
  host.dataset.modelAnalyticsMounted = '1';
  const instanceId = ++analyticsInstanceCount;
  const idBase = `ac-model-analytics-${instanceId}`;
  let payload = null;
  let metric = 'tokens';
  let interval = 'day';
  let loadVersion = 0;
  // 'stacked' draws one bar per bucket whose segments are the series; 'lines'
  // draws one line per series, which stays readable when the series cross.
  let layout = 'stacked';
  // models | sessions | agents — what the totals are broken down by.
  let groupBy = 'models';
  // USAGE-CHART-RANGE: the per-day view always spans whole calendar days, padded
  // with empty days, so a new agent with two days of use still sees a full week.
  // 'week' (the default) is the last 7 days, 'month' the last 28, and 'custom' is
  // customRange {from, to} as YYYY-MM-DD (UTC).
  let rangeMode = 'week';
  let customRange = null;
  let visibleModels = null;
  let selectedBuckets = null;
  let geometry = null;
  let view = null;
  let focusedBucket = -1;
  // LEGEND-PANEL: the pressed bucket, which the panel stays on, or -1, and the press in progress.
  let pickedBucket = -1;
  let press = null;
  const touch = createChartTouch();
  let listOpen = false;
  // Active x-axis band drag: {x0, width} in band-local pixels, or null.
  let rangeDrag = null;
  // Live pointers over the plot, keyed by pointerId, plus the state of an
  // in-progress two-finger pinch.
  const activePointers = new Map();
  let pinch = null;
  let suppressPopoverUntil = 0;
  // MODEL-LEGEND-ALIAS: model id → display name, supplied by the sibling model
  // table after each roster load, in roster order. Empty until that table reports
  // in, and empty for any model the roster does not cover; both fall back to the id.
  let modelLabels = new Map();
  // USAGE-CHART-COLOURS: a series keeps the colour it was first given for as long
  // as the chart lives, so a model is the same colour per day, per hour and after
  // a range change. Only a clash among the series on screen moves one.
  const colorMemory = new Map();

  host.innerHTML = `
    <section class="${frameless ? 'is-frameless' : 'card'} ac-model-analytics" aria-label="Usage chart">
      <header class="ac-model-analytics-head">
        <div class="ac-model-analytics-sum" data-model-analytics-sum><b></b><span></span></div>
        <div class="ac-model-analytics-controls" aria-label="Chart controls">
          <div class="ac-model-analytics-toggle ac-model-analytics-range" role="radiogroup" aria-label="Date range"><button type="button" class="btn btn-sm active" role="radio" aria-checked="true" data-model-analytics-range="week">Week</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-range="month">4 weeks</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-range="custom" data-chart-popover="range" aria-haspopup="true">Custom</button></div>
          <button type="button" class="ac-model-analytics-reset-range" data-model-analytics-reset-range aria-label="Show the whole range again" title="Show the whole range again" hidden><svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M13.5 7.25A5.7 5.7 0 1 1 11.9 3.2"></path><path d="M12 1.75v3.1H8.9"></path></svg></button>
          <button type="button" class="ac-model-analytics-more" data-chart-popover="more" aria-label="More chart options" aria-haspopup="true" title="More chart options"><svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><circle cx="8" cy="3.2" r="1.45"></circle><circle cx="8" cy="8" r="1.45"></circle><circle cx="8" cy="12.8" r="1.45"></circle></svg></button>
        </div>
      </header>

      <div class="ac-model-analytics-popover" id="${idBase}-range" popover="auto">
        <span class="ac-model-analytics-menu-label">Custom range (UTC)</span>
        <div data-model-analytics-custom>
        <div class="ac-model-analytics-dates"><label>From <input type="date" class="ac-input ac-input-sm" data-model-analytics-from></label><label>To <input type="date" class="ac-input ac-input-sm" data-model-analytics-to></label></div>
        <div class="ac-model-analytics-popover-actions"><button type="button" class="btn btn-sm" data-model-analytics-all>All history</button><button type="button" class="btn btn-sm btn-primary" data-model-analytics-apply>Show</button></div>
        </div>
      </div>
      <div class="ac-model-analytics-popover" id="${idBase}-models" popover="auto"><span class="ac-model-analytics-menu-label" data-model-analytics-picker-title>Show</span><div data-model-analytics-models></div></div>
      <div class="ac-model-analytics-popover" id="${idBase}-more" popover="auto">
        <div class="ac-model-analytics-menu-group">
          <label>Time interval <select class="ac-input ac-input-sm" data-model-analytics-interval aria-label="Time interval"><option value="minute">Per minute · past hour</option><option value="hour">Per hour · past 2 days</option><option value="day" selected>Per day</option></select></label>
          <span class="ac-model-analytics-menu-label">Times shown in UTC</span>
        </div>
        <hr class="ac-model-analytics-sep">
        <div class="ac-model-analytics-menu-group">
          <span class="ac-model-analytics-menu-label">Metric</span>
          <div class="ac-model-analytics-toggle" role="radiogroup" aria-label="Metric"><button type="button" class="btn btn-sm active" role="radio" aria-checked="true" data-model-analytics-metric="tokens">Tokens</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-metric="cost">Cost</button></div>
        </div>
        <hr class="ac-model-analytics-sep">
        <div class="ac-model-analytics-menu-group">
          <span class="ac-model-analytics-menu-label">Chart</span>
          <div class="ac-model-analytics-toggle" role="radiogroup" aria-label="Chart"><button type="button" class="btn btn-sm active" role="radio" aria-checked="true" data-model-analytics-layout="stacked">Stacked bars</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-layout="lines">Lines</button></div>
        </div>
        <hr class="ac-model-analytics-sep">
        <div class="ac-model-analytics-menu-group">
          <span class="ac-model-analytics-menu-label">Group by</span>
          <div class="ac-model-analytics-toggle" role="radiogroup" aria-label="Group by"><button type="button" class="btn btn-sm active" role="radio" aria-checked="true" data-model-analytics-group="models">Models</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-group="sessions">Sessions</button><button type="button" class="btn btn-sm" role="radio" aria-checked="false" data-model-analytics-group="agents">Agents</button></div>
        </div>
      </div>
      <div class="ac-model-analytics-chart" aria-live="polite"></div>
      <p class="ac-hint" data-model-analytics-note hidden></p>
    </section>`;
  // What the cost figures are: the page's own words, or that the server left catalog models out.
  const noteLine = host.querySelector('[data-model-analytics-note]');
  const sayCosts = text => { noteLine.textContent = text; noteLine.hidden = !text; };
  sayCosts(costNote);

  // The app Model Catalog shows catalog models only: agent and session breakdowns
  // belong to the agents' owners, so it offers no Group by choice.
  if (modelsOnly) {
    const group = host.querySelector('[aria-label="Group by"]').closest('.ac-model-analytics-menu-group');
    group.previousElementSibling.remove();
    group.remove();
  }
  if (legendPanel) {
    host.querySelector('.ac-model-analytics').classList.add('has-legend-panel');
    host.querySelector('[data-model-analytics-sum]').remove();
    // USAGE-CHART-RANGE: the menu offers the header's ranges, Custom with its dates right there. A
    // narrow chart's header shows only the range in use, as a button that opens this menu.
    host.querySelector('[data-model-analytics-interval]').closest('.ac-model-analytics-menu-group').innerHTML = `
      <label>Date range <select class="ac-input ac-input-sm" data-model-analytics-range-select aria-label="Date range"><option value="week">Week</option><option value="month">4 weeks</option><option value="custom">Custom</option></select></label>
      <div data-model-analytics-custom-slot hidden></div>
      <span class="ac-model-analytics-menu-label">Days are in UTC</span>`;
    host.querySelector('.ac-model-analytics-range').insertAdjacentHTML('afterend', '<div class="ac-model-analytics-toggle ac-model-analytics-range-now"><button type="button" class="btn btn-sm active" data-chart-popover="more" aria-haspopup="true"></button></div>');
    // The list's rows used to open this choice; the chart menu does now.
    host.querySelector(`#${idBase}-more`).insertAdjacentHTML('beforeend', `<hr class="ac-model-analytics-sep"><button type="button" class="btn btn-sm" data-chart-popover="models">Choose models to show</button>`);
  }
  if (description) host.querySelector('.ac-model-analytics').setAttribute('aria-description', description);
  const chart = host.querySelector('.ac-model-analytics-chart');
  const sum = host.querySelector('[data-model-analytics-sum]');
  const rangeToggle = host.querySelector('.ac-model-analytics-range');
  const rangeSelect = host.querySelector('[data-model-analytics-range-select]');
  const customSlot = host.querySelector('[data-model-analytics-custom-slot]');
  const customFields = host.querySelector('[data-model-analytics-custom]');
  const rangeNow = host.querySelector('.ac-model-analytics-range-now button');
  const rangeButtons = [...rangeToggle.querySelectorAll('[data-model-analytics-range]')];
  const metricButtons = [...host.querySelectorAll('[data-model-analytics-metric]')];
  const layoutButtons = [...host.querySelectorAll('[data-model-analytics-layout]')];
  const groupButtons = [...host.querySelectorAll('[data-model-analytics-group]')];
  const fromInput = host.querySelector('[data-model-analytics-from]');
  const toInput = host.querySelector('[data-model-analytics-to]');
  // The reset-range control lives in the header beside the chart menu; only its
  // visibility changes between renders so it never shifts position.
  const resetButton = host.querySelector('[data-model-analytics-reset-range]');

  function setRadio(buttons, selected) {
    buttons.forEach(item => {
      const on = item === selected;
      item.classList.toggle('active', on);
      item.setAttribute('aria-checked', String(on));
    });
  }

  function circleXIcon() {
    return '<svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><circle cx="8" cy="8" r="6.1"></circle><path d="m5.7 5.7 4.6 4.6m0-4.6-4.6 4.6"></path></svg>';
  }

  function resetHistoryClearBtn(button, model) {
    if (!button) return;
    clearTimeout(button._modelHistoryTimer);
    resetDeleteBtn(button, {
      size: '14px',
      title: `Clear ${model} history`,
      label: `Clear ${model} usage history`,
    });
    button.innerHTML = circleXIcon();
  }

  function resetHistoryClearButtons(except = null) {
    host.querySelectorAll('[data-model-history-clear]').forEach(button => {
      if (button !== except) resetHistoryClearBtn(button, button.dataset.modelHistoryClear || 'model');
    });
  }

  // The API supplies display labels for the opaque session/agent ids. Titles are
  // not always resolvable, and a raw 36-character uuid is unreadable, so an
  // unresolved id is shortened to a recognisable prefix instead.
  function seriesLabel(series) {
    if (series === OTHER) return view?.otherLabel || 'Other';
    // MODEL-LEGEND-ALIAS: under the Models grouping a series is a model id, and the
    // model table mounted alongside this chart already knows its display name.
    if (groupBy === 'models') {
      const alias = modelLabels.get(series);
      if (alias) return String(alias);
    }
    const labels = payload?.series_labels;
    const label = labels && labels[series];
    if (label) return String(label);
    const raw = String(series);
    return raw.length > 16 ? `${raw.slice(0, 8)}…` : raw;
  }

  function colorOf(series) {
    if (series === OTHER) return OTHER_COLOR;
    const slot = colorMemory.get(`${groupBy}|${series}`);
    return `var(--chart-${(slot ?? 0) + 1})`;
  }

  // Give each shown series a palette slot: the slot it had before, else the one
  // its roster position (or its name) prefers, else the first free one.
  function assignColors(shown) {
    const taken = new Set();
    const roster = [...modelLabels.keys()];
    shown.forEach(series => {
      const key = `${groupBy}|${series}`;
      let slot = colorMemory.get(key);
      if (slot == null || taken.has(slot)) {
        const rosterIndex = groupBy === 'models' ? roster.indexOf(series) : -1;
        const preferred = (rosterIndex >= 0 ? rosterIndex : hash(series)) % PALETTE_SIZE;
        slot = preferred;
        for (let i = 0; i < PALETTE_SIZE && taken.has(slot); i += 1) slot = (preferred + i + 1) % PALETTE_SIZE;
      }
      taken.add(slot);
      colorMemory.set(key, slot);
    });
  }

  // Catmull-Rom through the actual values, emitted as cubic Beziers, so the curve
  // passes exactly through every point while bending between them.
  function smoothPath(points) {
    if (points.length < 2) return '';
    let path = `M ${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
    curveSegments(points).forEach(s => {
      path += ` C${s.c1x.toFixed(1)} ${s.c1y.toFixed(1)} ${s.c2x.toFixed(1)} ${s.c2y.toFixed(1)} ${s.x1.toFixed(1)} ${s.y1.toFixed(1)}`;
    });
    return path;
  }

  // The same tangents smoothPath emits, kept as numbers so the curve can be
  // evaluated at any x rather than only at the knots.
  function curveSegments(points) {
    const segments = [];
    for (let i = 0; i < points.length - 1; i += 1) {
      const p0 = points[i - 1] || points[i];
      const p1 = points[i];
      const p2 = points[i + 1];
      const p3 = points[i + 2] || p2;
      segments.push({
        x0: p1[0], y0: p1[1],
        c1x: p1[0] + (p2[0] - p0[0]) / 6, c1y: p1[1] + (p2[1] - p0[1]) / 6,
        c2x: p2[0] - (p3[0] - p1[0]) / 6, c2y: p2[1] - (p3[1] - p1[1]) / 6,
        x1: p2[0], y1: p2[1],
      });
    }
    return segments;
  }

  function cubicAt(a, b, c, d, t) {
    const u = 1 - t;
    return u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d;
  }

  function segmentYAt(segment, x) {
    let lo = 0;
    let hi = 1;
    for (let i = 0; i < 24; i += 1) {
      const mid = (lo + hi) / 2;
      if (cubicAt(segment.x0, segment.c1x, segment.c2x, segment.x1, mid) < x) lo = mid; else hi = mid;
    }
    const t = (lo + hi) / 2;
    return cubicAt(segment.y0, segment.c1y, segment.c2y, segment.y1, t);
  }

  // Where a vertical line at x meets the uppermost curve, plus which line it landed
  // on — the node takes that line's own colour.
  function curveTopAt(lines, x) {
    let top = null;
    lines.forEach((line, lineIndex) => {
      const segments = line.segments;
      if (!segments?.length) return;
      const clamped = Math.max(segments[0].x0, Math.min(segments[segments.length - 1].x1, x));
      const segment = segments.find(item => clamped <= item.x1) || segments[segments.length - 1];
      const y = segmentYAt(segment, clamped);
      if (top == null || y < top.y) top = { y, lineIndex };
    });
    return top;
  }

  // USAGE-CHART-RANGE: the per-day window as consecutive calendar days, ending
  // today (UTC) or on the last day the server reported, whichever is later. Days
  // with no usage are filled in empty, so the bars keep one width.
  function dayWindow() {
    const available = Array.isArray(payload?.days) ? payload.days : [];
    const byDate = new Map(available.map(day => [String(day?.date || '').slice(0, 10), day]));
    const today = isoDay(Date.now());
    const last = available.length ? String(available[available.length - 1]?.date || '').slice(0, 10) : '';
    const end = last > today ? last : today;
    let from;
    let to = end;
    if (rangeMode === 'custom' && customRange) ({ from, to } = customRange);
    else from = isoDay(dayMs(end) - ((rangeMode === 'month' ? 28 : 7) - 1) * DAY_MS);
    const days = [];
    for (let ms = dayMs(from), stop = dayMs(to); ms <= stop && days.length < MAX_CUSTOM_DAYS; ms += DAY_MS) {
      const date = isoDay(ms);
      days.push(byDate.get(date) || { date, models: {} });
    }
    return { days, from, to };
  }

  function firstUsedDay() {
    const available = Array.isArray(payload?.days) ? payload.days : [];
    const used = available.find(day => Object.values(day?.models || {}).some(v => Number(v?.usage_tokens) > 0 || Number(v?.cost_usd) > 0));
    return used ? String(used.date).slice(0, 10) : '';
  }

  function activeDays() {
    const base = interval === 'day' ? dayWindow().days : (Array.isArray(payload?.days) ? payload.days : []);
    if (!selectedBuckets) return { base, days: base };
    const [from, to] = selectedBuckets;
    return { base, days: base.slice(from, to + 1) };
  }

  function valueOf(day, series, key) {
    if (series === OTHER) return view.rest.reduce((sum, item) => sum + (Number(day?.models?.[item]?.[key]) || 0), 0);
    return Number(day?.models?.[series]?.[key]) || 0;
  }

  // USAGE-CHART-TOP: rank the visible series by their total over the whole range
  // (not the zoomed slice, so zooming never reshuffles the list), keep the busiest
  // that the palette can colour, and fold the rest into one grey "Other".
  function buildView(base, key) {
    const allSeries = Array.isArray(payload?.models) ? payload.models : [];
    const candidates = allSeries.filter(item => !visibleModels || visibleModels.has(item));
    const ranked = candidates
      .map(item => ({ item, total: base.reduce((sum, day) => sum + (Number(day?.models?.[item]?.[key]) || 0), 0) }))
      .filter(entry => entry.total > 0)
      .sort((a, b) => b.total - a.total)
      .map(entry => entry.item);
    const named = ranked.length > PALETTE_SIZE ? ranked.slice(0, PALETTE_SIZE) : ranked;
    const rest = ranked.slice(named.length);
    assignColors(named);
    const noun = rest.length === 1 ? GROUP_NOUN[groupBy] : `${GROUP_NOUN[groupBy]}s`;
    return { named, rest, series: rest.length ? [...named, OTHER] : named, otherLabel: `${rest.length} other ${noun}` };
  }

  function bucketLabel(day, long = false) {
    const date = String(day?.date || '');
    if (interval === 'day') return shortDay(date.slice(0, 10), long);
    const time = date.slice(11, 16);
    return long ? `${shortDay(date.slice(0, 10))}, ${time} UTC` : time;
  }

  function windowLabel(days) {
    if (!days.length) return '';
    if (interval !== 'day') {
      const span = interval === 'minute' ? 'Past hour, per minute' : 'Past 2 days, per hour';
      return selectedBuckets ? `${bucketLabel(days[0], true)} – ${bucketLabel(days[days.length - 1])} UTC` : `${span} (UTC)`;
    }
    return rangeText(String(days[0].date).slice(0, 10), String(days[days.length - 1].date).slice(0, 10));
  }

  // The header figure: the range total at rest, or the focused bucket's total. The
  // chosen metric leads; the other metric and the dates follow in small type.
  function paintSum(days, label) {
    const allSeries = view ? [...view.named, ...view.rest] : [];
    const total = key => days.reduce((sum, day) => sum + allSeries.reduce((s, item) => s + (Number(day?.models?.[item]?.[key]) || 0), 0), 0);
    const tokens = formatTokens(total('usage_tokens'));
    const cost = formatCost(total('cost_usd'));
    const [lead, other] = metric === 'cost' ? [cost, `${tokens} tokens`] : [`${tokens} tokens`, cost];
    if (legendPanel) { paintPanel(days, { lead, other, label }); return; }
    sum.querySelector('b').textContent = lead;
    // Calls that reviewed incoming messages; they belong to no chat.
    const reviews = total('review_tokens');
    sum.querySelector('span').textContent = `${other} · ${label}${reviews > 0 ? ` · ${formatTokens(reviews)} tokens for message review` : ''}`;
  }

  function paintList(days) {
    const list = chart.querySelector('.ac-model-analytics-list');
    if (!list || !view) return;
    list.querySelectorAll('[data-model-series]').forEach(row => {
      const series = row.dataset.modelSeries;
      const value = days.reduce((total, day) => total + valueOf(day, series, geometry.key), 0);
      const cell = row.querySelector('b');
      cell.textContent = value > 0 ? geometry.formatter(value) : '–';
      row.classList.toggle('is-zero', value <= 0);
    });
  }

  function showRange() {
    focusedBucket = -1;
    clearPick();
    if (!geometry) return;
    paintSum(geometry.days, windowLabel(geometry.days));
    paintList(geometry.days);
    chart.querySelector('.ac-model-analytics-list')?.classList.remove('is-focused');
  }

  function showBucket(bucket) {
    if (!geometry || bucket === focusedBucket) return;
    focusedBucket = bucket;
    const day = geometry.days[bucket];
    paintSum([day], bucketLabel(day, true));
    paintList([day]);
    chart.querySelector('.ac-model-analytics-list')?.classList.add('is-focused');
  }

  function clearPick() {
    pickedBucket = -1;
    chart.querySelector('.ac-model-analytics-picked')?.remove();
  }

  // LEGEND-PANEL: the total, the dates and the figure per series, over the plot at one edge of the
  // card. For a bar it takes the edge with more room beside that bar and never reaches it, and a mouse
  // goes through it to the bars. At rest it sits higher, level with the range buttons where there is
  // room beside them, and holds a mouse that is on it; a narrow chart keeps it over the plot, at the
  // edge whose half has less usage.
  function paintPanel(days, { lead, other, label }) {
    const plot = geometry && chart.querySelector('.ac-model-analytics-plot');
    if (!plot) return;
    const { n, W, series, key, formatter } = geometry;
    let panel = plot.querySelector('.ac-model-analytics-panel');
    if (!panel) {
      panel = document.createElement('div');
      panel.className = 'ac-model-analytics-tip ac-model-analytics-panel';
      plot.append(panel);
    }
    const values = series.map(item => ({ item, value: days.reduce((total, day) => total + valueOf(day, item, key), 0) })).filter(part => part.value > 0);
    panel.innerHTML = `<div class="ac-model-analytics-panel-sum"><b>${esc(lead)}</b> <span>${esc(other)}</span></div><div class="ac-model-analytics-tip-date">${esc(label)}</div>`
      + values.map(({ item, value }) => `<div class="ac-model-analytics-tip-row"><i style="background:${colorOf(item)}"></i><span>${esc(seriesLabel(item))}</span><b>${esc(formatter(value))}</b></div>`).join('');
    const used = part => part.reduce((total, day) => total + series.reduce((s, item) => s + valueOf(day, item, key), 0), 0);
    placePanel(panel, { plot, W, card: host.querySelector('.ac-model-analytics'), controls: host.querySelector('.ac-model-analytics-controls'),
      slot: focusedBucket >= 0 ? slotOf(focusedBucket) : null,
      lighterRight: used(geometry.days.slice(Math.ceil(n / 2))) < used(geometry.days.slice(0, Math.floor(n / 2))) });
  }

  // A bucket's middle and half its marked width, in plot pixels.
  function slotOf(bucket) {
    const { L, plotW, n, barW } = geometry, slot = plotW / n;
    return { centre: L + (bucket + 0.5) * slot, half: Math.min(slot, barW + 8) / 2 };
  }

  // Marks a pressed bucket and keeps the panel on it.
  function pickBar(bucket) {
    if (!geometry || bucket === pickedBucket) return;
    clearPick();
    showBucket(bucket);
    pickedBucket = bucket;
    chart.querySelector('.ac-model-analytics-plot').append(barMark(slotOf(bucket), geometry.T, geometry.plotH));
  }

  function chartWidth() {
    const width = Math.round(chart.getBoundingClientRect().width || host.getBoundingClientRect().width || 0);
    return width > 0 ? Math.max(260, width) : 640;
  }

  // The range in use, on the narrow chart's one range button and in the menu.
  function syncRange() {
    if (!legendPanel) return;
    host.querySelector('.ac-model-analytics').classList.toggle('is-narrow', isNarrow(chartWidth()));
    const label = rangeButtons.find(button => button.dataset.modelAnalyticsRange === rangeMode).textContent;
    rangeNow.textContent = label;
    rangeNow.setAttribute('aria-label', `Date range: ${label}`);
  }

  function render() {
    syncRange();
    const { base, days } = activeDays();
    const key = metric === 'cost' ? 'cost_usd' : 'usage_tokens';
    const formatter = metric === 'cost' ? formatCost : formatTokens;
    const axisFormatter = metric === 'cost' ? formatAxisCost : formatTokens;
    view = buildView(base, key);
    const series = view.series;
    const lines = layout === 'lines';
    rangeToggle.hidden = interval !== 'day';
    if (resetButton) resetButton.hidden = !selectedBuckets;
    const daily = days.map(day => series.map(item => valueOf(day, item, key)));
    const observed = lines
      ? Math.max(0, ...daily.flat())
      : Math.max(0, ...daily.map(values => values.reduce((a, b) => a + b, 0)));
    if (!series.length || !days.length || observed <= 0) {
      geometry = null;
      paintSum(days, windowLabel(days));
      chart.innerHTML = `<p class="ac-model-analytics-empty">No ${GROUP_NOUN[groupBy]} usage ${interval === 'day' ? `between ${esc(windowLabel(days))}` : 'in this window'}.${interval === 'day' && rangeMode !== 'custom' ? ' Choose Custom to look further back.' : ''}</p>`;
      return;
    }

    // USAGE-CHART-SIZE: the drawing is laid out at the chart's real pixel width, so
    // text and bars keep their size on a phone instead of shrinking with a scaled
    // view box. Its height is the same at every width, also while the width is being dragged.
    const W = chartWidth();
    const phone = isNarrow(W);
    const H = HEIGHT;
    // The left gutter holds the scale labels, so bars never cover them.
    const L = phone ? 32 : 40, R = 2, T = 10, B = 24;
    const plotW = W - L - R, plotH = H - T - B;
    const n = days.length;
    const xStep = plotW / n;
    const barW = Math.max(1.5, Math.min(xStep * (n > 40 ? 0.8 : 0.64), 44));
    const step = niceStep(observed);
    const top = Math.ceil(observed / step) * step;
    const y = value => T + plotH - Math.max(0, Math.min(plotH, value / top * plotH));
    const centre = index => L + index * xStep + xStep / 2;

    // USAGE-CHART-SCALE: a few faint lines on round values, labelled at the left
    // edge, so a tall day can be read without hovering.
    const grid = [];
    for (let value = step; value <= top + step / 1000; value += step) {
      const gy = y(value).toFixed(1);
      grid.push(`<line class="ac-model-analytics-grid" x1="${L}" x2="${W - R}" y1="${gy}" y2="${gy}"></line><text class="ac-model-analytics-grid-label" x="${L - 6}" y="${gy}" text-anchor="end" dominant-baseline="middle">${esc(axisFormatter(value))}</text>`);
    }
    const baseline = `<line class="ac-model-analytics-baseline" x1="${L}" x2="${W - R}" y1="${T + plotH}" y2="${T + plotH}"></line><text class="ac-model-analytics-grid-label" x="${L - 6}" y="${T + plotH}" text-anchor="end" dominant-baseline="middle">0</text>`;

    let marks = '';
    const trendLines = [];
    if (lines) {
      // One line per series, drawn back to front so the busiest sits on top.
      [...series].reverse().forEach(item => {
        const index = series.indexOf(item);
        const points = days.map((_, dayIndex) => [centre(dayIndex), y(daily[dayIndex][index])]);
        const color = colorOf(item);
        const dots = n <= 31 ? points.map(([px, py]) => `<circle class="ac-model-analytics-dot" data-model-series="${esc(item)}" cx="${px.toFixed(1)}" cy="${py.toFixed(1)}" r="${phone ? 2.2 : 2.6}" style="fill:${color}"></circle>`).join('') : '';
        marks += points.length > 1
          ? `<path class="ac-model-analytics-line" data-model-series="${esc(item)}" clip-path="url(#${idBase}-plot-clip)" d="${smoothPath(points)}" style="stroke:${color}"></path>${dots}`
          : dots || `<circle class="ac-model-analytics-dot" data-model-series="${esc(item)}" cx="${points[0][0].toFixed(1)}" cy="${points[0][1].toFixed(1)}" r="3" style="fill:${color}"></circle>`;
      });
      series.forEach((item, index) => {
        if (n < 2) return;
        const points = days.map((_, dayIndex) => [centre(dayIndex), y(daily[dayIndex][index])]);
        trendLines.push({ segments: curveSegments(points), stroke: colorOf(item), index });
      });
    } else {
      marks = days.map((day, dayIndex) => {
        const x = centre(dayIndex) - barW / 2;
        let used = 0;
        const parts = [];
        series.forEach((item, index) => {
          const value = daily[dayIndex][index];
          if (!(value > 0)) return;
          const y0 = y(used + value);
          const height = y(used) - y0;
          used += value;
          parts.push({ item, value, y0, height });
        });
        return parts.map((part, partIndex) => {
          const isTop = partIndex === parts.length - 1;
          const shape = isTop
            ? `<path class="ac-model-analytics-bar" data-model-series="${esc(part.item)}" d="${barPath(x, part.y0, barW, part.height, Math.min(4, barW / 3))}" style="fill:${colorOf(part.item)}">`
            : `<rect class="ac-model-analytics-bar" data-model-series="${esc(part.item)}" x="${x.toFixed(2)}" y="${part.y0.toFixed(2)}" width="${barW.toFixed(2)}" height="${part.height.toFixed(2)}" style="fill:${colorOf(part.item)}">`;
          return `${shape}<title>${esc(seriesLabel(part.item))} · ${esc(bucketLabel(day, true))}: ${esc(formatter(part.value))}</title></${isTop ? 'path' : 'rect'}>`;
        }).join('');
      }).join('');
      // An invisible curve over the bar tops: the glowing hover node rides it.
      if (n >= 3) {
        const points = daily.map((values, dayIndex) => [centre(dayIndex), y(values.reduce((a, b) => a + b, 0))]);
        trendLines.push({ segments: curveSegments(points), stroke: 'var(--accent)', index: 0 });
      }
    }
    // Date labels keep at least ~52px between them, whatever the width.
    const every = Math.max(1, Math.ceil(n / Math.max(1, Math.floor(plotW / (interval === 'day' ? 52 : 44)))));
    const labels = days.map((day, index) => {
      if (index % every !== 0) return '';
      const anchor = 'middle';
      const lx = centre(index);
      return `<text class="ac-model-analytics-axis" x="${lx.toFixed(1)}" y="${H - 6}" text-anchor="${anchor}">${esc(bucketLabel(day))}</text>`;
    }).join('');
    const title = metric === 'cost' ? 'Cost' : 'Tokens';
    const rows = series.map((item, index) => `<button type="button" class="ac-model-analytics-row" data-chart-popover="models" data-model-series="${esc(item)}"${index >= PHONE_ROWS ? ' data-extra' : ''} title="Choose what the chart shows"><i style="background:${colorOf(item)}"></i><span>${esc(seriesLabel(item))}</span><b></b></button>`).join('');
    const extra = series.length - PHONE_ROWS;
    const more = extra > 0 ? `<button type="button" class="ac-model-analytics-list-more" data-model-analytics-list-more aria-expanded="${listOpen}">${listOpen ? 'Show fewer' : `+${extra} more`}</button>` : '';
    chart.innerHTML = `<div class="ac-model-analytics-plot"><svg class="ac-model-analytics-svg" width="${W}" height="${H}" style="height:${H}px" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="${esc(title)} per ${interval}, ${layout === 'lines' ? 'one line' : 'stacked'} per ${GROUP_NOUN[groupBy]}, ${esc(windowLabel(days))}, up to ${esc(formatter(top))}"><defs><clipPath id="${idBase}-plot-clip"><rect x="${L}" y="${T - 4}" width="${plotW}" height="${plotH + 4}"></rect></clipPath></defs>${grid.join('')}${baseline}${marks}${labels}</svg><div class="ac-model-analytics-hover-layer" aria-hidden="true" style="left:${(L / W * 100).toFixed(3)}%;right:${(R / W * 100).toFixed(3)}%;top:${(T / H * 100).toFixed(3)}%;bottom:${(B / H * 100).toFixed(3)}%"><div class="ac-model-analytics-cross" hidden></div><div class="ac-model-analytics-node" hidden></div><div class="ac-model-analytics-zoombox" hidden></div></div><div class="ac-model-analytics-axis-band" data-chart-popover="${interval === 'day' ? 'range' : ''}" role="presentation" title="Drag across the dates to zoom in; pinch the graph to zoom" style="left:${(L / W * 100).toFixed(3)}%;right:${(R / W * 100).toFixed(3)}%;top:${((T + plotH) / H * 100).toFixed(3)}%;bottom:0"></div></div>${legendPanel ? '' : `<div class="ac-model-analytics-list${listOpen ? ' is-open' : ''}" aria-label="${esc(GROUP_NOUNS[groupBy])} in chart">${rows}${more}</div>`}`;
    geometry = { L, R, T, B, W, H, plotW, plotH, barW: lines ? 14 : barW, n, days, base, series, key, formatter, trendLines };
    focusedBucket = -1;
    showRange();
  }

  // MODEL-LEGEND-ALIAS: rebuilt on every payload load AND whenever the roster's
  // display names arrive, so a late roster re-labels the picker in place.
  function renderModelPicker() {
    const picker = host.querySelector('[data-model-analytics-models]');
    if (!picker) return;
    const title = host.querySelector('[data-model-analytics-picker-title]');
    if (title) title.textContent = `Show these ${GROUP_NOUNS[groupBy].toLowerCase()}`;
    // Clearing one series' history is a MODEL action (the DELETE route takes a model
    // name), so it stays models-only.
    picker.innerHTML = (payload?.models || []).map(item => `<div class="ac-model-analytics-model-row"><label><input type="checkbox" value="${esc(item)}" ${!visibleModels || visibleModels.has(item) ? 'checked' : ''}><span>${esc(seriesLabel(item))}</span></label>${groupBy === 'models' ? `<button type="button" class="ac-model-analytics-history-clear" data-model-history-clear="${esc(item)}"></button>` : ''}</div>`).join('');
    picker.querySelectorAll('[data-model-history-clear]').forEach(button => resetHistoryClearBtn(button, button.dataset.modelHistoryClear || 'model'));
  }

  async function reload() {
    const version = ++loadVersion;
    if (!payload) chart.innerHTML = '<p class="ac-model-analytics-empty">Loading usage…</p>';
    try {
      const params = new URLSearchParams({ days: '0', scope, interval, group_by: groupBy });
      if (agentId) params.set('agent_id', agentId);
      const response = await fetchFn(apiPath(`/admin/settings/model-usage-analytics?${params.toString()}`));
      const data = response.ok ? await response.json() : null;
      if (!data || data.error) throw new Error(data?.error || `HTTP ${response.status}`);
      if (version !== loadVersion) return;
      payload = data;
      if (!costNote) sayCosts(data.own_costs_only ? 'Costs cover your own models. Catalog models are not priced here.' : '');
      selectedBuckets = null;
      renderModelPicker();
      render();
    } catch (_) {
      if (version !== loadVersion) return;
      payload = null;
      geometry = null;
      chart.innerHTML = '<p class="ac-model-analytics-empty">Usage data is unavailable right now.</p>';
    }
  }

  function hideHover() {
    chart.querySelector('.ac-model-analytics-cross')?.setAttribute('hidden', '');
    chart.querySelector('.ac-model-analytics-node')?.setAttribute('hidden', '');
    showRange();
  }

  function dismissHoverOnOutsidePointer(event) {
    const plot = chart.querySelector('.ac-model-analytics-plot');
    if (!plot?.contains(event.target)) hideHover();
    if (!event.target.closest('[data-model-history-clear]')) resetHistoryClearButtons();
  }

  document.addEventListener('pointerdown', dismissHoverOnOutsidePointer, true);
  const closeOnEscape = event => { if (event.key === 'Escape' && pickedBucket >= 0) hideHover(); };
  document.addEventListener('keydown', closeOnEscape);

  // USAGE-CHART-SIZE: a width change redraws the chart at its new pixel size.
  let resizeFrame = 0;
  const resizeObserver = typeof ResizeObserver === 'function' ? new ResizeObserver(() => {
    cancelAnimationFrame(resizeFrame);
    resizeFrame = requestAnimationFrame(() => {
      if (!geometry) syncRange();
      else if (Math.abs(chartWidth() - geometry.W) > 1) render();
    });
  }) : null;
  resizeObserver?.observe(chart);

  function chartPoint(event) {
    // A touch goes through the resting panel to the bar behind it; a mouse stays on the panel.
    const through = event.pointerType === 'touch' && event.target.closest('.ac-model-analytics-panel');
    const layer = through ? chart.querySelector('.ac-model-analytics-hover-layer') : event.target.closest('.ac-model-analytics-hover-layer');
    if (!layer || !geometry) return null;
    const rect = layer.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    if (through && (x < 0 || x > rect.width || y < 0 || y > rect.height)) return null;
    return { layer, rect, x, y, slot: rect.width / geometry.n };
  }

  // Range selection is confined to the x-axis band beneath the plot. Inside the
  // plot a press-drag simply tracks the locator, so a swipe across the graph can
  // never reshape the axis by accident.
  chart.addEventListener('pointerleave', event => {
    // A mouse that leaves hands the range back, unless a bar is picked.
    if (event.pointerType === 'mouse' && pickedBucket < 0 && !rangeDrag) hideHover();
    activePointers.delete(event.pointerId);
    if (pinch && activePointers.size < 2) pinch = null;
  });

  // ── Pinch to zoom ──────────────────────────────────────────────────────────
  // A pinch rewrites the VISIBLE WINDOW instead of scaling the drawing, and the
  // scale re-fits the days on screen, so a pinch zooms into real detail.
  const MIN_PINCH_BUCKETS = 2;

  function pinchMetrics() {
    const [a, b] = [...activePointers.values()];
    return {
      distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)),
      midX: (a.x + b.x) / 2,
    };
  }

  function applyZoom(span, anchorIndex, fraction) {
    const total = geometry?.base?.length || 0;
    if (total < MIN_PINCH_BUCKETS) return false;
    const nextSpan = Math.max(MIN_PINCH_BUCKETS, Math.min(total, Math.round(span)));
    const from = Math.max(0, Math.min(total - nextSpan, Math.round(anchorIndex - fraction * nextSpan)));
    const next = nextSpan >= total ? null : [from, from + nextSpan - 1];
    if (selectedBuckets && next && next[0] === selectedBuckets[0] && next[1] === selectedBuckets[1]) return false;
    if (!selectedBuckets && !next) return false;
    selectedBuckets = next;
    render();
    return true;
  }

  function beginPinch() {
    touch.clear();
    press = null;
    rangeDrag = null;
    pinch = null;
    showRange();
    const zbox = chart.querySelector('.ac-model-analytics-zoombox');
    if (zbox) zbox.hidden = true;
    const layer = chart.querySelector('.ac-model-analytics-hover-layer');
    if (!layer || !geometry || geometry.base.length < MIN_PINCH_BUCKETS) return;
    const rect = layer.getBoundingClientRect();
    const { distance, midX } = pinchMetrics();
    const [from, to] = selectedBuckets || [0, geometry.base.length - 1];
    const fraction = Math.max(0, Math.min(1, (midX - rect.left) / Math.max(1, rect.width)));
    pinch = { distance, fraction, span: to - from + 1, anchorIndex: from + fraction * (to - from + 1) };
  }

  function updatePinch() {
    if (!pinch || !geometry) return;
    applyZoom(pinch.span / (pinchMetrics().distance / pinch.distance), pinch.anchorIndex, pinch.fraction);
  }

  function endPointer(event) {
    activePointers.delete(event.pointerId);
    if (pinch && activePointers.size < 2) pinch = null;
  }

  chart.addEventListener('pointerdown', event => {
    if (event.button !== 0) return;
    const inPlot = event.target.closest('.ac-model-analytics-hover-layer, .ac-model-analytics-axis-band');
    if (inPlot && geometry) {
      activePointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      if (activePointers.size === 2) { beginPinch(); return; }
    }
    const band = event.target.closest('.ac-model-analytics-axis-band');
    if (band && geometry) {
      if (pickedBucket >= 0) hideHover();
      const rect = band.getBoundingClientRect();
      rangeDrag = { x0: event.clientX - rect.left, width: rect.width };
      try { band.setPointerCapture(event.pointerId); } catch (_) {}
      return;
    }
    if (touch.holds(event)) return;
    pressPlot(event);
  });
  // A press in the plot; a finger's counts once it taps or goes sideways (chart-touch.js).
  function pressPlot(event) {
    const point = chartPoint(event);
    if (!point) return;
    try { point.layer.setPointerCapture(event.pointerId); } catch (_) {}
    if (!legendPanel) { if (event.pointerType === 'touch') trackPointer(point); return; }
    // A press picks the bar under it; a second press on the picked bar lets it go on release.
    const bucket = bucketAt(point);
    press = { id: event.pointerId, close: bucket === pickedBucket };
    requestTouchVibration(event);
    trackPointer(point);
    pickBar(bucket);
  }
  chart.addEventListener('pointermove', event => {
    if (activePointers.has(event.pointerId)) activePointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (pinch) { updatePinch(); return; }
    const turn = touch.turns(event);
    if (turn === 'holds') return;
    if (turn === 'reads') pressPlot(event);
    if (rangeDrag) {
      const band = event.target.closest('.ac-model-analytics-axis-band');
      const zbox = chart.querySelector('.ac-model-analytics-zoombox');
      if (band && zbox) {
        const rect = band.getBoundingClientRect();
        const x = event.clientX - rect.left;
        if (zbox.hidden && Math.abs(x - rangeDrag.x0) < DRAG_THRESHOLD) return;
        const x0 = Math.max(0, Math.min(rangeDrag.x0, x));
        const x1 = Math.min(rect.width, Math.max(rangeDrag.x0, x));
        zbox.style.left = `${x0}px`;
        zbox.style.width = `${x1 - x0}px`;
        zbox.hidden = false;
      }
      return;
    }
    const point = chartPoint(event);
    if (!point || !geometry) return;
    // The panel stays on a picked bar while a mouse only passes over the others; a press that
    // slides along the plot takes it with it.
    if (pickedBucket >= 0) {
      if (!press || press.id !== event.pointerId) return;
      const bucket = bucketAt(point);
      if (bucket !== pickedBucket) { press.close = false; pickBar(bucket); }
    }
    trackPointer(point);
  });

  const bucketAt = point => Math.max(0, Math.min(geometry.n - 1, Math.floor(point.x / point.slot)));
  // Moves the locator, its glowing node and the header's figures to the pointer.
  function trackPointer(point) {
    const cross = chart.querySelector('.ac-model-analytics-cross');
    const bucket = bucketAt(point);
    // The locator follows the pointer continuously rather than snapping to buckets.
    const nx = Math.max(0, Math.min(point.rect.width, point.x));
    if (cross) { cross.style.left = `${nx}px`; cross.style.height = `${point.rect.height}px`; cross.hidden = false; }
    const node = chart.querySelector('.ac-model-analytics-node');
    const vbX = geometry.L + nx / point.rect.width * geometry.plotW;
    const picked = geometry.trendLines?.length ? curveTopAt(geometry.trendLines, vbX) : null;
    if (node && picked) {
      const line = geometry.trendLines[picked.lineIndex];
      node.style.left = `${nx.toFixed(2)}px`;
      node.style.top = `${((picked.y - geometry.T) / geometry.plotH * point.rect.height).toFixed(2)}px`;
      node.style.setProperty('--node-color', line.stroke);
      node.hidden = false;
    } else if (node) node.hidden = true;
    showBucket(bucket);
  }
  // Desktop pinch: Chrome, Edge and Firefox report a trackpad pinch as ctrl+wheel,
  // Safari as gesture events. Both scale the visible window about the pointer.
  let pendingSpan = null;
  let pendingSpanAt = 0;

  function zoomAt(factor, clientX, layer) {
    const total = geometry?.base?.length || 0;
    if (!layer || total < MIN_PINCH_BUCKETS) return;
    const rect = layer.getBoundingClientRect();
    const [from, to] = selectedBuckets || [0, total - 1];
    const span = to - from + 1;
    const fraction = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
    // The pending span is carried as a float across a gesture, so a run of tiny
    // trackpad deltas adds up instead of rounding back to the same window.
    const now = performance.now();
    if (pendingSpan == null || now - pendingSpanAt > 250) pendingSpan = span;
    pendingSpanAt = now;
    pendingSpan = Math.max(MIN_PINCH_BUCKETS, Math.min(total, pendingSpan * factor));
    applyZoom(pendingSpan, from + fraction * span, fraction);
  }

  chart.addEventListener('wheel', event => {
    if (!event.ctrlKey || !geometry) return;
    const layer = event.target.closest('.ac-model-analytics-hover-layer');
    if (!layer) return;
    event.preventDefault();
    const delta = event.deltaMode === 1 ? event.deltaY * 16 : event.deltaMode === 2 ? event.deltaY * 100 : event.deltaY;
    zoomAt(Math.exp(Math.max(-.4, Math.min(.4, delta * .0025))), event.clientX, layer);
  }, { passive: false });

  let gestureScale = 1;
  chart.addEventListener('gesturestart', event => {
    if (!geometry) return;
    event.preventDefault();
    gestureScale = 1;
    pendingSpan = null;
  });
  chart.addEventListener('gesturechange', event => {
    if (!geometry) return;
    event.preventDefault();
    const layer = chart.querySelector('.ac-model-analytics-hover-layer');
    const scale = Number(event.scale) || 1;
    zoomAt(gestureScale / scale, event.clientX, layer);
    gestureScale = scale;
  });
  chart.addEventListener('pointerup', event => {
    endPointer(event);
    if (touch.taps(event)) pressPlot(event);
    const pressed = press && press.id === event.pointerId ? press : null;
    if (pressed) press = null;
    if (pressed?.close && pickedBucket >= 0) { hideHover(); return; }
    // A touch that lifts keeps the locator and the day it picked until the next
    // touch elsewhere; a mouse leaving the plot hands the range back.
    if (event.pointerType === 'mouse' && !event.target.closest('.ac-model-analytics-hover-layer, .ac-model-analytics-panel')) hideHover();
    const drag = rangeDrag;
    rangeDrag = null;
    const zbox = chart.querySelector('.ac-model-analytics-zoombox');
    if (zbox) zbox.hidden = true;
    if (!drag || !geometry) return;
    const band = event.target.closest('.ac-model-analytics-axis-band');
    if (!band) return;
    const rect = band.getBoundingClientRect();
    const x = event.clientX - rect.left;
    // Short of the threshold this was a click: the band's click opens the range menu.
    if (Math.abs(x - drag.x0) < DRAG_THRESHOLD) return;
    const slot = rect.width / geometry.n;
    const from = Math.max(0, Math.min(geometry.n - 1, Math.floor(Math.min(drag.x0, x) / slot)));
    const to = Math.max(0, Math.min(geometry.n - 1, Math.floor(Math.max(drag.x0, x) / slot)));
    if (to <= from) return;
    const baseStart = selectedBuckets ? selectedBuckets[0] : 0;
    selectedBuckets = [baseStart + from, baseStart + to];
    pendingSpan = null;
    suppressPopoverUntil = performance.now() + 300;
    render();
  });
  chart.addEventListener('pointercancel', event => {
    endPointer(event);
    if (rangeDrag) { rangeDrag = null; chart.querySelector('.ac-model-analytics-zoombox')?.setAttribute('hidden', ''); return; }
    // The page scrolled under the finger before it read anything: what the chart showed stays.
    if (touch.drops(event)) return;
    press = null;
    hideHover();
  });

  // Pointing at a list row lights its series and dims the rest.
  function highlight(series) {
    chart.querySelectorAll('.ac-model-analytics-svg [data-model-series]').forEach(el => {
      el.classList.toggle('is-dim', !!series && el.dataset.modelSeries !== series);
    });
  }
  // A touch has no hover, so only a mouse or pen lights a series.
  chart.addEventListener('pointerover', event => {
    if (event.pointerType === 'touch') return;
    const row = event.target.closest('.ac-model-analytics-row');
    if (row) highlight(row.dataset.modelSeries);
  });
  chart.addEventListener('pointerout', event => {
    const row = event.target.closest('.ac-model-analytics-row');
    if (row && !row.contains(event.relatedTarget)) highlight('');
  });

  layoutButtons.forEach(button => button.addEventListener('click', () => {
    layout = button.dataset.modelAnalyticsLayout === 'lines' ? 'lines' : 'stacked';
    setRadio(layoutButtons, button);
    render();
  }));

  host.querySelector('[data-model-analytics-interval]')?.addEventListener('change', event => {
    interval = event.target.value;
    selectedBuckets = null;
    reload();
  });

  groupButtons.forEach(button => button.addEventListener('click', () => {
    const next = button.dataset.modelAnalyticsGroup;
    if (next === groupBy || !GROUP_NOUNS[next]) return;
    groupBy = next;
    setRadio(groupButtons, button);
    const choose = host.querySelector('.ac-model-analytics-popover [data-chart-popover="models"]');
    if (choose) choose.textContent = `Choose ${GROUP_NOUNS[groupBy].toLowerCase()} to show`;
    // Series keys are not comparable across groupings (a model name is not a
    // session id), so the previous visibility selection and zoom must not leak.
    visibleModels = null;
    selectedBuckets = null;
    reload();
  }));

  metricButtons.forEach(button => button.addEventListener('click', () => {
    metric = button.dataset.modelAnalyticsMetric;
    setRadio(metricButtons, button);
    render();
  }));

  function setRange(mode, custom = null) {
    rangeMode = mode;
    customRange = mode === 'custom' ? custom : null;
    setRadio(rangeButtons, rangeButtons.find(button => button.dataset.modelAnalyticsRange === mode));
    selectedBuckets = null;
    if (payload) render();
  }

  rangeButtons.forEach(button => button.addEventListener('click', () => {
    const mode = button.dataset.modelAnalyticsRange;
    if (mode !== 'custom') setRange(mode);
  }));
  // Custom only shows its dates here; their Show button changes the chart.
  rangeSelect?.addEventListener('change', () => {
    customSlot.hidden = rangeSelect.value !== 'custom';
    if (rangeSelect.value !== 'custom') setRange(rangeSelect.value);
    placePopover();
  });

  function fillCustomInputs() {
    const { from, to } = dayWindow();
    const today = isoDay(Date.now());
    fromInput.value = from;
    toInput.value = to;
    fromInput.max = today;
    toInput.max = today;
  }

  host.querySelector('[data-model-analytics-apply]').addEventListener('click', () => {
    let from = fromInput.value;
    let to = toInput.value || isoDay(Date.now());
    if (!from) from = to;
    if (from > to) [from, to] = [to, from];
    if ((dayMs(to) - dayMs(from)) / DAY_MS >= MAX_CUSTOM_DAYS) from = isoDay(dayMs(to) - (MAX_CUSTOM_DAYS - 1) * DAY_MS);
    setRange('custom', { from, to });
    closePopovers();
  });
  host.querySelector('[data-model-analytics-all]').addEventListener('click', () => {
    const to = isoDay(Date.now());
    const first = firstUsedDay() || isoDay(Date.now() - 6 * DAY_MS);
    setRange('custom', { from: first < to ? first : to, to });
    closePopovers();
  });

  function closePopovers() {
    host.querySelectorAll('.ac-model-analytics-popover').forEach(panel => { if (panel.hidePopover && panel.matches(':popover-open')) panel.hidePopover(); });
  }

  let placePopover = () => {};
  function openAnchoredPopover(panel, trigger, kind) {
    if (!panel?.showPopover) return;
    closePopovers();
    if (kind === 'range') { panel.append(customFields); fillCustomInputs(); }
    if (kind === 'more' && rangeSelect) {
      customSlot.append(customFields);
      fillCustomInputs();
      rangeSelect.value = rangeMode;
      customSlot.hidden = rangeMode !== 'custom';
    }
    // An item of the chart menu closes that menu, so its panel hangs from the menu's own button.
    if (trigger.closest('.ac-model-analytics-popover')) trigger = host.querySelector('.ac-model-analytics-more');
    panel.style.visibility = 'hidden';
    panel.showPopover();
    placePopover = () => {
      const anchor = trigger.getBoundingClientRect();
      const rect = panel.getBoundingClientRect();
      const gap = 8;
      const maxLeft = Math.max(gap, window.innerWidth - rect.width - gap);
      const maxTop = Math.max(gap, window.innerHeight - rect.height - gap);
      let left = anchor.left;
      let top = anchor.bottom + gap;
      // Header controls sit at the panel's right edge, so their menus right-align.
      if (kind === 'more' || (kind === 'models' && trigger.closest('.ac-model-analytics-head')) || (kind === 'range' && trigger.closest('.ac-model-analytics-head'))) left = anchor.right - rect.width;
      else if (kind === 'range') { left = anchor.left + anchor.width / 2 - rect.width / 2; top = anchor.top - rect.height - gap; }
      panel.style.left = `${Math.min(Math.max(gap, left), maxLeft)}px`;
      panel.style.top = `${Math.min(Math.max(gap, top), maxTop)}px`;
    };
    placePopover();
    panel.style.visibility = '';
  }

  async function clearModelHistory(model) {
    const params = new URLSearchParams({ model, scope });
    if (agentId) params.set('agent_id', agentId);
    const response = await fetchFn(apiPath(`/admin/settings/model-usage-analytics?${params.toString()}`), { method: 'DELETE' });
    const data = await response.json().catch(() => ({}));
    if (!response.ok || data?.error) throw new Error(data?.error || `HTTP ${response.status}`);
    await reload();
    onHistoryCleared?.(model);
  }

  // A native popover light-dismisses on pointerdown, so by the time a click lands
  // the open panel already reads as closed and the click would re-open it. Catch
  // the toggle-off during pointerdown, close explicitly, and suppress the reopen.
  host.addEventListener('pointerdown', event => {
    const trigger = event.target.closest('[data-chart-popover]');
    if (!trigger || !trigger.dataset.chartPopover) return;
    const panel = host.querySelector(`#${idBase}-${trigger.dataset.chartPopover}`);
    if (!panel?.matches(':popover-open')) return;
    suppressPopoverUntil = performance.now() + 500;
    panel.hidePopover();
  }, true);

  host.addEventListener('click', event => {
    const historyClear = event.target.closest('[data-model-history-clear]');
    if (historyClear) {
      event.preventDefault();
      event.stopPropagation();
      const model = historyClear.dataset.modelHistoryClear || '';
      resetHistoryClearButtons(historyClear);
      advanceDeleteBtn(historyClear, {
        size: '14px',
        armTitle: `Click again to clear ${model} history`,
        armLabel: `Click again to clear ${model} usage history`,
        busyTitle: `Clearing ${model} history…`,
        busyLabel: `Clearing ${model} usage history`,
        onArm: button => {
          clearTimeout(button._modelHistoryTimer);
          button._modelHistoryTimer = setTimeout(() => resetHistoryClearBtn(button, model), 4000);
        },
        onConfirm: async button => {
          try {
            await clearModelHistory(model);
          } catch (_) {
            resetHistoryClearBtn(button, model);
          }
        },
      });
      return;
    }
    const listMore = event.target.closest('[data-model-analytics-list-more]');
    if (listMore) {
      listOpen = !listOpen;
      const list = listMore.closest('.ac-model-analytics-list');
      list?.classList.toggle('is-open', listOpen);
      listMore.setAttribute('aria-expanded', String(listOpen));
      const extra = list ? list.querySelectorAll('[data-extra]').length : 0;
      listMore.textContent = listOpen ? 'Show fewer' : `+${extra} more`;
      return;
    }
    const reset = event.target.closest('[data-model-analytics-reset-range]');
    if (reset) { selectedBuckets = null; render(); return; }
    const trigger = event.target.closest('[data-chart-popover]');
    if (!trigger || !trigger.dataset.chartPopover || performance.now() < suppressPopoverUntil) return;
    const kind = trigger.dataset.chartPopover;
    openAnchoredPopover(host.querySelector(`#${idBase}-${kind}`), trigger, kind);
  });
  host.querySelector('[data-model-analytics-models]').addEventListener('change', () => {
    const checked = [...host.querySelectorAll('[data-model-analytics-models] input:checked')].map(input => input.value);
    const all = (payload?.models || []).length;
    visibleModels = checked.length === all ? null : new Set(checked);
    render();
  });
  // MODEL-LEGEND-ALIAS: the sibling model table owns the roster, so it publishes the
  // display names here after every load, in roster order.
  function setModelLabels(providers) {
    const next = new Map();
    (Array.isArray(providers) ? providers : []).forEach(row => {
      const model = String(row?.model || '');
      const name = String(row?.display_name || '').trim();
      // First row wins for a model that appears twice, so the label stays stable.
      if (model && !next.has(model)) next.set(model, name);
    });
    modelLabels = new Map([...next].map(([model, name]) => [model, name]));
    if (!payload) return;
    renderModelPicker();
    render();
  }

  // MODEL-FOCUS-NOTE: the transient "no usage yet" note raised when the row the
  // user opened names a model the chart cannot plot. It lives in the header,
  // because every render() replaces the chart body. It clears itself after 2s.
  let focusNoteTimer = 0;
  function flashFocusNote(text) {
    const head = host.querySelector('.ac-model-analytics-head') || host;
    let note = head.querySelector('.ac-model-analytics-note');
    if (!note) {
      note = document.createElement('p');
      note.className = 'ac-model-analytics-note';
      note.setAttribute('role', 'status');
      note.addEventListener('click', hideFocusNote);
      head.appendChild(note);
    }
    if (focusNoteTimer) clearTimeout(focusNoteTimer);
    note.textContent = text;
    note.classList.add('on');
    focusNoteTimer = setTimeout(hideFocusNote, 2000);
  }

  function hideFocusNote() {
    if (focusNoteTimer) { clearTimeout(focusNoteTimer); focusNoteTimer = 0; }
    const note = host.querySelector('.ac-model-analytics-note');
    if (note) note.classList.remove('on');
  }

  // MODEL-ROW-FOCUS: the sibling model table points the chart at one model while its
  // row is open, and calls this with '' to hand the whole group back. It drives the
  // same filter the picker does. A model with no recorded usage keeps the whole
  // view and says why, rather than blanking the plot; false says the chart was not narrowed.
  function setModelFocus(model) {
    if (model && groupBy !== 'models') return false;
    const key = String(model || '').trim();
    if (key && payload && !(Array.isArray(payload.models) ? payload.models : []).includes(key)) {
      if (visibleModels) { visibleModels = null; renderModelPicker(); render(); }
      flashFocusNote('Selected model has no usage yet');
      return false;
    }
    visibleModels = key ? new Set([key]) : null;
    if (!payload) return;
    renderModelPicker();
    render();
  }

  reload();
  return {
    reload,
    setModelFocus,
    setModelLabels,
    destroy() {
      document.removeEventListener('pointerdown', dismissHoverOnOutsidePointer, true);
      document.removeEventListener('keydown', closeOnEscape);
      resizeObserver?.disconnect();
      host.replaceChildren();
      delete host.dataset.modelAnalyticsMounted;
    },
  };
}
