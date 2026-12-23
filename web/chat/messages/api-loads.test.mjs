import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
globalThis.window = { marked: require('../../vendor/marked.min.js'), location: { href: 'https://app.test/app' } };
const { loadsAppApi, cssLoadsAppApi, sanitize } = await import('./text.js');

const CONTENT = '/api/v3/sessions/s1/attachments/f1/content';
const DROPPED = [
  '/api/v3/sessions/s/ui-preview/a', 'https://app.test/api/x', '/x/../api/y', '/API/z', '//app.test/api/q', '/apix',
  '/app', '/admin', '/health/ready', 'img.png', '/api/v3/sessions/a/attachments/b',
  '/api/v3/sessions/a/attachments/b/content/../../../../x', '/api/v3/sessions/a/attachments/b/content/%2e%2e/x',
  '/api/v3/sessions/a/attachments/%2e%2e/content', '/web/%2E%2E/api/x', '/web/../app',
  '/api/v3/sessions//attachments/b/content', '/WEB/x.png', '/Api/V3/sessions/a/attachments/b/content', '\\api\\v3\\x', 'https://app.test./app', '/api/%E0%A4%A',
];
const KEPT = [CONTENT, 'https://app.test' + CONTENT, '/web/x.png', '/web/ok.png', 'data:image/png;base64,AA',
  'https://other.test/x.png', 'https://other.test/api/x', '#f', ''];

test('only attachment content and /web/ assets load from the app\'s own origin', () => {
  for (const value of DROPPED) assert.equal(loadsAppApi(value), true, value);
  for (const value of KEPT) assert.equal(loadsAppApi(value), false, value);
});

test('srcset is judged per entry', () => {
  assert.equal(loadsAppApi('/web/a.png 1x, ' + CONTENT + ' 2x', undefined, true), false);
  assert.equal(loadsAppApi('https://other.test/a.png 1x, /web/b.png 2x', undefined, true), false);
  for (const value of DROPPED.filter(Boolean)) {
    if (value.includes(',')) continue;
    assert.equal(loadsAppApi('/web/a.png 1x, ' + value + ' 2x', undefined, true), true, value);
  }
});

// A stand-in DOMPurify that records the options and runs the attribute hook on given attributes.
function purifyStub(attributes) {
  const seen = { options: null, kept: [] };
  let hook = null;
  window.DOMPurify = {
    addHook: (_point, fn) => { hook = fn; },
    removeHook: () => { hook = null; },
    sanitize: (_html, options) => {
      seen.options = options;
      for (const [tag, attrName, attrValue] of attributes) {
        const data = { attrName, attrValue, keepAttr: true };
        hook({ nodeName: tag }, data);
        if (data.keepAttr) seen.kept.push(`${tag}.${attrName}`);
      }
      return '';
    },
  };
  return seen;
}

test('style sheets and SVG image filters are never kept', async () => {

  const seen = purifyStub([]);
  sanitize('<style>@import "/api/x"</style><svg><filter><feImage href="/api/y"/></filter></svg>');
  assert.ok(seen.options.FORBID_TAGS.includes('style'));
  assert.ok(seen.options.FORBID_TAGS.includes('feImage'));
  assert.ok(seen.options.FORBID_ATTR.includes('style'));
});

test('href and xlink:href to /api/ are dropped except on links', async () => {

  const seen = purifyStub([
    ['feImage', 'href', '/api/a'], ['image', 'xlink:href', '/api/b'], ['use', 'href', '/web/ok.svg'],
    ['A', 'href', '/api/c'], ['IMG', 'src', '/api/d'], ['IMG', 'src', '/web/e.png'],
  ]);
  sanitize('');
  assert.deepEqual(seen.kept, ['use.href', 'A.href', 'IMG.src']);
});

