'use strict';
// Billing on the Model Catalog page: its state, the general markup, the start of charging and the
// payments that wait for a decision, and for each model its price and "Administrators only". The
// private billing service keeps every amount; this page shows them and sends changes, each with a
// Save of its own. Only "Administrators only" belongs to the catalog and waits for the page's Save.
import {createActionRow, createConfigForm, createConfigList, createSelectRow, createTextRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {unfold} from '../../../components/motion/motion.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {centsOf, dollars, markupOf, markupText, priceOf, priceText, withMarkup} from '../../billing-money.js';

const PRICES = [['input', 'Input'], ['cached_input', 'Cached input'], ['cache_write', 'Cache write'], ['output', 'Output']];
const CHECKS = {billing_restored: 'its database was restored', app_changed: 'the app has another history than before'};
const HELD = {unknown_account: 'No account could be matched', account_mismatch: 'It names two different accounts',
  unknown_offer: 'What was bought is not known', other_currency: 'It is not in US dollars', amount_out_of_range: 'The amount is outside its limits',
  not_a_test_buyer: 'The account is not on the list of test buyers', second_plan: 'The account already has a plan that renews'};

const el = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const day = (seconds) => new Date(seconds * 1000).toLocaleDateString();
const count = (number, one, many) => number.toLocaleString() + ' ' + (number === 1 ? one : many);

/** `host` gets the Billing card; `row` is called for each opened model. `request(path, method, body)`
 *  throws an Error with the answer in `body`; `nameOf(entryId)` is a catalog model's name. */
export function createCatalogBilling(host, {request, nameOf}) {
  let overview = null, prices = null, failure = '', priceFailure = '', live = true;
  const shown = new Set();
  const card = el('section', 'card catalog-billing');
  card.setAttribute('aria-label', 'Billing');
  host.append(card);

  async function loadPrices() {
    prices = null; priceFailure = '';
    if (!overview?.configured) return;
    try {
      const {revision, markup_bp: markup, entries} = await request('/admin/billing/prices');
      prices = {revision, markup, of: new Map(entries.map((price) => [key(price.entry_id, price.model), price]))};
    } catch (error) { priceFailure = error.message; }
  }
  async function load() {
    try { overview = await request('/admin/billing'); failure = ''; } catch (error) { failure = error.message; }
    await loadPrices();
    if (!live) return;
    paint();
    for (const part of [...shown]) if (part.body.isConnected) part.paint(); else shown.delete(part);
  }
  const key = (id, model) => id + '\n' + model;

  /** Saves prices or the markup; asks first when billing finds the change unusually large. */
  async function savePrices(change) {
    const body = {revision: prices.revision, entries: [], ...change, confirm_large_change: false};
    let answer;
    try { answer = await request('/admin/billing/prices', 'PUT', body); } catch (error) {
      if (error.body?.error !== 'confirm_large_change') throw error;
      const models = (error.body.models || []).map((pair) => nameOf(pair.entry_id));
      if (!await confirmDialog({title: 'Change this much?', approveLabel: 'Change', from: card,
        text: 'What owners pay changes to more than 3 times, or less than a third of, what it was: ' + models.join(', ') + '.'})) throw Error('Not saved.');
      answer = await request('/admin/billing/prices', 'PUT', {...body, confirm_large_change: true});
    }
    prices.revision = answer.revision;
    for (const price of body.entries) prices.of.set(key(price.entry_id, price.model), price);
    if (body.markup_bp != null) prices.markup = body.markup_bp;
    for (const part of shown) part.sums?.();
  }

  // ── The card ──
  const line = (list, title, value, hint = '') => {
    const {control} = createActionRow(list, {title, hint, hover: false});
    control.replaceChildren(el('span', 'catalog-billing-value', value));
  };
  function stateText() {
    const {state, connected, paused, charging_since: since, service} = overview;
    if (!connected) return ['Not reachable', (paused ? 'Catalog models are paused for everyone who pays. ' : '') + 'Prices and balances can\'t be read until billing answers again.'];
    const test = service?.test_mode ? 'Payments are a test. ' : '';
    if (state === 'charging') return ['Charging' + (since ? ' since ' + day(since) : ''), test + (paused ? 'Catalog models are paused, because billing is behind with the calls.' : 'Owners pay for calls of catalog models.')];
    if (state === 'check_needed') {
      const why = service?.check_reason;
      return ['Needs a check', test + 'Billing stopped charging' + (why ? ' because ' + (CHECKS[why] || why.replaceAll('_', ' ')) : '') + '. Calls are kept and charged when you start charging again.'];
    }
    return ['Not charging yet', test + 'Nobody pays until you start charging.'];
  }
  function paint() {
    const head = el('div', 'card-head');
    head.append(el('h3', 'card-title', 'Billing'));
    card.replaceChildren(head);
    if (failure || !overview) { card.append(el('p', 'card-hint', 'Billing unavailable: ' + failure)); return; }
    if (!overview.configured) {
      card.append(el('p', 'card-hint', 'Billing isn\'t set up. Nobody pays for catalog models, and they need no prices.'));
      return;
    }
    const refresh = el('button', 'btn btn-sm', 'Refresh');
    refresh.type = 'button';
    refresh.onclick = async () => { refresh.disabled = true; await load(); };
    head.append(refresh);
    const list = createConfigList(card, {label: 'Billing', plain: true});
    line(list, 'State', ...stateText());
    const {unread_calls: unread, waiting_changes: changes, service} = overview;
    line(list, 'Unread usage', unread == null ? '—' : count(unread, 'call', 'calls'),
      'Calls billing has not read yet.' + (changes ? ' ' + count(changes, 'change', 'changes') + ' of an account level also wait' + (changes === 1 ? 's.' : '.') : ''));
    if (service?.unpriced_models_total) {
      const models = service.unpriced_models.map((model) => nameOf(model.entry_id));
      line(list, 'Used without a price', count(service.unpriced_models_total, 'model', 'models'), 'Nobody was charged for these calls: ' + models.join(', ') + '.');
    }
    markup(list);
    if (overview.connected && overview.state !== 'charging') start(list);
    held();
  }
  function markup(list) {
    if (!prices) { line(list, 'General markup', '—', priceFailure); return; }
    const form = createConfigForm(card, {saveLabel: 'Save markup', onSave: async (values) => {
      const next = markupOf(values.markup);
      if (next == null) throw Error('Enter a percentage from 0 to 1,000, with at most 2 decimals.');
      await savePrices({markup_bp: next});
    }});
    const field = createTextRow(list, {title: 'General markup', hint: 'Added to every price without a markup of its own, in percent.', value: markupText(prices.markup), form, key: 'markup'});
    number(field, '%');
    field.row.after(form.element);
  }
  function start(list) {
    createActionRow(list, {title: 'Start charging', hint: 'Every published model that is open to owners needs a price first.', actions: [{label: 'Start charging', kind: 'primary', onClick: async () => {
      if (!prices) throw Error(priceFailure || 'The prices could not be read.');
      if (!await confirmDialog({title: 'Start charging?', approveLabel: 'Start charging', from: card,
        text: 'From now on owners pay for each call of a catalog model, from their allowance or credit. Models that run through a bridge are for administrators only from then on.\n\nThis page can\'t stop it again: only switching billing off in the app\'s settings does.'})) return;
      try { await request('/admin/billing/start', 'POST', {prices_revision: prices.revision}); } catch (error) {
        const models = (error.body?.models || []).map((pair) => nameOf(pair.entry_id));
        throw models.length ? Error(error.message + ' ' + models.join(', ') + '.') : error;
      }
      await load();
    }}]});
  }

  // ── Payments that wait for a decision ──
  function held() {
    const {held_payments: payments = [], held_payments_total: total = 0} = overview.service || {};
    if (!total) return;
    card.append(el('h4', 'card-title catalog-billing-held', 'Payments That Wait For A Decision'));
    if (total > payments.length) card.append(el('p', 'card-hint', 'The newest ' + payments.length + ' of ' + total + '.'));
    const list = createConfigList(card, {label: 'Payments that wait for a decision'});
    for (const payment of payments) list.append(heldItem(payment));
  }
  function heldItem(payment) {
    const item = el('div', 'list-item'), head = el('button', 'list-row cfr-row'), body = el('div', 'list-body');
    head.type = 'button'; head.setAttribute('aria-expanded', 'false');
    const label = el('span', 'list-text');
    const what = {plus: 'Plus', credit: 'Credit'}[payment.kind] || 'Unknown purchase';
    label.append(el('span', 'list-title', money(payment) + ' · ' + what + ' · ' + day(payment.received_at)),
      el('span', 'list-hint', (HELD[payment.reason] || payment.reason) + '. Payment ' + payment.payment_ref + ' (' + payment.method + ')'));
    head.append(label, el('span', 'list-chevron', '›'));
    head.onclick = () => { const open = item.classList.toggle('expanded'); head.setAttribute('aria-expanded', open); if (open && !body.childElementCount) decide(payment, body); unfold(body, open); };
    item.append(head, body);
    return item;
  }
  async function decide(payment, body) {
    body.append(el('p', 'card-hint', 'Loading accounts…'));
    let accounts, unreadable;
    try { ({accounts, unreadable = []} = await request('/admin/access/accounts')); } catch (error) { body.replaceChildren(el('p', 'cfr-error', error.message)); return; }
    body.replaceChildren();
    const lost = [payment.user, payment.other_user].filter((id) => unreadable.includes(id));
    if (lost.length) body.append(el('p', 'cfr-error', 'This payment belongs to an account that cannot be read: ' + lost.join(', ') + '. Decide after its record is repaired.'));
    const list = createConfigList(body, {plain: true});
    const people = accounts.filter((account) => account.role !== 'guest').map((account) => [account.user_id, account.username]);
    const known = people.some(([id]) => id === payment.user) ? payment.user : '';
    const user = createSelectRow(list, {title: 'Account', hover: false, options: [['', 'Choose…'], ...people], value: known,
      hint: payment.other_user ? 'The payment also belongs to ' + (people.find(([id]) => id === payment.other_user)?.[1] || payment.other_user) + '.' : ''});
    const amount = createTextRow(list, {title: 'Credit to give', hover: false, hint: 'In dollars. This payment does not say what it is worth here.'});
    number(amount, '$'); amount.row.hidden = !payment.needs_credit_cents;
    const reason = createTextRow(list, {title: 'Reason', hover: false, maxLength: 300, hint: 'Kept with the decision in billing.'});
    const send = async (decision) => {
      const why = reason.getValue().trim();
      if (!why) throw Error('Enter a reason.');
      const fields = {reason: why, decision};
      if (decision === 'assign') {
        if (!user.getValue()) throw Error('Choose an account.');
        fields.user = user.getValue();
        if (!amount.row.hidden) {
          fields.credit_cents = centsOf(amount.getValue());
          if (!fields.credit_cents) throw Error('Enter the credit in dollars, with at most 2 decimals.');
        }
      }
      try { await request('/admin/billing/held-payments/' + encodeURIComponent(payment.held_id), 'POST', fields); } catch (error) {
        // The paid period ended while the page was open.
        if (error.body?.field === 'credit_cents' && amount.row.hidden) { amount.row.hidden = false; throw Error('This payment needs an amount of credit now.'); }
        throw error;
      }
      await load();
    };
    createActionRow(list, {title: 'Decision', hover: false, hint: '"Already refunded" only records that you gave the money back at the payment provider.', actions: [
      {label: 'Already refunded', onClick: async () => {
        if (await confirmDialog({title: 'Record it as refunded?', approveLabel: 'Record', from: card, text: 'Nobody gets anything for this payment, and this can\'t be changed later. It moves no money: refund it at the payment provider first.'})) await send('refunded');
      }}, {label: 'Give it to the account', kind: 'primary', onClick: () => send('assign')}]});
  }
  const money = ({amount_minor: amount, currency}) => currency === 'usd' ? dollars(amount) : amount.toLocaleString() + ' ' + String(currency).toUpperCase() + ' (smallest unit)';

  // ── One model ──
  /** Adds "Administrators only" and the price to an opened model's details. */
  function mount(body, row, save) {
    if (!row.entry_id || row.provider === 'local') return;
    const section = el('div', 'catalog-price');
    section.addEventListener('click', (event) => event.stopPropagation());
    body.append(section);
    const part = {body: section, paint: () => paintRow(part, section, row, save)};
    shown.add(part);
    part.paint();
  }
  function paintRow(part, section, row, save) {
    section.replaceChildren();
    part.sums = null;
    const list = createConfigList(section, {label: 'Who may use and what it costs'});
    if (String(row.provider || '').endsWith('_bridge')) {
      const closed = !!overview?.bridges_closed;
      createToggleRow(list, {title: 'Administrators only', hover: false, value: closed, disabled: true,
        hint: closed ? 'Always on for a model that runs through a bridge.' : 'Turns on by itself when billing starts charging, for every model that runs through a bridge. It can\'t be turned off then.'});
      return;
    }
    createToggleRow(list, {title: 'Administrators only', hover: false, value: !!row.administrators_only, draft: true,
      hint: 'Only agents that an administrator pays for can use this model. Applies after Save.',
      onSave: async (on) => {
        const before = row.administrators_only;
        row.administrators_only = on;
        try { await save(); } catch (error) { row.administrators_only = before; throw error; }
      }});
    if (!overview?.configured) { line(list, 'Price', 'None needed', 'Billing isn\'t set up.'); return; }
    if (!prices) { line(list, 'Price', '—', priceFailure || failure); return; }
    priceForm(part, list, section, row);
  }
  function priceForm(part, list, section, row) {
    const saved = () => prices.of.get(key(row.entry_id, row.model));
    const text = (value) => value == null ? '' : priceText(value);
    const price = saved(), long = price?.long_context;
    const form = createConfigForm(section, {saveLabel: 'Save price', resetLabel: 'Reload', onSave: async (values) => {
      const next = read(values);
      if (typeof next === 'string') throw Error(next);
      await savePrices({entries: [{entry_id: row.entry_id, model: row.model, ...next}]});
      sums();
    }, onReset: async () => { await loadPrices(); part.paint(); }});
    const fields = [];
    const field = (name, title, value, hint, unit = '$', placeholder = '') => {
      const made = createTextRow(list, {title, hint, value, placeholder, form, key: name, hover: false});
      number(made, unit); fields.push(made);
      return made;
    };
    for (const [name, title] of PRICES) field(name, title, text(price?.[name]), name === 'cache_write' ? 'Empty: the input price.' : name === 'input' ? 'Dollars per million tokens, as are the others.' : '');
    const more = createToggleRow(list, {title: 'Other prices for long context', hover: false, value: !!long, form, key: 'long', hint: 'They replace the prices above for a whole call whose input is larger than the limit.'});
    const longer = [field('long_above', 'Longer than', long ? String(long.above_input_tokens) : '', 'Input tokens of one call.', '')];
    for (const [name, title] of PRICES) longer.push(field('long_' + name, title + ', long context', text(long?.[name]), name === 'cache_write' ? 'Empty: the input price.' : ''));
    const own = field('markup', 'Own markup', price?.markup_bp == null ? '' : markupText(price.markup_bp), 'In percent. Empty: the general markup.', '%', markupText(prices.markup));
    const pays = el('p', 'catalog-price-pays');
    pays.setAttribute('aria-live', 'polite');
    section.append(pays, form.element);
    // What owners would pay with what is typed now, worked out as billing charges it.
    function sums() {
      for (const {row: line} of longer) line.hidden = !more.control.checked;
      own.control.placeholder = markupText(prices.markup);
      const next = read(form.values());
      if (typeof next === 'string') { pays.textContent = saved() || Object.values(form.values()).some(Boolean) ? next : 'No price yet.'; return; }
      const markup = next.markup_bp ?? prices.markup;
      const pay = (from) => '$' + priceText(withMarkup(from.input, markup)) + ' in / $' + priceText(withMarkup(from.output, markup)) + ' out';
      pays.textContent = 'Owners pay ' + pay(next) + ' per million tokens.'
        + (next.long_context ? ' Above ' + next.long_context.above_input_tokens.toLocaleString() + ' input tokens: ' + pay(next.long_context) + '.' : '');
    }
    part.sums = sums;
    list.addEventListener('input', sums);
    list.addEventListener('change', sums);
    sums();
  }
  /** The typed price as billing takes it, or what is wrong with it. */
  function read(values) {
    const four = (prefix, where) => {
      const found = {};
      for (const [name, title] of PRICES) {
        const typed = values[prefix + name].trim();
        found[name] = typed ? priceOf(typed) : null;
        if (found[name] == null && (typed || name !== 'cache_write')) return title + where + ': enter dollars from 0 to 10,000, with at most 6 decimals.';
      }
      return found;
    };
    const base = four('', '');
    if (typeof base === 'string') return base;
    let long = null;
    if (values.long) {
      const above = values.long_above.trim().replaceAll(',', '');
      if (!/^[1-9]\d{0,8}$/.test(above)) return 'Longer than: enter a number of tokens.';
      long = four('long_', ', long context');
      if (typeof long === 'string') return long;
      long = {above_input_tokens: Number(above), ...long};
    }
    const own = values.markup.trim() ? markupOf(values.markup) : null;
    if (values.markup.trim() && own == null) return 'Own markup: enter a percentage from 0 to 1,000, with at most 2 decimals.';
    return {...base, long_context: long, markup_bp: own};
  }
  // A short field for a number, with its unit beside it.
  function number(field, unit) {
    field.control.inputMode = 'decimal';
    field.control.autocomplete = 'off';
    field.control.classList.add('catalog-price-input');
    if (unit) field.control[unit === '$' ? 'before' : 'after'](el('span', 'catalog-price-unit', unit));
  }
  return {load, mount, destroy: () => { live = false; shown.clear(); card.remove(); }};
}
