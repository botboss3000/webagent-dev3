// Top-ups: prepaid credit for model use past what a plan includes. The buyer picks an amount; beside it
// stands the model use each plan includes.
//
//   mountPlanCredit(host, { content, plans, own, balance, owed, action, touch })
//
// `host` is the plan cards' element, whose width it follows. `content` is `credit` and `plans` the plans from
// loadPlans() (plan-cards/plan-data.js), `own` the id of the person's plan, `balance` their credit in cents
// (absent: not shown), `owed` what they owe in cents (shown above 0), and `action(amount)` says what the button does: {label, disabled, href, onClick(button)}.
// `amount` is in dollars, or 'other' for an amount the buyer types on the payment page.

import { icon } from '../icon/icon.js';
import { node, planButton } from '../plan-cards/plan-cards.js';
import { money } from '../plan-cards/plan-words.js';

export function mountPlanCredit(host, { content, plans, own, balance, owed, action, touch = () => {} }) {
  const root = node('section', 'plan-credit'), head = node('div', 'plan-credit-head'), title = node('h2', 'plan-credit-title', content.title);
  title.id = 'plan-credit-title'; root.setAttribute('aria-labelledby', title.id);
  head.append(title);
  if (balance != null) head.append(node('span', 'plan-credit-balance', `Your credit: ${money(balance)}`));

  /* What to add. */
  const pick = node('div', 'plan-credit-card'), amounts = node('div', 'plan-credit-amounts'), place = node('div', 'plan-credit-buy');
  let amount = content.amounts[content.start];
  amounts.setAttribute('role', 'group'); amounts.setAttribute('aria-label', 'Amount');
  for (const value of [...content.amounts, 'other']) {
    const b = node('button', '', value === 'other' ? 'Other' : money(value * 100)); b.type = 'button'; b.dataset.amount = value;
    b.addEventListener('click', (event) => { touch(event); amount = value; draw(); });
    amounts.append(b);
  }
  pick.append(node('h3', '', 'Add credit'), amounts, place);

  /* What each plan includes before any credit is used. */
  const included = node('div', 'plan-credit-card'), name = node('h3'), list = node('dl');
  name.insertAdjacentHTML('beforeend', icon('cpu', 18)); name.append('Model use included');
  for (const plan of plans) {
    const line = node('div', plan.id === own ? 'is-own' : '');
    line.append(node('dt', '', plan.name), node('dd', '', plan.models_cents ? money(plan.models_cents) + ' a month' : 'None')); list.append(line);
  }
  included.append(name, node('p', '', content.models), list);

  function draw() {
    for (const b of amounts.children) b.setAttribute('aria-pressed', String(b.dataset.amount === String(amount)));
    place.replaceChildren(planButton({ kind: 'primary', ...action(amount) }, touch));
  }
  const grid = node('div', 'plan-credit-grid');
  grid.append(pick, included);
  root.append(head, node('p', 'plan-credit-lead', content.lead));
  if (owed > 0) root.append(node('p', 'plan-credit-owed', `You owe ${money(owed)}. Your next purchase pays this first.`));
  root.append(grid);
  draw(); host.append(root);
}
