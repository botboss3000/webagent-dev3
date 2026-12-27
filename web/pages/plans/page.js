// Plans: what each plan holds and costs, and the way to change yours. The words, limits and mock parts come
// from loadPlans() (components/plan-cards/plan-data.js); buying goes through the billing service's one-time
// link, as in the Plan row of Manage account (components/plan-panel). Pro and the top-ups are mock data: their
// buttons only say that they are not on sale.

import { mountPageAssets } from '../../shell/page-assets.js';
import { api } from '../../shell/api.js';
import { requestTouchVibration as touch } from '../../components/vibrate/vibrate.js';
import { mountPlanCards, mountPlanLimits } from '../../components/plan-cards/plan-cards.js';
import { loadPlans } from '../../components/plan-cards/plan-data.js';
import { mountPlanCredit } from '../../components/plan-credit/plan-credit.js';
import { mountSilkLines } from '../../components/silk-lines/silk-lines.js';
import { loadDisplayFont } from '../agent/settings-look/settings-look.js';

export const meta = { title: 'Plans', scrollFade: true };

export async function start(mount) {
  loadDisplayFont();
  await mountPageAssets(mount, import.meta.url, {
    html: 'plans.html',
    css: ['../../components/silk-lines/silk-lines.css', '../../components/chat-bubbles/chat-bubbles.css', '../../components/config-controls/config-controls.css', '../../components/plan-cards/plan-cards.css', '../../components/plan-credit/plan-credit.css', 'plans.css'],
  });
  const $ = (name) => mount.querySelector('.plans-' + name), status = $('status');
  const [{ content, plans, credit }, me] = await Promise.all([loadPlans(), api('/auth/me')]);
  $('title').textContent = content.title;
  mountSilkLines($('head'), { drawing: 'tag', spot: $('spot'), text: $('words') });

  // The server gives a guest no plan of their own to read.
  const guest = me.role === 'guest', [mine, billing] = guest ? [null, null]
    : await Promise.all([api('/plan'), api('/billing').catch(() => null)]);
  const own = plans.findIndex((plan) => plan.id === mine?.tier);

  async function open(what, button) {
    button.disabled = true; status.textContent = 'Opening…';
    try { const { url } = await api('/billing/link', 'POST', { what }); status.textContent = ''; location.assign(url); }
    catch (error) { status.textContent = error.status === 404 ? error.message : 'Billing is unavailable right now.'; }
    finally { button.disabled = false; }
  }
  // Something from the design that nobody can buy yet: its button says so for a moment.
  function notYet(button) {
    const label = button.textContent;
    button.textContent = 'Not on sale yet'; button.disabled = true;
    setTimeout(() => { button.textContent = label; button.disabled = false; }, 2000);
  }
  const { element } = mountPlanCards($('body'), { content, plans, touch, action(plan) {
    const at = plans.indexOf(plan);
    if (guest) return { label: at ? 'Create an account' : 'Create a free account', kind: at === 0 ? 'primary' : '', href: '#/account' };
    if (at === own) return { label: 'Your plan', disabled: true };
    // An administrator has no plan limits, so there is nothing to buy.
    if (own < 0) return { label: 'Not needed', disabled: true };
    if (plan.mock) return { label: 'Upgrade to ' + plan.name, kind: at === own + 1 ? 'primary' : '', onClick: notYet };
    if (at < own) return { label: 'Switch to ' + plan.name, onClick: (button) => open('billing_details', button) };
    const offer = billing?.offers?.find((o) => o.what.startsWith(plan.id));
    return { label: 'Upgrade to ' + plan.name, kind: at === own + 1 ? 'primary' : '', disabled: !offer, onClick: (button) => open(offer.what, button) };
  } });
  if (credit) mountPlanCredit(element, { content: credit, plans, own: plans[own]?.id, touch, balance: billing?.summary?.summary?.credit_cents,
    action: (amount) => (guest ? { label: 'Create an account', href: '#/account' } : { label: `Add $${amount} credit`, onClick: notYet }) });
  mountPlanLimits(element, plans);
  if (!guest && own >= 0 && !billing?.offers?.length) status.textContent = 'Plans cannot be bought on this server yet.';
}
