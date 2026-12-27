// The one Search field: a magnifier, the text, and a clear button that shows while there is text.
//
//   const search = createSearchField({ label: 'Search agents', placeholder: 'Search by name', onInput });
//   page.append(search.element);
//
// onInput(text) runs on every change, also when the field is cleared; the caller waits before
// asking a server. Escape clears a field that holds text and is then left to the panel around it.
// Its look is search-field.css. A page that filters its own rows uses page-search, built on this.

import { icon } from '../icon/icon.js';

export function createSearchField({ label = 'Search', placeholder = 'Search', value = '', className = '', attributes = {}, onInput = () => {} } = {}) {
  const element = document.createElement('div');
  element.className = `search-field ${className}`.trim();
  element.setAttribute('role', 'search');
  const glyph = document.createElement('span');
  glyph.className = 'search-field-icon';
  glyph.setAttribute('aria-hidden', 'true');
  glyph.innerHTML = icon('search', 16);
  const input = document.createElement('input');
  input.className = 'search-field-input';
  input.type = 'search';
  input.placeholder = placeholder;
  input.setAttribute('aria-label', label);
  input.autocomplete = 'off';
  input.spellcheck = false;
  for (const [name, text] of Object.entries(attributes)) input.setAttribute(name, text);
  const reset = document.createElement('button');
  reset.type = 'button';
  reset.className = 'search-field-clear';
  reset.setAttribute('aria-label', 'Clear search');
  reset.innerHTML = icon('close', 14);
  element.append(glyph, input, reset);

  const sync = () => { reset.hidden = !input.value; };
  const setValue = (text) => { input.value = text ?? ''; sync(); };
  const clear = () => { setValue(''); onInput(''); };
  input.addEventListener('input', () => { sync(); onInput(input.value); });
  input.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || !input.value) return;
    event.preventDefault();
    event.stopPropagation();
    clear();
  });
  reset.addEventListener('click', () => { clear(); input.focus(); });
  setValue(value);
  return { element, input, value: () => input.value, setValue, clear };
}
