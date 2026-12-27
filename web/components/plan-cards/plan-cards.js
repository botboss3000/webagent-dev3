// The plans: a slider that asks how many people will chat, and a card for each plan with a monthly or
// yearly price. The Plans page and the landing page's pricing both mount it.
//
//   mountPlanCards(host, { content, plans, action, touch, calm })
//   mountPlanLimits(host, plans)      every limit of every plan, side by side
//
// `content` and `plans` come from loadPlans() (plan-data.js). `action(plan)` says what a card's button
// does: {label, kind: 'primary' | '', disabled, href, onClick(button)}. `touch(event)` gives a press its
// haptic feedback; `calm` is a media query that also holds the bubbles still (canvas-stage).

import { icon } from '../icon/icon.js';
import { mountChatBubbles } from '../chat-bubbles/chat-bubbles.js';
import { LIMITS, cardLines, creditLine, planFor } from './plan-words.js';

// How many bubbles float behind each of the slider's stops.
const BUBBLES = [4, 13, 30, 54, 84];
/** An element with its class and text. */
export const node = (tag, className = '', text = '') => { const el = document.createElement(tag); if (className) el.className = className; if (text) el.textContent = text; return el; };

export function mountPlanCards(host, { content, plans, action, touch = () => {}, calm }) {
  const root = node('div', 'plan-cards'), still = calm || matchMedia('(prefers-reduced-motion: reduce)');
  let period = 'month', bubbles = null;

  /* The slider. */
  const { question, stops, start, beyond } = content.people;
  const ask = node('div', 'plan-ask'), id = 'plan-people-' + Math.random().toString(36).slice(2, 8);
  const label = node('label', 'plan-ask-label', question), range = node('input', 'plan-ask-range'), out = node('output', 'plan-ask-out'), fits = node('span', 'plan-ask-fits');
  label.htmlFor = id; out.htmlFor = id;
  Object.assign(range, { type: 'range', id, min: 0, max: stops.length - 1, step: 1, value: start });
  fits.setAttribute('role', 'status');
  ask.append(label, range, out, fits);

  /* The cards. */
  const grid = node('div', 'plan-grid');
  grid.style.setProperty('--plans', plans.length);
  const cards = plans.map((plan) => {
    const card = node('article', 'plan-card'), head = node('div', 'plan-head'), corner = node('span', 'plan-corner'), name = node('h3', 'plan-name', plan.name);
    card.dataset.plan = plan.id;
    corner.append(...(plan.badge ? [node('span', 'badge plan-badge', plan.badge)] : []), node('span', 'badge plan-fit', 'Fits best'));
    head.append(name, ...(plan.mark ? [node('span', 'badge plan-mark', plan.mark)] : []), corner);
    const price = node('p', 'plan-price'), amount = node('b'), per = node('span');
    price.append(amount, per);
    // A free plan has nothing to bill, so its place stays empty and the cards keep their lines.
    const bill = node('div', 'plan-bill');
    if (plan.price.month) {
      bill.setAttribute('role', 'group'); bill.setAttribute('aria-label', 'Billing period');
      for (const [key, text] of [['month', 'Monthly'], ['year', 'Yearly']]) {
        const b = node('button', '', text); b.type = 'button'; b.dataset.period = key;
        if (key === 'year' && content.yearly) b.append(node('em', '', content.yearly));
        b.addEventListener('click', (event) => { touch(event); setPeriod(key); });
        bill.append(b);
      }
    }
    const lines = node('ul', 'plan-lines');
    for (const [strong, rest] of cardLines(plan, plans)) {
      const li = node('li'), text = node('span');
      li.insertAdjacentHTML('beforeend', icon('check', 16));
      text.append(node('b', '', strong), rest ? ' ' + rest : ''); li.append(text); lines.append(li);
    }
    // What going past the plan costs. Two short lines, always there, so nothing moves when the words change.
    const more = node('p', 'plan-more'), moreCost = node('b'), moreFor = node('span');
    if (plan.credit) { more.insertAdjacentHTML('beforeend', icon('plus', 16)); more.append(moreCost, moreFor); }
    const button = planButton(action(plan), touch);
    card.append(head, node('p', 'plan-for', plan.for), price, bill, lines, more, button);
    grid.append(card);
    return { plan, card, amount, per, moreCost, moreFor, value: plan.price.month };
  });

  // The price counts to its new value.
  function count(card, to) {
    const from = card.value, begun = performance.now();
    card.value = to;
    const say = (n) => { card.amount.textContent = '$' + Math.round(n); };
    if (from === to || still.matches) return say(to);
    const tick = (now) => { if (card.value !== to) return; const u = Math.min(1, Math.max(0, (now - begun) / 500)); say(from + (to - from) * (1 - (1 - u) ** 4)); if (u < 1) requestAnimationFrame(tick); };
    requestAnimationFrame(tick);
  }
  function sayMore() {
    for (const { plan, moreCost, moreFor } of cards) {
      const line = creditLine(plan, stops[Number(range.value)], plans, period);
      if (line) [moreCost.textContent, moreFor.textContent] = line;
    }
  }
  // Every card has the switch, and they all turn together.
  function setPeriod(next) {
    period = next;
    for (const card of cards) { count(card, card.plan.price[period]); card.per.textContent = period === 'year' && card.plan.price.year ? 'a month, billed yearly' : 'a month'; }
    for (const b of grid.querySelectorAll('[data-period]')) b.setAttribute('aria-pressed', String(b.dataset.period === period));
    sayMore();
  }
  function setPeople() {
    const at = Number(range.value), people = stops[at], last = at === stops.length - 1, fit = planFor(people, plans), most = fit.limits.agent_users;
    const past = last || (most != null && people > most);
    const text = `${people.toLocaleString('en-US')}${last ? '+' : ''} people`;
    out.textContent = text; range.setAttribute('aria-valuetext', text + ' a month');
    range.style.setProperty('--at', at / (stops.length - 1));
    fits.textContent = past ? beyond : `${fit.name} fits best`;
    for (const { plan, card } of cards) card.classList.toggle('is-fit', plan === fit);
    sayMore();
    bubbles?.setCount(BUBBLES[Math.round(at / (stops.length - 1) * (BUBBLES.length - 1))]);
  }
  range.addEventListener('input', setPeople);
  // A tapped card becomes the one that fits: the slider goes to its nearest stop. A keyboard has the slider itself.
  for (const { plan, card } of cards) card.addEventListener('click', (event) => {
    if (event.target.closest('button, a') || String(getSelection())) return;
    const now = Number(range.value), own = stops.map((_, at) => at).filter((at) => planFor(stops[at], plans) === plan);
    if (!own.length || own.includes(now)) return;
    touch(event);
    range.value = own.reduce((best, at) => (Math.abs(at - now) < Math.abs(best - now) ? at : best));
    setPeople();
  });

  root.append(ask, grid);
  host.append(root);
  bubbles = mountChatBubbles(ask, { calm });
  setPeriod('month'); setPeople();
  return { element: root, dispose() { bubbles.dispose(); root.remove(); } };
}

