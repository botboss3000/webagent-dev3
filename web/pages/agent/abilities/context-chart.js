// The Abilities page's context chart: what the agent sends with every request. It heads the page,
// straight on the background, as the models usage chart does on Models. The pie (overview.js) comes
// first; the More menu at its right turns it into bars (context-bars.js) and back.
import { buildAbilitiesOverview } from './overview.js';
import { buildContextBars } from './context-bars.js';

const LAYOUTS = [['pie', 'Pie'], ['bars', 'Bars']];
// The view last chosen, kept for this browser.
const CHOICE = 'wa-context-chart';
const saved = () => { try { return localStorage.getItem(CHOICE); } catch { return null; } };
const save = value => { try { localStorage.setItem(CHOICE, value); } catch { /* the choice lasts until the page closes */ } };
let layout = saved() === 'bars' ? 'bars' : 'pie';

/** Builds the chart: {element, update({pie, bars}, {live})}. `pie` is the pie's own arguments and
 *  `bars` a contextView(); `live` marks a re-read, which waits ('busy') while the chart is in use. */
export function buildContextChart() {
  const element = document.createElement('section');
  element.className = 'ac-model-analytics is-frameless has-legend-panel context-chart';
  element.setAttribute('aria-label', 'Context added to every request');
  element.innerHTML = `<header class="ac-model-analytics-head"><div class="ac-model-analytics-controls">
      <button type="button" class="ac-model-analytics-more" aria-label="More chart options" aria-haspopup="true" title="More chart options"><svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><circle cx="8" cy="3.2" r="1.45"></circle><circle cx="8" cy="8" r="1.45"></circle><circle cx="8" cy="12.8" r="1.45"></circle></svg></button></div></header>
    <div class="ac-model-analytics-popover" popover="auto"><div class="ac-model-analytics-menu-group">
      <span class="ac-model-analytics-menu-label">Chart</span>
      <div class="ac-model-analytics-toggle" role="radiogroup" aria-label="Chart">${LAYOUTS.map(([id, label]) => `<button type="button" class="btn btn-sm" role="radio" data-context-layout="${id}">${label}</button>`).join('')}</div>
    </div></div>
    <div class="ac-model-analytics-chart context-chart-bars"></div>`;
  const more = element.querySelector('.ac-model-analytics-more');
  const menu = element.querySelector('.ac-model-analytics-popover');
  const barsHost = element.querySelector('.context-chart-bars');
  const choices = [...menu.querySelectorAll('[data-context-layout]')];
  const pie = buildAbilitiesOverview();
  element.append(pie);
  const bars = buildContextBars({ element, chart: barsHost, controls: element.querySelector('.ac-model-analytics-controls') });
  let latest = null;

  function draw(options) {
    pie.hidden = layout !== 'pie';
    barsHost.hidden = layout !== 'bars';
    choices.forEach(button => {
      const on = button.dataset.contextLayout === layout;
      button.classList.toggle('active', on);
      button.setAttribute('aria-checked', String(on));
    });
    if (!latest) return false;
    // Nothing sent from the open page: there is nothing to draw. A failed estimate still says so.
    element.hidden = latest.bars.known && !latest.bars.bars.length;
    if (element.hidden) return true;
    return layout === 'pie' ? pie.update(...latest.pie.slice(0, 3), { ...latest.pie[3], ...options }) : bars.update(latest.bars, options);
  }
  choices.forEach(button => button.addEventListener('click', () => {
    layout = button.dataset.contextLayout;
    save(layout);
    draw();
  }));

  // The browser opens and closes the menu itself; it only needs its place under the button.
  more.popoverTargetElement = menu;
  menu.addEventListener('beforetoggle', event => { if (event.newState === 'open') menu.style.visibility = 'hidden'; });
  menu.addEventListener('toggle', event => {
    if (event.newState !== 'open') return;
    const anchor = more.getBoundingClientRect(), box = menu.getBoundingClientRect(), gap = 8;
    menu.style.left = `${Math.max(gap, Math.min(anchor.right - box.width, window.innerWidth - box.width - gap))}px`;
    menu.style.top = `${Math.max(gap, Math.min(anchor.bottom + gap, window.innerHeight - box.height - gap))}px`;
    menu.style.visibility = '';
  });
  draw();
  return { element, update(next, options = {}) { latest = next; return draw(options); } };
}