test('the mini transcript renders Markdown through the shared sanitiser', async () => {
  const { readFile } = await import('node:fs/promises');
  const source = await readFile(new URL('../elements/mini-transcript/rows.js', import.meta.url), 'utf8');
  assert.match(source, /import \{sanitize\} from '\.\.\/\.\.\/messages\/text\.js'/);
  assert.match(source, /body\.innerHTML=sanitize\(/);
  assert.doesNotMatch(source, /DOMPurify\.sanitize\(/);
});

// Addresses as a browser resolves them, through the hook on every loading attribute.
// Whether the hook keeps one attribute value on one element.
function keptBy(tag, attrName, attrValue) {
  let hook = null, keep = true;
  window.DOMPurify = {
    addHook: (_p, fn) => { hook = fn; }, removeHook: () => { hook = null; },
    sanitize: () => { const d = { attrName, attrValue, keepAttr: true }; hook({ nodeName: tag }, d); keep = d.keepAttr; return ''; },
  };
  sanitize('');
  return keep;
}

const C = String.fromCharCode;
const MUST_DROP = [
  'api/v3/x', './api/v3/x', '../api/v3/x', '/x/../api/v3/x',
  '/API/v3/x', '/Api/v3/x',
  ' /api/v3/x', '/api/v3/x ', '\t/api/v3/x', '\n/api/v3/x\n', '/a\tpi/v3/x', '/ap\ni/v3/x', C(0) + '/api/x', C(1) + '/api/x', C(31) + '/api/x', '/api/x' + C(31),
  '\\api\\v3', '\\/app.test/api/x',
  '/%61pi/v3/x', '/api%2Fv3', '%2Fapi/v3', '/%41PI/v3', '/%E0%A4%A/x',
  'http://app.test:8081/api/x',
  '/api/a 1x, /web/b 2x', '/web/a 1x, /api/b 2x, /web/c 3x', '/web/a 100w, /web/b 200w, /api/c 300w',
  // Trailing-dot hosts: checked 12-23 against dev.webagent.live. -- the edge answers 404, so such a
  // request never reaches the app or carries its sign-in; blocked anyway in case the edge changes.
  '//app.test/api/x', '//APP.TEST/api/x', 'https://app.test./api/x', '//app.test.:8081/api/x',
  '/api\\x', '/api%5Cx', '/API%5cx/y',
  '/a' + C(0xa0) + '/../api/y', '/web/a 1x,/x' + C(0xa0) + '/../api/y 2x',
  'https://app.test/api/x', 'HTTPS://app.test/api/x', 'http://app.test/api/x', 'HTTP://APP.TEST/api/x', 'https://app.test:443/api/x',
];
for (const value of MUST_DROP) {
  for (const [tag, attr] of [['IMG', 'src'], ['IMG', 'srcset'], ['feImage', 'href'], ['image', 'xlink:href']]) {
    // A list is a list only in srcset; as one src it is a single /web/ path (allowed, and harmless).
    if (value.includes(',') && attr !== 'srcset' && value.startsWith('/web/')) continue;
    test(`drops ${tag}.${attr}=${JSON.stringify(value)}`, () => assert.equal(keptBy(tag, attr, value), false));
  }
}
// '/\\api' resolves to //api, another host.
// A backslash anywhere is dropped (CSS escapes), so `/\\api/v3` (host `api` to a URL parser) is no longer kept.
const MUST_KEEP = ['https://app.test.evil/api/x', '/web/a.png', 'https://other.test/api/x', 'data:image/png;base64,AA'];
test('a src with a backslash is dropped', () => assert.equal(keptBy('IMG', 'src', '/\\api/v3'), false));
for (const value of MUST_KEEP) test(`keeps ${JSON.stringify(value)}`, () => assert.equal(keptBy('IMG', 'src', value), true));

test('url(...) in any attribute is dropped when it names the app\'s /api/', () => {
  for (const [attr, value] of [['mask', 'url(/api/a)'], ['filter', 'url("/api/b")'], ['fill', "url('//app.test/api/c') red"],
    ['stroke', 'URL( /API/d )'], ['clip-path', 'url(#x) url(/api/e)'], ['marker-start', 'url(/api%5Cf)'],
    ['marker-mid', 'url(https://app.test./api/g)'], ['marker-end', 'url(/x/../api/h)'], ['cursor', 'url(/api/i), auto']]) {
    assert.equal(keptBy('path', attr, value), false, `${attr}=${value}`);
  }
  for (const [attr, value] of [['fill', 'url(#grad)'], ['filter', 'url(/web/f.svg#x)'], ['mask', 'url(https://other.test/api/x)'], ['fill', 'red']]) {
    assert.equal(keptBy('path', attr, value), true, `${attr}=${value}`);
  }
});

test('url( values are read in linear time and still found', async () => {
  const { cssUrls } = await import('./text.js');
  const start = Date.now();
  cssUrls(`url(${' '.repeat(50000)}`);
  cssUrls(`url("${' '.repeat(50000)}`);
  cssUrls('url('.repeat(50000));
  cssUrls(`url(${' '.repeat(50000)}`.repeat(4));
  assert.ok(Date.now() - start < 500);
  assert.deepEqual(cssUrls(`url( "/api/a" ) url('/b') url(/c)`), ['/api/a', '/b', '/c']);
});

test('poster, srcset, background and url() follow the same allow-list', async () => {
  const seen = purifyStub([
    ['VIDEO', 'poster', '/app'], ['VIDEO', 'poster', CONTENT], ['IMG', 'srcset', '/web/a.png 1x, /app 2x'],
    ['IMG', 'srcset', CONTENT + ' 1x, /web/b.png 2x'], ['TABLE', 'background', '/api/v3/sessions/a/attachments/b'],
    ['TABLE', 'background', 'https://other.test/t.png'], ['rect', 'filter', 'url(/api/v3/sessions/a/attachments/b/content/%2e%2e/x)'],
    ['rect', 'filter', 'url(#f)'], ['rect', 'fill', 'url("/web/p.svg#g")'], ['rect', 'fill', "url('/admin')"],
    ['IMG', 'src', 'data:image/png;base64,AA'],
  ]);
  sanitize('');
  assert.deepEqual(seen.kept, ['VIDEO.poster', 'IMG.srcset', 'TABLE.background', 'rect.filter', 'rect.fill', 'IMG.src']);
});

test('url() values with CSS escapes are dropped; plain other-host and fragment url() values stay', () => {
  // CSS reads `\\61` as `a`: `url(/\\61pp#m)` is /app#m there, though a URL parser sees host 61pp.
  for (const value of ['url(/\\61pp#m)', 'url("/\\61pp")', 'url(\\2f app)', 'url(/web/x\\.png)', 'url(/app)', '\\75rl(/app#m)', 'u\\72l(/app)'])
    assert.equal(cssLoadsAppApi(value, 'https://app.test/app'), true, value);
  for (const value of ['url(#f)', 'url(https://other.test/x.png)', 'url(/web/x.png)', 'red', ''])
    assert.equal(cssLoadsAppApi(value, 'https://app.test/app'), false, value);
});

test('the backslash rule spares TeX in data-tex and a link\'s href, and still drops CSS-escaped url()', () => {
  assert.equal(keptBy('SPAN', 'data-tex', '\\frac{1}{2}'), true);
  assert.equal(keptBy('DIV', 'data-tex', '\\pi r^2'), true);
  assert.equal(keptBy('A', 'href', 'https://other.test/a\\b'), true);
  assert.equal(keptBy('rect', 'fill', 'url(/\\61pp#m)'), false);
  assert.equal(keptBy('IMG', 'src', '/\\api/v3/x'), false);
});