/** The button {label, kind, disabled, href, onClick} describes. */
export function planButton({ label, kind, disabled, href, onClick }, touch = () => {}) {
  const button = node(href ? 'a' : 'button', 'btn plan-button' + (kind ? ' btn-' + kind : ''), label);
  if (href) button.href = href;
  else { button.type = 'button'; button.disabled = Boolean(disabled); button.addEventListener('click', (event) => { touch(event); onClick?.(button); }); }
  return button;
}

/** Every limit of every plan, side by side; goes in the cards' element, whose width it follows. */
export function mountPlanLimits(host, plans) {
  const section = node('section', 'plan-limits'), title = node('h2', 'plan-limits-title', 'Every limit'), table = node('table', 'plan-table');
  title.id = 'plan-limits-title'; table.setAttribute('aria-labelledby', title.id);
  const head = table.createTHead().insertRow();
  head.append(node('td'));
  for (const plan of plans) {
    const th = node('th', '', plan.name); th.scope = 'col';
    if (plan.mark) th.append(node('small', '', plan.mark));
    head.append(th);
  }
  for (const [group, rows] of LIMITS) {
    const body = table.createTBody(), first = body.insertRow(), th = node('th', 'plan-table-group', group);
    th.scope = 'colgroup'; th.colSpan = plans.length + 1; first.append(th);
    for (const [name, value] of rows) {
      const row = body.insertRow(), label = node('th', '', name); label.scope = 'row'; row.append(label);
      for (const plan of plans) row.insertCell().textContent = value(plan.limits, plan, plans);
    }
  }
  section.append(title, table);
  host.append(section);
}
