import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
globalThis.window = { marked: require('../../../ui/vendor/marked.min.js') };
const { parseMarkdown } = await import('./rich.js');

const tex = (html) => [...html.matchAll(/data-tex="([^"]*)"/g)].map((m) => m[1]);

test('inline and display maths become placeholders that keep their source text', () => {
  const html = parseMarkdown('Area $\\pi r^2$ and \\(e^x\\).\n\n$$\n\\int_0^1 x\\,dx\n$$\n\n\\[a+b\\]');
  assert.deepEqual(tex(html), ['\\pi r^2', 'e^x', '\\int_0^1 x\\,dx', 'a+b']);
  assert.match(html, /<div class="md-math md-math-block"[^>]*data-display="true">\$\$\\int_0\^1/);
  assert.match(html, /<span class="md-math" data-tex="\\pi r\^2">\$\\pi r\^2\$<\/span>/);
});

test('prices and code stay text', () => {
  assert.deepEqual(tex(parseMarkdown('It costs $5 and $10, or $5-$10.')), []);
  assert.deepEqual(tex(parseMarkdown('Use `$x$` in code.\n\n```\n$$y$$\n```')), []);
  assert.match(parseMarkdown('Price $5'), /Price \$5/);
});

test('maths source is escaped inside the attribute and the fallback text', () => {
  const html = parseMarkdown('$a<b \\text{"q"}$');
  assert.deepEqual(tex(html), ['a&lt;b \\text{&quot;q&quot;}']);
  assert.doesNotMatch(html, /<b /);
});
