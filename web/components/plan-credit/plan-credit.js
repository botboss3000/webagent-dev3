// Top-ups: prepaid credit that carries on where a plan's own amounts end. The buyer picks an amount and sees
// what it adds on every plan.
//
//   mountPlanCredit(host, { content, plans, own, balance, action, touch })
//
// `host` is the plan cards' element, whose width it follows. `content` is `credit` and `plans` the plans from
// loadPlans() (plan-cards/plan-data.js), `own` the id of the person's plan, `balance` their credit in cents
// (absent: not shown), and `action(amount, refill)` says what the button does: {label, disabled, href, onClick}.
// Today all of it is mock data (config/web/plans-mock.json).

import { createSwitch } from '../config-controls/config-controls.js';
import { icon } from '../icon/icon.js';
import { node, planButton } from '../plan-cards/plan-cards.js';
import { money } from '../plan-cards/plan-words.js';

const count = (n) => n.toLocaleString('en-US');

export function mountPlanCredit(host, { content, plans, own, balance, action, touch = () => {} }) {
  const root = node('section', 'plan-credit'), head = node('div', 'plan-credit-head'), title = node('h2', 'plan-credit-title', content.title);
  title.id = 'plan-credit-title'; root.setAttribute('aria-labelledby', title.id);
  head.append(title, ...(content.mark ? [node('span', 'badge plan-mark', content.mark)] : []));
  if (balance != null) head.append(node('span', 'plan-credit-balance', `Your credit: ${money(balance)}`));

  /* What to add. */
  const pick = node('div', 'plan-credit-card plan-credit-pick'), amounts = node('div', 'plan-credit-amounts');
  let amount = content.amounts[content.start], refill = false;
  amounts.setAttribute('role', 'group'); amounts.setAttribute('aria-label', 'Amount');
  for (const value of content.amounts) {
    const b = node('button', '', money(value * 100)); b.type = 'button'; b.dataset.amount = value;
    b.addEventListener('click', (event) => { touch(event); amount = value; draw(); });
    amounts.append(b);
  }
  const again = node('div', 'plan-credit-refill'), words = node('div'), hint = node('p');
  words.append(node('b', '', 'Refill by itself'), hint);
  const toggle = createSwitch({ label: 'Refill by itself', value: refill, onChange: (on) => { refill = on; draw(); } });
  again.append(words, toggle.element);
  const place = node('div', 'plan-credit-buy');
  pick.append(node('h3', '', 'Add credit'), amounts, again, place);

  /* What it adds, plan by plan. */
  const tile = (name, glyph, text, row) => {
    const el = node('div', 'plan-credit-card'), h = node('h3'), list = node('dl');
    h.insertAdjacentHTML('beforeend', icon(glyph, 18)); h.append(name);
    const rows = plans.map((plan) => {
      const line = node('div'), value = node('dd', 'plan-credit-adds'); if (plan.id === own) line.className = 'is-own';
      const [how] = row(plan); line.append(node('dt', '', plan.name), node('dd', '', how), value); list.append(line);
      return { plan, value };
    });
    el.append(h, node('p', '', text), list);
    return { el, draw: () => { for (const { plan, value } of rows) value.textContent = row(plan)[1]; } };
  };
  const tiles = [
    tile('More people', 'users', content.people, (p) => [money(p.credit.person_cents) + ' each', '+' + count(Math.floor(amount * 100 / p.credit.person_cents))]),
    tile('Messages and models', 'message', content.models, (p) => [`${money(p.credit.models_cents)} included`, '+' + money(amount * 100)]),
  ];

  function draw() {
    for (const b of amounts.children) b.setAttribute('aria-pressed', String(Number(b.dataset.amount) === amount));
    hint.textContent = `Adds ${money(amount * 100)} when less than ${money(content.refill.below * 100)} is left, at most ${content.refill.times} times a month.`;
    for (const t of tiles) t.draw();
    place.replaceChildren(planButton({ kind: 'primary', ...action(amount, refill) }, touch));
  }
  const grid = node('div', 'plan-credit-grid');
  grid.append(pick, ...tiles.map((t) => t.el));
  root.append(head, node('p', 'plan-credit-lead', content.lead), grid);
  draw(); host.append(root);
}
