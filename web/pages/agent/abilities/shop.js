// The Shop ability's connection: one shop per agent, set by its owner or an operator.
// The secret is sent once and never shown again (docs/shop.md).
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};
const button = (text, cls = '') => { const el = node('button', ('ac-btn ac-btn-sm ' + cls).trim(), text); el.type = 'button'; return el; };
// Every field, the menu included, is one width: the column on a phone, 28em on a desktop.
const WIDTH = 'min(28em, 100%)';
const input = (label, value = '', type = 'text') => {
  const el = node('input', 'ac-input'); el.type = type; el.value = value; el.style.width = WIDTH;
  el.maxLength = 500; el.setAttribute('aria-label', label); return el;
};
// The app's settings field: its name, its control and its hint kept together (.ac-gate-param).
const field = (name, control, ...hints) => {
  const el = node('div', 'ac-gate-param'), slot = node('div', 'ac-gate-param-control');
  const label = node('label', 'ac-gate-param-name', name);
  if (!control.id) control.id = 'shop-' + Math.random().toString(36).slice(2);
  label.htmlFor = control.id;
  slot.append(control); el.append(label, slot, ...hints.filter(Boolean)); return el;
};
const steps = {
  shopify: [
    'In Shopify, open the Dev Dashboard and create an app in your own organization.',
    'Give it access to read products, read discounts and read orders, then install it on your shop.',
    'For order status questions: in the app\'s Settings, Access requests, "Protected customer data access", request the email field (custom apps get it at once).',
    'Type your shop\'s .myshopify.com address and copy the app\'s client ID and secret into the fields below, then save and test.',
  ],
  woocommerce: [
    'Your shop needs WooCommerce 10.0 or later (it makes the payment links).',
    'Selling needs no key: type the shop\'s address below and save.',
    'For order status questions, add a read-only REST API key: WooCommerce > Settings > Advanced > REST API > Add key, permission Read. Copy its consumer key and secret below.',
  ],
};

