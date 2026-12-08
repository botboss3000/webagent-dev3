// A page-wide search box: it filters the containers a page marks as searchable and keeps a group
// row visible while that group or one of its containers matches.
//
// Markup contract:
//   [data-search-item]             a container to show or hide (row, card, panel)
//   [data-search-in="<group id>"]  the group that container belongs to, when the page has groups
//   [data-search-group="<id>"]     the group's own row or heading
//   data-search="<text>"           optional haystack; the element's textContent is used otherwise
// The hidden state is the data-search-hidden attribute, so a page keeps its own display rules and
// the stylesheet hides a filtered container with !important.

const normalize = (value) => String(value ?? '').trim().toLowerCase();

// The text a container is searched by: its data-search value, or its visible text.
function searchTextOf(element) {
  const explicit = element.dataset.search;
  return normalize(explicit === undefined ? element.textContent : explicit);
}

// Creates the control without placing it; the page appends `element` where it belongs.
export function createPageSearch({ label = 'Search this page', placeholder = 'Search', value = '', root } = {}) {
  const element = document.createElement('div');
  element.className = 'page-search';
  element.setAttribute('role', 'search');

  const icon = document.createElement('span');
  icon.className = 'page-search-icon';
  icon.setAttribute('aria-hidden', 'true');
  icon.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7"/><line x1="16.5" y1="16.5" x2="21" y2="21"/></svg>';

  const input = document.createElement('input');
  input.className = 'page-search-input';
  input.type = 'search';
  input.placeholder = placeholder;
  input.setAttribute('aria-label', label);
  input.autocomplete = 'off';
  input.spellcheck = false;
  input.value = value;

  const reset = document.createElement('button');
  reset.type = 'button';
  reset.className = 'page-search-clear';
  reset.setAttribute('aria-label', 'Clear search');
  reset.textContent = '×';

  element.append(icon, input, reset);

  const scope = () => root || document;

  // Shows the clear button only while there is a query, then hides every container that does not match.
  const apply = () => {
    const query = normalize(input.value);
    reset.hidden = !query;
    const items = [...scope().querySelectorAll('[data-search-item]')];
    const groups = [...scope().querySelectorAll('[data-search-group]')];
    const matches = new Set();
    const groupMatches = new Map();

    for (const item of items) {
      const hit = !query || searchTextOf(item).includes(query);
      item.toggleAttribute('data-search-hidden', !hit);
      if (hit) matches.add(item);
    }

    for (const group of groups) {
      const id = group.dataset.searchGroup;
      const own = !query || searchTextOf(group).includes(query);
      groupMatches.set(id, own);
      group.toggleAttribute('data-search-hidden',
        !own && !items.some((item) => item.dataset.searchIn === id && matches.has(item)));
    }

    if (!query) return;
    // A group whose own text matches keeps all of its containers, even the ones that do not match.
    for (const item of items) {
      const id = item.dataset.searchIn;
      if (id && groupMatches.get(id)) item.removeAttribute('data-search-hidden');
    }
  };

  const onInput = () => apply();
  const onClear = () => {
    input.value = '';
    apply();
    input.focus();
  };
  input.addEventListener('input', onInput);
  reset.addEventListener('click', onClear);

  // Removes the listeners and restores every container this field hid.
  const destroy = () => {
    input.removeEventListener('input', onInput);
    reset.removeEventListener('click', onClear);
    for (const hidden of scope().querySelectorAll('[data-search-hidden]')) {
      hidden.removeAttribute('data-search-hidden');
    }
  };

  apply();

  return {
    element,
    input,
    value: () => input.value,
    setValue: (next) => {
      input.value = next ?? '';
      apply();
    },
    clear: () => {
      input.value = '';
      apply();
    },
    apply,
    destroy,
  };
}
