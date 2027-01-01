// Read-only development tools (browser_test in the person's own browser, 0.18.0): measure,
// animations, performance and mutations. Runs where probe.js and describe.js run (Chrome: the
// overlay's own script world; Firefox: the content-script world), so page scripts cannot change
// its answers. Same result shapes as the server browser (crates/modules/worker/src/browser/
// scripts.rs), with the person's page kept private: text only through describe.js shownText (never
// field values or what is written), attribute names never values, no addresses, and the
// extension's own bar left out.
(() => {
  if (window.__webagentTest) return;
  const OWN = 'webagent-overlay';
  const own = node => !!node?.closest?.(OWN);
  const round = value => Math.round(value * 10) / 10;
  const MAX_MATCHES = 2000;
  const rendered = node => typeof node.checkVisibility === 'function' ? node.checkVisibility({checkVisibilityCSS: true}) : node.getClientRects().length > 0;
  // Rendered matches of `selector` only, capped: a hidden field or a meta tag is never counted, so a
  // count says nothing the page does not show. A selector the browser refuses is said, not thrown.
  // Selectors that compare what results leave out are refused before (guard.js selectorRefusal).
  function matches(selector) {
    let all;
    try { all = [...document.querySelectorAll(selector)]; } catch { return {refused: `"${String(selector).slice(0, 80)}" is not a CSS selector this browser takes`}; }
    all = all.filter(node => !own(node) && rendered(node));
    return {nodes: all.slice(0, MAX_MATCHES), cut: all.length > MAX_MATCHES, count: all.length};
  }
  // Fields and what is written in them get no label: their text is what the person typed or chose.
  const label = node => {
    const field = 'input,textarea,select,[contenteditable]:not([contenteditable=false]),[role=textbox],[role=searchbox],[role=combobox]';
    if (node.matches(field)) return '';
    // shownText already leaves out fields and textboxes inside; a search box or combobox inside may show
    // what was typed or chosen, so such a container goes by its aria-label or title only.
    if (node.querySelector('[role=searchbox],[role=combobox]')) return (node.getAttribute('aria-label') || node.getAttribute('title') || '').trim().replace(/\s+/g, ' ').slice(0, 60);
    const aria = node.getAttribute('aria-label');
    return (aria || window.__webagentDescribe?.shownText(node) || node.getAttribute('title') || '').trim().replace(/\s+/g, ' ').slice(0, 60);
  };
  const name = node => {
    if (node && node.nodeType !== 1) node = node.parentElement;
    if (!node) return '';
    const classes = typeof node.className === 'string' && node.className.trim() ? '.' + node.className.trim().split(/\s+/).slice(0, 2).join('.') : '';
    return node.tagName.toLowerCase() + (node.id ? '#' + node.id : '') + classes;
  };
  const PROPS = ['display', 'position', 'zIndex', 'fontSize', 'fontWeight', 'lineHeight', 'color', 'backgroundColor', 'borderRadius',
    'borderTopWidth', 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'marginTop', 'marginRight', 'marginBottom', 'marginLeft',
    'overflowX', 'overflowY', 'opacity', 'textOverflow', 'whiteSpace', 'touchAction'];

  function measure(selector, limit, offset, withStyles) {
    const found = matches(selector);
    if (found.refused) return found;
    const vw = innerWidth, vh = innerHeight, root = document.documentElement;
    const rows = found.nodes.map(node => {
      const box = node.getBoundingClientRect();
      return {node, tag: node.tagName.toLowerCase(), id: node.id || null, label: label(node),
        box: {x: round(box.x), y: round(box.y), width: round(box.width), height: round(box.height)},
        in_viewport: box.left >= -0.5 && box.top >= -0.5 && box.right <= vw + 0.5 && box.bottom <= vh + 0.5,
        overflow: {x: Math.max(0, node.scrollWidth - node.clientWidth), y: Math.max(0, node.scrollHeight - node.clientHeight)}};
    });
    const brief = row => ({label: row.label, id: row.id, width: row.box.width, height: row.box.height});
    const small = rows.filter(row => row.box.width < 44 || row.box.height < 44)
      .sort((a, b) => Math.min(a.box.width, a.box.height) - Math.min(b.box.width, b.box.height));
    const clipped = rows.filter(row => row.overflow.x > 0 || row.overflow.y > 0);
    const elements = rows.slice(offset, offset + limit).map(row => {
      const out = {tag: row.tag, id: row.id, label: row.label, box: row.box, in_viewport: row.in_viewport, overflow: row.overflow};
      if (withStyles) {
        const style = getComputedStyle(row.node), picked = {};
        for (const prop of PROPS) picked[prop] = style[prop];
        out.style = picked;
      }
      return out;
    });
    return {checks: {viewport: {width: vw, height: vh}, page_overflow_x: Math.max(0, root.scrollWidth - root.clientWidth),
      matches: found.count, matches_cut: found.cut, rendered: rows.length,
      under_44px: {count: small.length, smallest: small.slice(0, 5).map(brief)},
      outside_viewport: rows.filter(row => !row.in_viewport).length,
      content_overflowing: {count: clipped.length, first: clipped.slice(0, 5).map(brief)}},
    elements, next_offset: offset + limit < rows.length ? offset + limit : null, ...framesNote()};
  }

  function animations(selector, limit) {
    let list;
    if (selector) {
      const found = matches(selector);
      if (found.refused) return found;
      if (!found.nodes.length) return {missing: true, count: 0, animations: []};
      list = [...new Set(found.nodes.flatMap(node => node.getAnimations({subtree: true})))];
    } else list = document.getAnimations();
    list = list.filter(a => !own(a.effect?.target));
    return {missing: false, count: list.length, animations: list.slice(0, limit).map(a => {
      const effect = a.effect, timing = effect?.getTiming ? effect.getTiming() : {}, computed = effect?.getComputedTiming ? effect.getComputedTiming() : {};
      return {type: a.constructor.name, name: a.animationName || a.transitionProperty || '', target: name(effect?.target),
        play_state: a.playState, duration_ms: typeof timing.duration === 'number' ? timing.duration : null, delay_ms: timing.delay || 0,
        easing: timing.easing || '', iterations: timing.iterations === Infinity ? 'infinite' : timing.iterations,
        progress: computed.progress == null ? null : Math.round(computed.progress * 1000) / 1000,
        current_ms: a.currentTime == null ? null : Math.round(a.currentTime)};
    })};
  }

  // Load milestones of the current document in ms from the start of navigation; no address but
  // the path (the page's own, already known to the agent), resources as a count.
  function performanceNow() {
    return new Promise(resolve => {
      const nav = performance.getEntriesByType('navigation')[0];
      const paint = Object.fromEntries(performance.getEntriesByType('paint').map(e => [e.name, e.startTime]));
      const found = {lcp: null, cls: 0, long: 0, longest: 0}, r = v => v == null ? null : Math.round(v);
      const watch = (type, fn) => { try { new PerformanceObserver(list => list.getEntries().forEach(fn)).observe({type, buffered: true}); } catch { /* not in this browser */ } };
      watch('largest-contentful-paint', e => { found.lcp = e.startTime; });
      watch('layout-shift', e => { if (!e.hadRecentInput) found.cls += e.value; });
      watch('longtask', e => { found.long += 1; found.longest = Math.max(found.longest, e.duration); });
      setTimeout(() => resolve({url_path: location.pathname, since_navigation_ms: r(performance.now()),
        time_to_first_byte_ms: r(nav?.responseStart), dom_content_loaded_ms: r(nav?.domContentLoadedEventEnd), load_ms: r(nav?.loadEventEnd || null),
        first_paint_ms: r(paint['first-paint']), first_contentful_paint_ms: r(paint['first-contentful-paint']), largest_contentful_paint_ms: r(found.lcp),
        layout_shift_score: Math.round(found.cls * 1000) / 1000, long_tasks: found.long, longest_task_ms: r(found.longest),
        resources: performance.getEntriesByType('resource').length}), 100);
    });
  }

  // DOM changes for `ms` (watched and read in one call), counts and attribute names only.
  function mutations(selector, ms, limit) {
    let roots = [document.documentElement];
    if (selector) {
      const found = matches(selector);
      if (found.refused) return Promise.resolve(found);
      roots = found.nodes.filter((node, i, all) => !all.some(other => other !== node && other.contains(node)));
      if (!roots.length) return Promise.resolve({missing: true, matches: 0});
    }
    const t0 = performance.now();
    const counts = {records: 0, added_nodes: 0, removed_nodes: 0, attributes: 0, text: 0};
    const attrs = new Map(), els = new Map();
    let truncated = false;
    const take = list => {
      const t = Math.round(performance.now() - t0);
      for (const m of list) {
        if (own(m.target.nodeType === 1 ? m.target : m.target.parentElement)
          || [...m.addedNodes, ...m.removedNodes].some(n => n.nodeName?.toLowerCase() === OWN)) continue;
        counts.records += 1;
        if (m.type === 'childList') { counts.added_nodes += m.addedNodes.length; counts.removed_nodes += m.removedNodes.length; }
        else if (m.type === 'attributes') { counts.attributes += 1; if (attrs.size < 200 || attrs.has(m.attributeName)) attrs.set(m.attributeName, (attrs.get(m.attributeName) || 0) + 1); }
        else counts.text += 1;
        const key = name(m.target);
        let entry = els.get(key);
        if (!entry) { if (els.size >= 500) { truncated = true; continue; } entry = {element: key, count: 0, first_ms: t, last_ms: t}; els.set(key, entry); }
        entry.count += 1; entry.last_ms = t;
      }
    };
    const observer = new MutationObserver(take);
    for (const root of roots) observer.observe(root, {subtree: true, childList: true, attributes: true, characterData: true});
    return new Promise(resolve => setTimeout(() => {
      take(observer.takeRecords());
      observer.disconnect();
      const top = (rows, key) => rows.sort((a, b) => b[key] - a[key]).slice(0, limit);
      resolve({...framesNote(), watched_ms: Math.round(performance.now() - t0), matches: roots.length, ...counts,
        attributes_changed: top([...attrs].map(([attribute, count]) => ({name: attribute, count})), 'count'),
        elements: top([...els.values()], 'count'), distinct_elements: els.size, elements_truncated: truncated});
    }, ms));
  }

  // measure and mutations see the top document only; a page with frames is told so.
  function framesNote() {
    const frames = [...document.querySelectorAll('iframe,frame')].filter(rendered).length;
    return frames ? {frames_not_included: frames} : {};
  }

  // The centre of the first rendered match, for pixels with a selector.
  function center(selector) {
    const found = matches(selector);
    if (found.refused) return found;
    for (const node of found.nodes) {
      const box = node.getBoundingClientRect();
      if (box.width > 0 && box.height > 0) return {x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2)};
    }
    return {missing: true};
  }

  const viewport = () => ({width: innerWidth, height: innerHeight, scale: devicePixelRatio,
    touch: matchMedia('(pointer: coarse)').matches, dark: matchMedia('(prefers-color-scheme: dark)').matches,
    reduced_motion: matchMedia('(prefers-reduced-motion: reduce)').matches});

  Object.defineProperty(window, '__webagentTest', {value: Object.freeze({measure, animations, performance: performanceNow, mutations, center, viewport})});
})();
