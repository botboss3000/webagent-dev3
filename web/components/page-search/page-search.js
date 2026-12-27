// A page-wide search box: while a query is present it replaces the page's list with the
// containers that match, so the row, card or panel holding the match is itself the result.
//
// Markup contract:
//   [data-search-item]             a container the search can show (row, card, panel)
//   [data-search-in="<group id>"]  the group that container belongs to, when the page has groups
//   [data-search-group="<id>"]     the group's own row or heading; a query matching it shows the
//                                  containers it holds
//   data-search="<text>"           optional haystack; the element's textContent is used otherwise
// A container inside another container belongs to that one's own search, so it is not collected.
// The page hands over the element a query replaces with setList(); its content is hidden while
// the results show, and restored when the query clears.

import { createSearchField } from '../search-field/search-field.js';

const normalize = (value) => String(value ?? '').trim().toLowerCase();

// The text a container is searched by: its data-search value, or its visible text.
function searchTextOf(element) {
  const explicit = element.dataset.search;
  return normalize(explicit === undefined ? element.textContent : explicit);
}

// Creates the control without placing it; the page appends `element` where it belongs.
export function createPageSearch({ label = 'Search this page', placeholder = 'Search', value = '',
  root, list = null, onQuery = null } = {}) {
  const field = createSearchField({ label, placeholder, value, className: 'page-search', onInput: () => apply() });
  const { element, input } = field;

  // The matching containers, shown under the field while the page's own list is hidden.
  const results = document.createElement('div');
  results.className = 'page-search-results';
  results.hidden = true;
  const status = document.createElement('p');
  status.className = 'page-search-status';
  status.setAttribute('role', 'status');
  const matches = document.createElement('div');
  matches.className = 'page-search-matches';
  results.append(status, matches);

  let live = true;
  const scope = () => root || document;
  let target = list;
  // A container shown as a result keeps a comment where it sat, so clearing puts it back.
  const parked = new Map();
  // The page's own order, so results read in the order the page lists them.
  const order = new Map();
  let nextOrder = 0;

  // The containers this field may show; one inside another belongs to that one's own search.
  const collect = () => {
    const items = [...scope().querySelectorAll('[data-search-item]')]
      .filter((item) => !item.parentElement?.closest('[data-search-item]'));
    const groups = [...scope().querySelectorAll('[data-search-group]')]
      .filter((group) => !group.parentElement?.closest('[data-search-item]'));
    for (const item of items) if (!order.has(item)) order.set(item, nextOrder++);
    return { items, groups };
  };

  // Puts the results directly under the field, where the page's list starts.
  const placeResults = () => {
    if (element.parentNode && element.nextSibling !== results) element.after(results);
  };

  // Puts every result back where it was and shows the page's list again.
  const restore = () => {
    for (const [item, placeholder] of parked) {
      placeholder.parentNode?.insertBefore(item, placeholder);
      placeholder.remove();
    }
    parked.clear();
    matches.replaceChildren();
    results.hidden = true;
    target?.removeAttribute('data-search-hidden');
  };

  // Shows the containers that match the query in place of the page's list.
  const apply = () => {
    if (!live) return;
    const query = normalize(input.value);
    onQuery?.(input.value);
    // The results box sits directly under the field, between it and the page's list.
    placeResults();
    if (!query || !target) { restore(); return; }
    const { items, groups } = collect();
    const hit = new Set();
    for (const item of items) if (searchTextOf(item).includes(query)) hit.add(item);
    // A group whose own text matches shows every container it holds.
    for (const group of groups) {
      if (!searchTextOf(group).includes(query)) continue;
      const id = group.dataset.searchGroup;
      for (const item of items) if (item.dataset.searchIn === id) hit.add(item);
    }
    // Result order follows the page, not the order containers were last moved around.
    const matched = [...hit].sort((a, b) => order.get(a) - order.get(b));
    for (const [item, placeholder] of parked) {
      if (hit.has(item)) continue;
      placeholder.parentNode?.insertBefore(item, placeholder);
      placeholder.remove();
      parked.delete(item);
    }
    for (const item of matched) {
      if (parked.has(item)) continue;
      const placeholder = document.createComment('page-search item');
      item.before(placeholder);
      parked.set(item, placeholder);
    }
    matched.forEach((item, index) => {
      if (matches.children[index] === item) return;
      matches.insertBefore(item, matches.children[index] || null);
    });
    target.setAttribute('data-search-hidden', '');
    results.hidden = false;
    status.textContent = matched.length
      ? matched.length + (matched.length === 1 ? ' result' : ' results')
      : 'No results for "' + input.value.trim() + '"';
  };

  // A row or link that opens a page ends the search, so the page it opens is what shows.
  const onResultsClick = (event) => {
    if (!event.target.closest('.spl-row, a')) return;
    field.clear();
  };
  results.addEventListener('click', onResultsClick);

  // Removes the listeners, puts every container back and drops the results.
  const destroy = () => {
    live = false;
    results.removeEventListener('click', onResultsClick);
    restore();
    results.remove();
    order.clear();
  };

  apply();

  return {
    element,
    input,
    value: () => input.value,
    setValue: (next) => {
      field.setValue(next);
      apply();
    },
    clear: field.clear,
    setList: (next) => {
      target?.removeAttribute('data-search-hidden');
      target = next || null;
      apply();
    },
    apply,
    destroy,
  };
}
