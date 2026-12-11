// Page triggers: only declared fields reach the text, rules fire under their cooldown and
// once-per-visitor limits, a rule's newer suggestion replaces its older one, and each lifetime
// lands in its own storage.
import assert from 'node:assert/strict';
import { createSuggestionStore, fieldValues, fill, merge, placeholders, suggestionsFor, MAX_SUGGESTIONS } from './triggers.js';

const cart = { id: 'cart', event: 'cart_add', template: 'Warranty for {{ name }} ({{sku}})?', lifetime: 'days', days: 2,
  fields: [{ name: 'name', kind: 'text', max_length: 8 }, { name: 'sku', kind: 'text', max_length: 6 }] };
const about = { id: 'about', event: 'about_us', template: 'Ask me about the company', lifetime: 'visit', once_per_visitor: true };
const promo = { id: 'promo', event: 'view_pricing', template: 'Questions about plans?', lifetime: 'page', cooldown_seconds: 60 };

assert.deepEqual(placeholders(cart.template), ['name', 'sku']);
assert.equal(fill('Hi {{ who }}', { who: 'Ana' }), 'Hi Ana');
// Undeclared data is dropped; text is cut and cleaned; a missing placeholder field drops the rule.
assert.deepEqual(fieldValues(cart, { name: 'Microwave oven', sku: '488583123', admin: true }), { name: 'Microwav', sku: '488583' });
assert.equal(fieldValues(cart, { name: 'x' }), null);
assert.deepEqual(fieldValues({ fields: [{ name: 'n', kind: 'number' }], template: '' }, { n: 'NaN' }), {});
// Only the rule's own event, and only valid event names.
assert.equal(suggestionsFor([cart], 'cart_add', { name: 'Kettle', sku: '1' }, {}, 0)[0].text, 'Warranty for Kettle (1)?');
assert.equal(suggestionsFor([cart], 'Cart Add', { name: 'Kettle', sku: '1' }, {}, 0).length, 0);
assert.equal(suggestionsFor([about], 'about_us', {}, { about: 5 }, 10).length, 0, 'once per visitor');
assert.equal(suggestionsFor([promo], 'view_pricing', {}, { promo: 0 }, 30_000).length, 0, 'inside the cooldown');
assert.equal(suggestionsFor([promo], 'view_pricing', {}, { promo: 0 }, 61_000).length, 1, 'after the cooldown');
// Merge: same rule replaced by the newer, expired dropped, capped and newest first.
const merged = merge([{ id: 'a', at: 1, expires: Infinity, text: 'old' }, { id: 'gone', at: 1, expires: 5 }], [{ id: 'a', at: 2, expires: Infinity, text: 'new' }], 10);
assert.deepEqual(merged.map((item) => item.text), ['new']);
const many = Array.from({ length: 12 }, (_, i) => ({ id: 'r' + i, at: i, expires: Infinity }));
assert.equal(merge([], many, 0).length, MAX_SUGGESTIONS);
assert.equal(merge([], many, 0)[0].id, 'r11');

// The store: each lifetime in its own storage, history kept, take removes.
const storage = () => { const map = new Map(); return { getItem: (k) => map.get(k) ?? null, setItem: (k, v) => map.set(k, v), map }; };
const session = storage(), local = storage();
let now = 1_000;
const store = createSuggestionStore('agent', { session, local, clock: () => now });
store.fire([cart, about, promo], 'cart_add', { name: 'Kettle', sku: '1' });
store.fire([cart, about, promo], 'about_us', {});
store.fire([cart, about, promo], 'view_pricing', {});
assert.deepEqual(store.list().map((item) => item.id).sort(), ['about', 'cart', 'promo']);
assert.equal(JSON.parse(local.getItem('webagent.widget.suggestions.kept:agent')).length, 1);
assert.equal(JSON.parse(session.getItem('webagent.widget.suggestions:agent')).length, 1);
assert.equal(store.fire([cart, about, promo], 'about_us', {}).length, 0, 'about fires once');
assert.equal(store.take('cart').text, 'Warranty for Kettle (1)?');
assert.equal(store.list().some((item) => item.id === 'cart'), false);
// A new page of the same visit restores visit and kept suggestions, not page ones.
const reloaded = createSuggestionStore('agent', { session, local, clock: () => now });
assert.deepEqual(reloaded.list().map((item) => item.id).sort(), ['about']);
// Kept suggestions expire after their days.
reloaded.fire([cart], 'cart_add', { name: 'Kettle', sku: '2' });
now += 3 * 86_400_000;
assert.equal(reloaded.list().some((item) => item.id === 'cart'), false);
console.log('triggers ok');