export function buildShopControls({ ability, request, scope, canManage, levelId }) {
  if (ability.id !== 'shop') return null;
  const panel = node('section', 'v3-shop-settings');
  panel.style.padding = '4px 12px 12px';
  const intro = node('p', 'ac-hint', 'Not yet proven with a real shop: it was tested against a pretend shop only. Try it with your own shop and a test order before relying on it.');
  const loading = node('p', 'ac-hint', 'Loading the shop connection…');
  const body = node('div');
  panel.append(node('h4', '', 'Shop connection'), intro, loading, body);
  // The connection is the agent's own, the same at every capability level: the page always has a
  // level picked (Operator by default), so the level never locks it. The server checks who may edit.
  const editable = canManage === true;
  const base = scope + '/shop';
  let revision = null, busy = false;
  // The one place the result of Save, Test and Remove is shown and announced, beside them.
  const result = node('p', 'ac-hint v3-shop-result');
  result.setAttribute('role', 'status');
  const report = (text, failed = false) => {
    if (!panel.isConnected) return;
    result.textContent = text;
    result.style.color = failed ? 'var(--danger)' : '';
  };
  const locks = () => { for (const el of body.querySelectorAll('button, input, select')) el.disabled = busy || !editable || revision === null; };
  // A failed request keeps the form as typed and its reason beside the buttons; only a
  // conflict (someone else saved meanwhile) reloads, and says so.
  const act = async (operation, done) => {
    if (busy || !panel.isConnected) return;
    busy = true; locks(); report('Working…');
    let conflict = false;
    try { await done(await operation()); }
    catch (error) {
      conflict = error?.status === 409;
      report(conflict ? 'The connection was changed elsewhere; it is shown again as now saved. Make your change again.'
        : 'Not saved: ' + (error?.message || 'the shop request failed.'), true);
    } finally { busy = false; locks(); }
    if (conflict) await load();
  };
  const render = data => {
    revision = data.revision;
    const current = data.connection;
    const kind = node('select', 'ac-input'); kind.style.width = WIDTH;
    for (const [value, label] of [['shopify', 'Shopify'], ['woocommerce', 'WooCommerce']]) {
      const option = node('option', '', label); option.value = value; kind.append(option);
    }
    kind.value = current?.kind || 'shopify';
    const how = node('ol', 'ac-hint');
    how.style.margin = '4px 0'; how.style.paddingLeft = '20px';
    const address = input('Shop address', current?.address || '', 'url');
    const addressHint = node('p', 'ac-hint');
    const clientId = input('Shopify client ID', '');
    const secret = input('Shopify client secret', '', 'password'); secret.autocomplete = 'new-password';
    const keys = node('div');
    const idField = field('Client ID', clientId);
    const keyHint = node('p', 'ac-hint');
    const secretField = field('Client secret', secret, keyHint);
    keys.append(idField, secretField);
    const codes = input('Codes the agent may offer', (current?.offered_codes || []).join(', '));
    const enabled = node('input'); enabled.type = 'checkbox'; enabled.checked = current ? current.enabled : true;
    const on = node('label', 'v3-shop-on');
    on.style.display = 'flex'; on.style.alignItems = 'center'; on.style.gap = '8px'; on.style.padding = '10px 2px';
    on.append(enabled, node('span', '', 'Connection on'));
    const showSteps = () => {
      const shopify = kind.value === 'shopify';
      how.replaceChildren(...steps[kind.value].map(text => node('li', '', text)));
      // Shopify needs its app's keys; WooCommerce takes an optional read-only key for orders.
      idField.querySelector('label').textContent = shopify ? 'Client ID' : 'REST API consumer key (optional, read only)';
      secretField.querySelector('label').textContent = shopify ? 'Client secret' : 'REST API consumer secret (optional)';
      clientId.setAttribute('aria-label', shopify ? 'Shopify client ID' : 'WooCommerce consumer key');
      secret.setAttribute('aria-label', shopify ? 'Shopify client secret' : 'WooCommerce consumer secret');
      // A key belongs to the software and address it was made for.
      const stored = current?.has_secret && current.kind === kind.value;
      keyHint.textContent = shopify
        ? (stored ? 'A secret is stored and is never shown again. Leave both fields empty to keep it; a new address needs it again.'
          : 'Both are needed. Stored privately; the secret is never shown again.')
        : (stored ? 'A key is stored and is never shown again. Leave both fields empty to keep it; with a new address the stored key is removed, and order status questions stop working until a new one is typed.'
          : 'Both or neither. Only order status questions use them; selling needs no key. Stored privately and never shown again.');
      address.placeholder = shopify ? 'https://your-shop.myshopify.com' : 'https://your-shop.example.com';
      addressHint.textContent = shopify
        ? 'Your shop\'s own Shopify address, ending in .myshopify.com (not your own domain), so the secret only goes to Shopify.'
        : 'The address of your WordPress site with WooCommerce.';
    };
    // Switching the software empties both key fields, so a key typed for one is never sent
    // and stored for the other.
    kind.onchange = () => { clientId.value = ''; secret.value = ''; showSteps(); };
    showSteps();
    const save = button('Save connection', 'ac-btn-primary');
    save.onclick = () => {
      const payload = { expected_revision: revision, connection: {
        kind: kind.value, address: address.value.trim(), enabled: enabled.checked,
        offered_codes: codes.value.split(',').map(code => code.trim()).filter(Boolean) } };
      if (clientId.value || secret.value) {
        payload.client_id = clientId.value.trim(); payload.client_secret = secret.value.trim();
      }
      secret.value = '';
      act(() => request(base, 'PUT', payload), next => { render(next); report('Shop connection saved. Test it next.'); });
    };
    const test = button('Test connection');
    test.onclick = () => act(() => request(base + '/test', 'POST', {}),
      next => report(next.message || (next.ok ? 'The shop answered.' : 'The shop did not answer.'), next.ok !== true));
    const remove = button('Remove connection', 'btn-danger');
    remove.onclick = async () => {
      if (!await confirmDialog({ title: 'Remove this agent\'s shop connection?', text: 'Its stored secret is removed too. The agent can no longer show products or payment links.', approveLabel: 'Remove', danger: true })) return;
      act(() => request(base, 'DELETE', { expected_revision: revision }), next => { render(next); report('Shop connection removed.'); });
    };
    const actions = node('div', 'v3-shop-actions');
    actions.style.display = 'flex'; actions.style.flexWrap = 'wrap'; actions.style.gap = '8px'; actions.style.paddingTop = '6px';
    actions.append(save, ...(current ? [test, remove] : []));
    body.replaceChildren(
      field('Shop software', kind, how),
      field('Shop address', address, addressHint),
      keys,
      field('Codes the agent may offer', codes, node('p', 'ac-hint', 'Comma-separated; leave empty for none. Anyone chatting with the agent can be told these codes. The agent never sets a price or discount; other codes the customer types on the shop\'s own payment page.')),
      on, actions, result);
    locks();
  };
  const load = async () => {
    try {
      const data = await request(base);
      loading.remove(); render(data);
      intro.after(node('p', 'ac-hint', editable
        ? 'One connection for the whole agent: it is the same at every level.'
        : 'Only the agent\'s owner or an operator can change the shop connection.'));
    } catch { loading.textContent = 'Only the agent\'s owner or an operator can see the shop connection.'; }
  };
  queueMicrotask(load);
  return panel;
}
