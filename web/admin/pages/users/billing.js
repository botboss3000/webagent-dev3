'use strict';
// Billing on the Users page: the monthly amount of a gifted Plus, and a panel with what may be done
// about one account's catalog models, corrections and a blocked purchase. The private billing service
// keeps the amounts; the app keeps the administrator's own switch, which works without billing.
import {createActionRow, createConfigList, createSelectRow, createTextRow} from '../../../components/config-rows/config-rows.js';
import {centsOf, dollars} from '../../billing-money.js';
import {el, request, button} from './support.js';

const MOST_USERS = 200, MOST_MONTHLY = 1_000_000, MOST_CORRECTION = 10_000_000;
const WHY = {no_balance: 'the account never had an allowance or credit', used_up: 'the allowance and credit are used up'};

/** Whether an administrator gave this account a level above Free, which may not show at the moment
 *  because a paid one runs. `order` lists the levels from the highest. */
function gifted(order, account) {
  const rank = order.indexOf(account.granted_tier || account.tier_id);
  return account.role === 'user' && rank >= 0 && rank < order.indexOf('free');
}

/** Billing's part of the Users page for the answer of the accounts route and the levels' order. */
export async function usersBilling(data, order) {
  const marks = data.billing || {};
  const access = marks.catalog_access || {}, blocked = new Set(marks.purchases_blocked || []);
  const overview = await request('/admin/billing').catch((error) => ({failure: error.message}));
  const allowances = new Map();
  let failure = overview.failure || '';
  const people = overview.configured ? data.accounts.filter((account) => gifted(order, account)) : [];
  for (let at = 0; at < people.length && !failure; at += MOST_USERS) {
    const users = people.slice(at, at + MOST_USERS).map((account) => account.user_id).join(',');
    try {
      for (const row of (await request('/admin/billing/gift-allowances?users=' + encodeURIComponent(users))).allowances) allowances.set(row.user, row);
    } catch (error) { failure = error.message; }
  }

  /** The monthly amount under the level of an account with gifted Plus, else null. */
  function monthly(account) {
    if (!people.includes(account)) return null;
    const row = allowances.get(account.user_id);
    const wrap = el('div', 'members-tier-end'), label = el('label', 'members-user-sub', 'Monthly amount ($)'), input = el('input', 'ac-input members-monthly');
    input.inputMode = 'decimal'; input.autocomplete = 'off';
    input.setAttribute('aria-label', 'Monthly amount in dollars for ' + account.username);
    label.append(input);
    const save = button('Save', store), note = el('div', 'members-user-sub members-monthly-note');
    note.setAttribute('role', 'status');
    let saved = row?.monthly_cents ?? 0;
    const used = row?.used_cents ? dollars(row.used_cents) + ' used this month' : '';
    const text = (cents) => (cents / 100).toFixed(2);
    input.value = row ? text(saved) : '';
    save.disabled = true;
    input.disabled = !row;
    note.textContent = row ? used : failure;
    input.oninput = () => { save.disabled = centsOf(input.value) === saved; };
    async function store() {
      const cents = centsOf(input.value);
      if (cents == null || cents > MOST_MONTHLY) { note.textContent = 'Enter dollars from 0 to 10,000, with at most 2 decimals.'; return; }
      save.disabled = true; note.textContent = 'Saving…';
      try {
        const answer = await request('/admin/billing/gift-allowances/' + encodeURIComponent(account.user_id), 'PUT', {monthly_cents: cents});
        saved = answer.monthly_cents; input.value = text(saved);
        note.textContent = 'Saved' + (used ? '. ' + used : '');
      } catch (error) { note.textContent = error.message; save.disabled = false; }
    }
    wrap.append(label, save, note);
    return wrap;
  }

  function openPanel(account, host, reload) {
    host.querySelector('[data-account-manager]')?.remove();
    const panel = el('section', 'members-policy members-billing');
    panel.dataset.accountManager = account.user_id;
    panel.setAttribute('aria-label', 'Catalog models and billing of ' + account.username);
    panel.append(el('div', 'members-policy-title', 'Catalog models & billing of ' + account.username));
    host.append(panel);
    const list = createConfigList(panel, {label: 'Catalog models'});
    const own = account.catalog_models;
    createSelectRow(list, {title: 'Catalog models', hover: false, options: [['', 'As billing says'], ['yes', 'Allowed'], ['no', 'Not allowed']],
      value: own == null ? '' : own ? 'yes' : 'no', hint: 'Your own switch. "Allowed" and "Not allowed" win over billing.',
      onSave: async (choice) => {
        const allowed = choice === '' ? null : choice === 'yes';
        await request('/admin/access/accounts/' + encodeURIComponent(account.user_id) + '/catalog-models', 'PUT', {allowed});
        account.catalog_models = allowed;
      }});
    const says = access[account.user_id];
    const value = says ? (says.allowed ? 'Allowed' : 'Not allowed') : 'Nothing yet';
    fact(list, 'Billing says', overview.configured === false ? 'Not set up' : value,
      says && !says.allowed && WHY[says.reason] ? 'Because ' + WHY[says.reason] + '.' : '');
    if (overview.configured === false) panel.append(el('p', 'members-empty', 'Billing isn\'t set up, so there is no credit to correct.'));
    else if (failure && overview.connected == null) panel.append(el('p', 'members-empty', 'Billing unavailable: ' + failure));
    else {
      if (!overview.connected) panel.append(el('p', 'members-empty', 'Billing is not reachable. Nothing can be changed until it answers again.'));
      if (blocked.has(account.user_id)) block(list, account, reload);
      correction(panel, account);
    }
    const close = button('Close', () => panel.remove());
    panel.append(close);
    panel.scrollIntoView({block: 'nearest'});
    list.querySelector('select').focus();
  }

  function block(list, account, reload) {
    const why = reason(list, 'Buying is blocked', 'After a dispute about a payment. Enter a reason to let the account buy again.');
    createActionRow(list, {title: 'Let the account buy again', hover: false, actions: [{label: 'Clear the block', onClick: async () => {
      await request('/admin/billing/purchase-block/' + encodeURIComponent(account.user_id) + '/clear', 'POST', {reason: typed(why)});
      blocked.delete(account.user_id);
      await reload();
    }}]});
  }

  function correction(panel, account) {
    panel.append(el('div', 'members-policy-title members-billing-part', 'Correct the balance'));
    const list = createConfigList(panel, {label: 'Correct the balance'});
    const what = createSelectRow(list, {title: 'What', hover: false, value: 'credit', options: [['credit', 'Credit'], ['allowance', 'Allowance of the running period'], ['owed', 'Amount owed']]});
    const amount = createTextRow(list, {title: 'Amount', hover: false, hint: 'In dollars: 5 adds, -5 takes away.'});
    amount.control.autocomplete = 'off';
    const why = reason(list, 'Reason', 'Kept with the correction in billing.');
    const done = el('p', 'members-user-sub members-billing-done');
    done.setAttribute('role', 'status');
    // One form is one correction: billing makes it once however often the same reference is sent.
    // `unsure`: an answer got lost, so billing may have made it.
    let reference = crypto.randomUUID(), sent = null, unsure = false;
    const lock = (on) => { for (const field of [what, amount, why]) field.setDisabled(on); };
    const {buttons: [send]} = createActionRow(list, {title: 'Send', hover: false, actions: [
      {label: 'Correct', kind: 'primary', onClick: async () => {
        done.textContent = '';
        if (!sent) {
          const cents = centsOf(amount.getValue(), {minus: true});
          if (!cents || Math.abs(cents) > MOST_CORRECTION) throw Error('Enter dollars up to 100,000, with at most 2 decimals and not 0.');
          sent = {user: account.user_id, what: what.getValue(), amount_cents: cents, reason: typed(why), reference};
        }
        lock(true);
        let answer;
        try {
          answer = await request('/admin/billing/adjustments', 'POST', sent);
          if (!Number.isFinite(answer.credit_cents)) throw Error('Half an answer');
        } catch (error) {
          if (!notMade(error, unsure)) {
            // Perhaps billing did it, so only the very same correction may be sent again.
            unsure = true; send.textContent = 'Try again';
            throw error.body?.error ? error : Error('No answer came, so the result is unknown. You can try again.');
          }
          fresh(false);
          const left = error.body?.available_cents;
          throw left == null ? error : Error(error.message + ' There is ' + dollars(left) + '.');
        }
        fresh(true);
        done.textContent = 'Corrected. Now: ' + dollars(answer.credit_cents) + ' credit, ' + dollars(answer.allowance_left_cents) + ' allowance left, ' + dollars(answer.owed_cents) + ' owed.';
      }}]});
    function fresh(empty) {
      sent = null; unsure = false; reference = crypto.randomUUID();
      send.textContent = 'Correct';
      lock(false);
      if (empty) { amount.setValue(''); why.setValue(''); }
    }
    panel.append(done);
  }

  /** Whether `error` proves that the correction was not made. After a lost answer (`unsure`) only a refusal does that
   * billing gives once it has found no correction with this reference. */
  function notMade(error, unsure) {
    const code = error.body?.error;
    if (unsure) return code === 'not_enough' || code === 'no_allowance_period';
    return Boolean(code) && (error.status < 500 || error.status === 503);
  }

  const reason = (list, title, hint) => createTextRow(list, {title, hint, hover: false, maxLength: 300, placeholder: 'Reason'});
  function typed(row) {
    const text = row.getValue().trim();
    if (!text) throw Error('Enter a reason.');
    return text;
  }
  const fact = (list, title, value, hint) => createActionRow(list, {title, hint, hover: false}).control.replaceChildren(el('span', 'list-trailing', value));
  return {monthly, openPanel};
}
