/* The silk lines under the headings of the lower sections, and Pricing: the same components, words and limits as the app's
 * Plans page (web/components/plan-cards, silk-lines), so the two cannot differ. A module, because components are; the other
 * scripts of the page are plain ones. It reads the public plans (GET /api/v3/plans) and sends nothing. */
import { mountPlanCards } from '../components/plan-cards/plan-cards.js';
import { loadPlans } from '../components/plan-cards/plan-data.js';
import { mountSilkLines } from '../components/silk-lines/silk-lines.js';

const { calm } = window.WebAgentMotion;
for (const heading of document.querySelectorAll('.hdr[data-silk]')) {
  mountSilkLines(heading, { drawing: heading.dataset.silk, spot: heading.querySelector('.sp'), text: heading.querySelector('.hdz'), calm });
}

const host = document.querySelector('#plans');
try {
  const { content, plans } = await loadPlans();
  host.replaceChildren();
  mountPlanCards(host, { content, plans, calm, action: (plan) => (plan.price.month
    ? { label: 'See plan details', kind: plan.badge ? 'primary' : '', href: '/app#/plans' } : { label: 'Start free', href: '/app' }) });
} catch {
  host.innerHTML = '<p>The plans could not be loaded. <a href="/app#/plans">See them in the app</a></p>';
}
