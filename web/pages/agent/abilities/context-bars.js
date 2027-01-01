// The context chart's bars (context-chart.js): one stacked bar for the prompts and one per ability group, in the
// models usage chart's format (components/models/chart-kit.js, model-analytics.css), with one panel
// over them that is the total and the legend, or a bar's own figures while it is pointed at.
import { HEIGHT, barMark, barPath, esc, formatTokens, niceStep, placePanel } from '../../../components/models/chart-kit.js';
import { createChartTouch } from '../../../components/models/chart-touch.js';
import { isNarrow } from '../../../components/narrow/narrow.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { promptTitle } from './prompts.js';
import { safeSvg } from '../../../components/subpage-list/subpage-list.js';

const KINDS = [['prompt', 'Prompt', 'var(--chart-1)'], ['skills', 'Skills', 'var(--chart-2)'], ['tools', 'Tools', 'var(--chart-3)']];
// A bar's widest, in px, and the narrowest places that can hold an icon or a shortened name.
const BAR_MAX = 44, ICON_MIN = 18, NAME_MIN = 44, LETTER = 6.2;

const sum = (list, read) => list.reduce((total, item) => total + (Number(read(item)) || 0), 0);
const of = bar => sum(KINDS, ([kind]) => bar[kind]);
const tokens = value => Math.round(value).toLocaleString('en-US') + ' tokens';
const share = (part, whole) => { const percent = part / whole * 100; return percent > 0 && percent < 1 ? '<1%' : Math.round(percent) + '%'; };

/**
 * The chart's bars for one part of the page. `scope` is {} for the list, {prompts: true} for the prompts, {group} for a group's
 * abilities, or {group, ability} for an ability's skills and tools.
 * `entries` holds the page's own groups and abilities, for their order, names and icons.
 */
export function contextView(composition, groups, scope = {}) {
  const measured = new Map((composition?.groups || []).map(group => [group.id || 'Other', group]));
  const schemas = ability => sum(ability.tools || [], tool => tool.schema_now);
  const split = list => { const tools = sum(list, schemas); return { tools, skills: sum(list, ability => ability.now) - tools }; };
  const every = [{ id: 'prompts', name: 'Prompts', icon: 'file-text', prompt: composition?.prompt?.now },
    ...[...groups].map(([id, group]) => ({ id, name: group.name, icon: group.icon || 'shield', svg: group.svg,
      ...split(measured.get(id)?.abilities || []) }))];
  const whole = sum(every, of);
  let bars = every, title = 'Sent with every request';
  if (scope.prompts) {
    title = 'Prompts';
    bars = (composition?.prompt?.slots || []).map(slot => ({ id: 'slot:' + slot.name, name: promptTitle(slot.name), prompt: slot.tokens }));
  } else if (scope.group) {
    const group = groups.get(scope.group), read = measured.get(scope.group)?.abilities || [];
    title = group?.name || '';
    bars = (group?.items || []).map(item => ({ id: item.id, name: item.name, icon: item.icon || 'box', svg: item.icon_svg,
      ...split(read.filter(ability => ability.id === item.id)) }));
    if (scope.ability) {
      const ability = read.find(item => item.id === scope.ability);
      title = group?.items.find(item => item.id === scope.ability)?.name || title;
      bars = ability ? [{ id: 'guidance', name: 'Ability guidance', skills: ability.guidance?.now },
        ...(ability.skills || []).map(skill => ({ id: 'skill:' + skill.name, name: skill.name, skills: skill.now })),
        ...(ability.tools || []).map(tool => ({ id: 'tool:' + tool.name, name: tool.name, tools: tool.schema_now, skills: tool.skill_now }))] : [];
    }
  }
  const empty = 'The context estimate is unavailable right now.';
  return { title, empty, whole, known: !!composition?.groups, inside: bars !== every, bars: bars.filter(bar => of(bar) > 0) };
}

/** Draws the bars in `chart`, inside the `element` whose edges and `controls` the panel goes by:
 *  {update(view, {live}), clear()}. */
