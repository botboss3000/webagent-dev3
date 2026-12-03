const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

// The vendored lucide over a minimal document: elements with attributes, found by attribute.
function page() {
  const all = [];
  const element = (tag) => {
    const attrs = new Map();
    const node = {
      tag, children: [],
      setAttribute: (name, value) => attrs.set(name, String(value)),
      getAttribute: (name) => (attrs.has(name) ? attrs.get(name) : null),
      removeAttribute: (name) => attrs.delete(name),
      hasAttribute: (name) => attrs.has(name),
      get attributes() { return [...attrs].map(([name, value]) => ({ name, value })); },
      appendChild(child) { node.children.push(child); },
      outerHTML: '<' + tag + '>',
      parentNode: { replaceChild(next, old) { next.parentNode = old.parentNode; all[all.indexOf(old)] = next; } },
    };
    return node;
  };
  const document = {
    createElement: element, createElementNS: (_, tag) => element(tag),
    querySelectorAll(selector) {
      if (selector === 'svg.lucide[data-lucide]') return all.filter((n) => n.tag === 'svg' && n.hasAttribute('data-lucide') && /(^| )lucide( |$)/.test(n.getAttribute('class')));
      const name = /^\[([\w-]+)\]$/.exec(selector)?.[1];
      assert.ok(name, 'unexpected selector ' + selector);
      return all.filter((n) => n.hasAttribute(name));
    },
  };
  const placeholder = (icon) => { const i = element('i'); i.setAttribute('data-lucide', icon); all.push(i); };
  const context = { document, console };
  context.window = context.self = context;
  vm.createContext(context);
  for (const file of ['../../vendor/lucide/lucide.min.js', 'lucide-new-only.js']) vm.runInContext(fs.readFileSync(path.join(__dirname, file), 'utf8'), context);
  return { all, placeholder, draw: () => context.lucide.createIcons() };
}

test('a later draw replaces only the new placeholders, not icons already drawn', () => {
  const p = page();
  p.placeholder('bot'); p.placeholder('file-diff');
  p.draw();
  const drawn = [...p.all];
  assert.deepEqual(drawn.map((n) => n.tag), ['svg', 'svg']);
  p.placeholder('chevron-right');
  p.draw();
  assert.equal(p.all[0], drawn[0]);
  assert.equal(p.all[1], drawn[1]);
  assert.equal(p.all[2].tag, 'svg');
  assert.match(p.all[2].getAttribute('class'), /lucide-chevron-right/);
});
