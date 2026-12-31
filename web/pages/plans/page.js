// Plans: what each plan holds and costs, and the way to change yours. The words, limits and mock parts come
// from loadPlans() (components/plan-cards/plan-data.js); buying a plan or credit goes through the billing
// service's one-time link, as in the Plan row of Manage account (components/plan-panel). Pro is mock data:
// its button only says that it is not on sale.

import { mountPageAssets } from '../../shell/page-assets.js';
import { api } from '../../shell/api.js';
import { requestTouchVibration as touch } from '../../components/vibrate/vibrate.js';
import { mountPlanCards, mountPlanLimits } from '../../components/plan-cards/plan-cards.js';
import { loadPlans } from '../../components/plan-cards/plan-data.js';
import { mountPlanCredit } from '../../components/plan-credit/plan-credit.js';
import { rememberPayment } from '../../components/plan-panel/payment.js';
import { mountSilkLines } from '../../components/silk-lines/silk-lines.js';
import { loadDisplayFont } from '../shared/settings-look/settings-look.js';

export const meta = { title: 'Plans', wide: true };

/** Shows the sidebar's sign-in form, which a phone keeps in its drawer, to a visitor who is not signed in. */
function openSignIn() {
  if (!matchMedia('(min-width: 901px)').matches && !document.body.classList.contains('menu-open')) document.dispatchEvent(new CustomEvent('shell:sidebar'));
  document.querySelector('.account-sign-in input')?.focus();
}

export async function start(mount) {
  loadDisplayFont();
  await mountPageAssets(mount, import.meta.url, {
    html: 'plans.html',
    css: ['../../components/silk-lines/silk-lines.css', '../../components/chat-bubbles/chat-bubbles.css', '../../components/plan-cards/plan-cards.css', '../../components/plan-credit/plan-credit.css', 'plans.css'],
  });
  const $ = (name) => mount.querySelector('.plans-' + name), status = $('status');
  // Pricing on the landing page leads here before anyone has signed in.
  const signedOut = Boolean(window.__webagentSignedOut);
  const [{ content, plans, credit }, me] = await Promise.all([loadPlans(), signedOut ? { role: 'guest' } : api('/auth/me')]);
  $('title').textContent = content.title;
  mountSilkLines($('head'), { drawing: 'tag', spot: $('spot'), text: $('words') });

  // The server gives a guest no plan of their own to read.
  const guest = me.role === 'guest', [mine, billing] = guest ? [null, null]
    : await Promise.all([api('/plan'), api('/billing').catch(() => null)]);
  // Nothing is for sale without a working billing connection, or while buying is paused for this account.
  const connected = Boolean(billing?.configured && billing.connected), paused = Boolean(connected && billing.summary?.purchases_blocked);
  const offers = connected && !paused ? billing.offers || [] : [];
  $('test').hidden = !(billing?.test_mode && offers.length);
  const own = plans.findIndex((plan) => plan.id === mine?.tier);

  async function open(body, button, offer = null) {
    button.disabled = true; status.textContent = 'Opening…';
    try { const { url } = await api('/billing/link', 'POST', body); status.textContent = ''; rememberPayment(me.user_id, offer, { plan: mine, billing }); location.assign(url); }
    // The line stands below the table of every limit, out of sight of the button.
    catch (error) { status.textContent = error.data?.message || 'Billing is unavailable right now.'; status.scrollIntoView({ block: 'center' }); }
    finally { button.disabled = false; }
  }
  /** A top-up's button: the billing service sells $20 as `credit_20`, and another amount as `credit_other`. */
  function topUp(amount) {
    if (signedOut) return signUp;
    if (guest) return { label: 'Create an account', href: '#/account' };
    if (own < 0) return { label: 'Not needed', disabled: true };
    const offer = offers.find((o) => o.kind === 'credit' && o.code === 'credit_' + amount);
    return { label: amount === 'other' ? 'Add another amount' : `Add $${amount} credit`, disabled: !offer, onClick: (button) => open({ offer: offer.code }, button, offer) };
  }
  // Something nobody can buy here yet: its button says so for a moment.
  function notYet(button) {
    const label = button.textContent;
    button.textContent = 'Not on sale yet'; button.disabled = true;
    setTimeout(() => { button.textContent = label; button.disabled = false; }, 2000);
  }
  const signUp = { label: 'Sign in or sign up', onClick: openSignIn };
  const { element } = mountPlanCards($('body'), { content, plans, touch, action(plan) {
    const at = plans.indexOf(plan);
    if (signedOut) return { ...signUp, kind: at === 0 ? 'primary' : '' };
    if (guest) return { label: at ? 'Create an account' : 'Create a free account', kind: at === 0 ? 'primary' : '', href: '#/account' };
    if (at === own) return { label: 'Your plan', disabled: true };
    // An administrator has no plan limits, so there is nothing to buy.
    if (own < 0) return { label: 'Not needed', disabled: true };
    if (plan.mock) return { label: 'Upgrade to ' + plan.name, kind: at === own + 1 ? 'primary' : '', onClick: notYet };
    if (at < own) return { label: 'Switch to ' + plan.name, disabled: !connected, onClick: (button) => open({ details: true }, button) };
    const offer = offers.find((o) => o.kind === plan.id);
    return { label: 'Upgrade to ' + plan.name, kind: at === own + 1 ? 'primary' : '', disabled: !offer, onClick: (button) => open({ offer: offer.code }, button, offer) };
  } });
  if (credit) mountPlanCredit(element, { content: credit, plans, own: plans[own]?.id, touch, balance: billing?.summary?.credit_cents, owed: billing?.summary?.owed_cents, action: topUp });
  mountPlanLimits(element, plans);
  if (!guest && own >= 0 && !offers.length) status.textContent = paused ? 'Buying is paused for this account. Contact the administrator.' : 'Plans cannot be bought on this server yet.';
}