export function buildContextBars({ element, chart, controls }) {
  // What is drawn, its measures, the bar the panel is on (-1: none), whether a press put it there,
  // and the press in progress.
  let view = null, drawn = '', geometry = null, plot = null, focused = -1, picked = false, press = null;

  const width = () => { const px = Math.round(chart.getBoundingClientRect().width); return px > 0 ? Math.max(260, px) : 640; };
  const slotOf = index => ({ centre: geometry.L + (index + 0.5) * geometry.slot, half: Math.min(geometry.slot, geometry.barW + 8) / 2 });

  function paintPanel() {
    let panel = plot.querySelector('.ac-model-analytics-panel');
    if (!panel) {
      panel = document.createElement('div');
      panel.className = 'ac-model-analytics-tip ac-model-analytics-panel';
      panel.setAttribute('aria-live', 'polite');
      plot.append(panel);
    }
    const { bars } = view, bar = bars[focused], shown = bar ? [bar] : bars, total = sum(shown, of);
    const beside = bar || view.inside ? share(total, view.whole) + ' of all' : 'estimated';
    panel.innerHTML = `<div class="ac-model-analytics-panel-sum"><b>${tokens(total)}</b> <span>${beside}</span></div><div class="ac-model-analytics-tip-date">${esc(bar ? bar.name : view.title)}</div>`
      + KINDS.map(([kind, label, color]) => [label, color, sum(shown, item => item[kind])]).filter(([, , value]) => value > 0)
        .map(([label, color, value]) => `<div class="ac-model-analytics-tip-row"><i style="background:${color}"></i><span>${label}</span><b>${Math.round(value).toLocaleString('en-US')}</b></div>`).join('');
    const half = bars.length / 2;
    placePanel(panel, { plot, W: geometry.W, card: element, controls, slot: bar ? slotOf(focused) : null, besideRight: true,
      lighterRight: Math.max(0, ...bars.slice(Math.ceil(half)).map(of)) < Math.max(0, ...bars.slice(0, Math.floor(half)).map(of)) });
  }

  // Marks one bar and puts its figures in the panel; -1 goes back to the whole.
  function focusBar(index, pick = false) {
    if (!geometry) return;
    picked = index >= 0 && pick;
    if (index === focused) return;
    focused = index;
    plot.querySelector('.ac-model-analytics-picked')?.remove();
    if (index >= 0) plot.append(barMark(slotOf(index), geometry.T, geometry.plotH));
    plot.querySelectorAll('.context-chart-label').forEach((label, at) => label.classList.toggle('is-on', at === index));
    paintPanel();
  }
  const rest = () => { press = null; focusBar(-1); };

  // Names under the bars where they all fit, else the icons the list's rows carry; places too small
  // for either stay bare, and the panel names the bar.
  function labels(bars, slot) {
    const names = bars.every(bar => bar.name.length * LETTER + 6 <= slot);
    const icons = !names && slot >= ICON_MIN && bars.every(bar => bar.svg || bar.icon);
    const row = document.createElement('div');
    row.className = 'context-chart-labels'; row.setAttribute('aria-hidden', 'true');
    if (!names && !icons && slot < NAME_MIN) return row;
    bars.forEach((bar, index) => {
      const label = document.createElement('span');
      label.className = 'context-chart-label';
      label.style.cssText = `left:${(geometry.L + index * slot).toFixed(2)}px;width:${slot.toFixed(2)}px`;
      if (icons) label.append(safeSvg(bar.svg) || Object.assign(document.createElement('i'), { className: 'context-chart-icon' }));
      else label.textContent = bar.name;
      if (icons && !label.querySelector('svg')) label.firstElementChild.dataset.lucide = bar.icon;
      row.append(label);
    });
    return row;
  }

  function render() {
    const { bars } = view;
    focused = -1; picked = false; press = null; geometry = null;
    if (!bars.length) {
      chart.innerHTML = `<p class="context-chart-empty" style="height:${HEIGHT}px">${esc(view.empty)}</p>`;
      plot = null;
      return;
    }
    const W = width(), L = isNarrow(W) ? 32 : 40, R = 2, T = 10, B = 24;
    const plotH = HEIGHT - T - B, slot = (W - L - R) / bars.length, barW = Math.max(1.5, Math.min(slot * (bars.length > 40 ? 0.8 : 0.64), BAR_MAX));
    geometry = { L, T, W, plotH, slot, barW };
    const most = Math.max(...bars.map(of)), step = niceStep(most), top = Math.ceil(most / step) * step;
    const y = value => T + plotH - value / top * plotH;
    const line = (value, name) => `<line class="${name}" x1="${L}" x2="${W - R}" y1="${y(value).toFixed(1)}" y2="${y(value).toFixed(1)}"></line><text class="ac-model-analytics-grid-label" x="${L - 6}" y="${y(value).toFixed(1)}" text-anchor="end" dominant-baseline="middle">${formatTokens(value)}</text>`;
    let scale = '';
    for (let value = step; value <= top + step / 1000; value += step) scale += line(value, 'ac-model-analytics-grid');
    const marks = bars.map((bar, index) => {
      const x = slotOf(index).centre - barW / 2, parts = KINDS.filter(([kind]) => bar[kind] > 0);
      let used = 0;
      return parts.map(([kind, , color], at) => {
        const from = y(used), to = y(used += bar[kind]);
        return `<path class="ac-model-analytics-bar" data-kind="${kind}" d="${barPath(x, to, barW, from - to, at === parts.length - 1 ? Math.min(4, barW / 3) : 0)}" style="fill:${color}"></path>`;
      }).join('');
    }).join('');
    chart.innerHTML = `<div class="ac-model-analytics-plot" role="group" tabindex="0"><svg class="ac-model-analytics-svg" width="${W}" height="${HEIGHT}" style="height:${HEIGHT}px" viewBox="0 0 ${W} ${HEIGHT}" preserveAspectRatio="none" aria-hidden="true">${scale}${line(0, 'ac-model-analytics-baseline')}${marks}</svg><div class="ac-model-analytics-hover-layer" aria-hidden="true" style="left:${L}px;right:${R}px;top:${T}px;bottom:0"></div></div>`;
    plot = chart.firstElementChild;
    plot.setAttribute('aria-label', `${view.title}: about ${tokens(sum(bars, of))}. ${bars.map(bar => `${bar.name} ${Math.round(of(bar)).toLocaleString('en-US')}`).join(', ')}. The arrow keys go from bar to bar.`);
    plot.append(labels(bars, slot));
    window.lucide?.createIcons({ nodes: [...plot.querySelectorAll('[data-lucide]')] });
    paintPanel();
  }

  // The bar under a pointer. A touch goes through the resting panel to the bar behind it; a mouse
  // stays on the panel.
  function barAt(event) {
    const through = event.pointerType === 'touch' && event.target.closest('.ac-model-analytics-panel');
    const layer = geometry && (through ? plot.querySelector('.ac-model-analytics-hover-layer') : event.target.closest('.ac-model-analytics-hover-layer'));
    if (!layer) return -1;
    const box = layer.getBoundingClientRect(), x = event.clientX - box.left;
    if (through && (x < 0 || x > box.width || event.clientY < box.top || event.clientY > box.bottom)) return -1;
    return Math.max(0, Math.min(view.bars.length - 1, Math.floor(x / (box.width / view.bars.length))));
  }
  const touch = createChartTouch();
  // A finger's press counts once it taps or goes sideways.
  function pressBar(event) {
    const index = barAt(event);
    if (index < 0) return;
    try { plot.querySelector('.ac-model-analytics-hover-layer').setPointerCapture(event.pointerId); } catch { /* the pointer is gone */ }
    // A press picks the bar; a second press on it lets it go on release.
    press = { id: event.pointerId, close: picked && index === focused };
    requestTouchVibration(event);
    focusBar(index, true);
  }
  chart.addEventListener('pointerdown', event => { if (event.button === 0 && !touch.holds(event)) pressBar(event); });
  chart.addEventListener('pointermove', event => {
    const turn = touch.turns(event);
    if (turn === 'holds') return;
    if (turn === 'reads') { pressBar(event); return; }
    const index = barAt(event);
    if (index < 0) return;
    const pressing = press?.id === event.pointerId;
    // The panel stays on a picked bar while a mouse only passes over the others.
    if (picked && !pressing) return;
    if (pressing && index !== focused) press.close = false;
    focusBar(index, picked);
  });
  chart.addEventListener('pointerup', event => {
    if (touch.taps(event)) pressBar(event);
    const close = press?.id === event.pointerId && press.close;
    press = null;
    if (close) rest();
  });
  // A page scroll that starts on the chart takes the touch over, and leaves the chart as it was.
  chart.addEventListener('pointercancel', event => { if (!touch.drops(event)) rest(); });
  chart.addEventListener('pointerleave', event => { if (event.pointerType === 'mouse' && !picked) rest(); });
  chart.addEventListener('keydown', event => {
    const last = (view?.bars.length || 0) - 1;
    const to = { ArrowRight: Math.min(last, focused + 1), ArrowLeft: focused < 0 ? last : Math.max(0, focused - 1), Home: 0, End: last }[event.key];
    if (event.key === 'Escape' && focused >= 0) { event.stopPropagation(); rest(); }
    if (to === undefined || !geometry) return;
    event.preventDefault();
    focusBar(to, true);
  });
  chart.addEventListener('focusout', () => { if (!press) rest(); });
  // A press anywhere else lets the bar go. The page builds a new chart on each redraw, so the old
  // one stops listening once it is out of the page.
  let placed = false;
  const outside = event => {
    placed ||= element.isConnected;
    if (placed && !element.isConnected) { document.removeEventListener('pointerdown', outside, true); return; }
    if (focused >= 0 && !plot?.contains(event.target)) rest();
  };
  document.addEventListener('pointerdown', outside, true);
  if (typeof ResizeObserver === 'function') new ResizeObserver(() => { if (geometry && Math.abs(width() - geometry.W) > 1) render(); }).observe(chart);

  const inspecting = () => focused >= 0 || (plot && document.activeElement === plot) || !!plot?.matches(':hover');
  // LIVE-CONTEXT-CHART: `live` marks a re-read of the saved configuration. It returns 'busy' while
  // the chart is being read, so the caller can retry, and an unchanged read redraws nothing.
  function update(next, { live = false } = {}) {
    const mark = JSON.stringify(next);
    if (live && inspecting()) return 'busy';
    if (mark === drawn) return false;
    view = next; drawn = mark;
    render();
    return true;
  }
  function clear() { view = null; drawn = ''; geometry = null; plot = null; focused = -1; picked = false; press = null; }
  return { update, clear };
}
