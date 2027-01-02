'use strict';

// A Markdown text editor: a box with the look of the setting rows' fields (a soft fill, small corners, no
// border; a stronger fill while it is in use), a formatting toolbar, and a writing
// area that takes formatting and undo like a rich editor. Plain DOM and CSS,
// no framework or editor library, so any page can mount it.

import { createGrabHandle } from '../grab-handle/grab-handle.js';
import { makeCarousel } from '../carousel/carousel.js';
import { BULLET, normalizeTrigger, continueList, removeMarker, typedInsertion, toDisplayBullets, toStorageBullets } from '../../chat/core/composer-lists.js';

const STYLE_ID = 'rte-styles';
const CSS = `
.rte{position:relative;display:flex;flex-direction:column;min-width:0;width:100%;border:0;border-radius:var(--field-radius, 6px);background:var(--field-bg, var(--bg-tint));transition:background-color .15s ease}
.rte:not([data-readonly]):focus-within{background:var(--field-lit, color-mix(in oklab, var(--fg-1) 10%, var(--bg-tint)))}
.rte-bar{display:flex;align-items:center;gap:2px;padding:4px}
.rte > .carousel-host{min-width:0}
.rte:not([data-bar-open]) .rte-bar,.rte:not([data-bar-open]) > .carousel-host{display:none}
.rte[data-bar-open] .rte-bar{padding-top:8px}
.rte[data-readonly]>.grab-handle{display:none}
.rte-btn{display:inline-flex;align-items:center;justify-content:center;min-width:30px;height:30px;padding:0 6px;border:0;border-radius:7px;background:transparent;color:var(--fg-3);font:inherit;font-size:13px;font-weight:600;line-height:1;cursor:pointer;-webkit-tap-highlight-color:transparent;transition:background-color .15s ease,color .15s ease}
.rte-btn:hover{background:color-mix(in srgb, var(--fg-1) 6%, transparent);color:var(--fg-1)}
.rte-btn:focus-visible{outline:2px solid var(--accent);outline-offset:-2px}
.rte-btn:active{background:color-mix(in srgb, var(--fg-1) 10%, transparent)}
.rte-btn svg{width:15px;height:15px}
.rte-sep{width:1px;height:18px;margin:0 4px;background:var(--border);flex:none}
.rte-doc{min-height:120px;max-height:340px;overflow-y:auto;padding:10px 12px;border:0;background:transparent;-webkit-text-fill-color:currentColor;color:var(--fg-1);font-size:12px;line-height:1.55;white-space:pre-wrap;overflow-wrap:anywhere;outline:none;tab-size:2}
.rte-doc:empty::before{content:attr(data-placeholder);color:var(--fg-3);-webkit-text-fill-color:currentColor;pointer-events:none}
.rte[data-readonly] .rte-bar,.rte[data-readonly] > .carousel-host{display:none}
.rte[data-readonly] .rte-doc{color:var(--fg-2)}
.rte[data-disabled]{opacity:.6}
.rte[data-disabled] .rte-bar{pointer-events:none}
.rte[data-disabled] > .carousel-host .carousel-chevron{pointer-events:none}
.rte-count{align-self:flex-end;padding:0 10px 6px;font-size:11px;color:var(--fg-3)}
`;

const ICONS = {
  bullet: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M9 6h11M9 12h11M9 18h11"/><circle cx="4.5" cy="6" r="1.2" fill="currentColor" stroke="none"/><circle cx="4.5" cy="12" r="1.2" fill="currentColor" stroke="none"/><circle cx="4.5" cy="18" r="1.2" fill="currentColor" stroke="none"/></svg>',
  ordered: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 6h11M10 12h11M10 18h11"/><path d="M3 5.4h1.4v4.2M2.7 9.6h2.2"/><path d="M2.7 13.2h1.7c.5 0 .8.3.8.7 0 1.3-2.5 1.6-2.5 3.4h2.6"/></svg>',
  quote: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 7H5v5h4V9.5C9 8 9.8 7 11 6.5"/><path d="M19 7h-4v5h4V9.5c0-1.5.8-2.5 2-3"/></svg>',
  link: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1"/><path d="M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1"/></svg>',
  undo: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14 4 9l5-5"/><path d="M4 9h11a5 5 0 0 1 0 10h-4"/></svg>',
  redo: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 14 5-5-5-5"/><path d="M20 9H9a5 5 0 0 0 0 10h4"/></svg>',
};

/* Inserts text at the caret, keeping the browser's own undo history. */
function insert(doc, text) {
  doc.focus();
  if (!document.execCommand('insertText', false, text)) {
    const selection = window.getSelection();
    if (!selection || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    range.deleteContents();
    range.insertNode(document.createTextNode(text));
    selection.collapseToEnd();
  }
}

/* The editable area's text with a map back to DOM positions: text nodes keep their characters,
   <br> and block boundaries become "\n", matching how innerText reads the same content. */
const BLOCK_TAGS = new Set(['DIV', 'P', 'LI', 'UL', 'OL', 'BLOCKQUOTE', 'PRE', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6']);

function readDoc(doc) {
  let text = '';
  const texts = new Map();
  const ends = new Map();
  const starts = new Map();
  const segments = [];
  const walk = (parent) => {
    for (const child of parent.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        const start = text.length;
        text += child.data;
        texts.set(child, { start, end: text.length });
        ends.set(child, text.length);
        if (child.data) segments.push({ start, end: text.length, text: child });
      } else if (child.nodeType === Node.ELEMENT_NODE) {
        if (child.nodeName === 'BR') {
          const start = text.length;
          text += '\n';
          ends.set(child, text.length);
          segments.push({ start, end: text.length, br: child });
        } else {
          if (BLOCK_TAGS.has(child.nodeName) && text && !text.endsWith('\n')) {
            const start = text.length;
            text += '\n';
            segments.push({ start, end: text.length, block: child });
          }
          starts.set(child, text.length);
          walk(child);
          ends.set(child, text.length);
        }
      }
    }
  };
  walk(doc);
  return { doc, text, texts, ends, starts, segments };
}

/* The text offset of a DOM point inside the editable area. */
function offsetAtPoint(model, node, offset) {
  if (node.nodeType === Node.TEXT_NODE) {
    const seg = model.texts.get(node);
    if (!seg) return 0;
    return seg.start + Math.max(0, Math.min(offset, seg.end - seg.start));
  }
  if (node.nodeType === Node.ELEMENT_NODE) {
    const prev = offset > 0 ? node.childNodes[offset - 1] : null;
    const end = prev ? model.ends.get(prev) : null;
    if (end != null) return end;
    const start = model.starts.get(node);
    if (start != null) return start;
  }
  return 0;
}

/* The DOM point for a text offset, or null when the offset has no single point. */
function domPoint(model, offset) {
  const at = Math.max(0, Math.min(model.text.length, offset));
  for (const seg of model.segments) {
    if (seg.text) {
      if (at >= seg.start && at <= seg.end) return { node: seg.text, offset: at - seg.start };
      continue;
    }
    if (at < seg.start || at > seg.end) continue;
    if (seg.br) {
      const parent = seg.br.parentNode;
      const index = Array.prototype.indexOf.call(parent.childNodes, seg.br);
      return { node: parent, offset: index + (at === seg.end ? 1 : 0) };
    }
    if (seg.block) {
      if (at === seg.start) {
        const parent = seg.block.parentNode;
        return { node: parent, offset: Array.prototype.indexOf.call(parent.childNodes, seg.block) };
      }
      return { node: seg.block, offset: 0 };
    }
  }
  if (!model.segments.length) return { node: model.doc, offset: 0 };
  return at === 0 ? { node: model.doc, offset: 0 } : { node: model.doc, offset: model.doc.childNodes.length };
}

/* The text and caret offset of a collapsed selection inside the editable area. */
function caretState(doc) {
  const selection = window.getSelection();
  if (!selection || !selection.isCollapsed || !selection.anchorNode || !doc.contains(selection.anchorNode)) return null;
  const model = readDoc(doc);
  return { model, offset: offsetAtPoint(model, selection.anchorNode, selection.anchorOffset) };
}

/* The vertical extent of a collapsed caret, or null when it has no rendered box. A range on an
   element (an empty list item, or a block boundary) has no client rect, so its child or own
   block gives the line instead. */
function caretLine(doc, range, lineHeight) {
  const rect = range.getClientRects()[0];
  if (rect && (rect.width || rect.height || rect.top || rect.bottom)) {
    return { top: rect.top, bottom: rect.height ? rect.bottom : rect.top + lineHeight };
  }
  const node = range.startContainer;
  let element = null;
  if (node.nodeType === Node.ELEMENT_NODE) {
    const child = node.childNodes[range.startOffset] || node.childNodes[range.startOffset - 1] || null;
    if (child) element = child.nodeType === Node.ELEMENT_NODE ? child : child.parentElement;
    if (!element && node !== doc) element = node;
  } else if (node.nodeType === Node.TEXT_NODE) {
    element = node.parentElement;
  }
  if (!element || element === doc) return null;
  const box = element.getBoundingClientRect();
  if (!box || (!box.width && !box.height && box.top === 0 && box.bottom === 0)) return null;
  return { top: box.top, bottom: box.top + lineHeight };
}

/* Scrolls the editable area just enough that the collapsed caret range is visible. */
function revealDocCaret(doc, range) {
  const lineHeight = parseFloat(getComputedStyle(doc).lineHeight) || 16;
  const caret = caretLine(doc, range, lineHeight);
  if (!caret) return;
  const box = doc.getBoundingClientRect();
  const pad = 4;
  if (caret.top < box.top) doc.scrollTop = Math.max(0, doc.scrollTop - (box.top - caret.top + pad));
  else if (caret.bottom > box.bottom) doc.scrollTop += caret.bottom - box.bottom + pad;
}

/* Applies one text edit through the browser's own editing commands, so undo keeps working. */
function applyDocEdit(doc, edit) {
  const model = readDoc(doc);
  const from = domPoint(model, edit.from);
  const to = domPoint(model, edit.to);
  doc.focus({ preventScroll: true });
  const selection = window.getSelection();
  if (!selection) return;
  const range = document.createRange();
  range.setStart(from.node, from.offset);
  range.setEnd(to.node, to.offset);
  selection.removeAllRanges();
  selection.addRange(range);
  let applied = false;
  try {
    applied = edit.text ? document.execCommand('insertText', false, edit.text) : document.execCommand('delete');
  } catch {
    applied = false;
  }
  if (!applied) {
    range.deleteContents();
    if (edit.text) range.insertNode(document.createTextNode(edit.text));
  }
  const caret = domPoint(readDoc(doc), edit.caret);
  const collapsed = document.createRange();
  collapsed.setStart(caret.node, caret.offset);
  collapsed.collapse(true);
  selection.removeAllRanges();
  selection.addRange(collapsed);
  revealDocCaret(doc, collapsed);
}

/* List editing for the contenteditable: Enter and Shift+Enter continue or exit an item,
   Backspace at the content start removes the marker, and a typed trigger becomes the
   centered-dot bullet or "N. ". Paste and IME composition are never reformatted. */
function bindListEditing(doc, { maxLength = 0 } = {}) {
  let composing = false;
  let busy = false;

  const run = (edit) => {
    if (!edit || busy) return false;
    if (maxLength) {
      const current = doc.innerText.replace(/\n$/, '').length;
      if (current - (edit.to - edit.from) + edit.text.length > maxLength) return false;
    }
    busy = true;
    try { applyDocEdit(doc, edit); } finally { busy = false; }
    return true;
  };

  const normalizeAtCaret = () => {
    if (composing || busy) return;
    const state = caretState(doc);
    if (!state) return;
    const edit = normalizeTrigger(state.model.text, state.offset);
    if (edit) run(edit);
  };

  const onKeyDown = (event) => {
    if (event.key !== 'Enter' && event.key !== 'Backspace') return;
    if (event.isComposing || event.keyCode === 229 || event.defaultPrevented) return;
    if (event.key === 'Backspace') {
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      const state = caretState(doc);
      if (!state) return;
      const edit = removeMarker(state.model.text, state.offset, state.offset);
      if (!edit) return;
      event.preventDefault();
      run(edit);
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const state = caretState(doc);
    if (!state) return;
    const edit = continueList(state.model.text, state.offset, state.offset);
    if (!edit) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    run(edit);
  };

  const onBeforeInput = (event) => {
    if (event.isComposing) return;
    const type = event.inputType || '';
    if (type !== 'insertLineBreak' && type !== 'insertParagraph') return;
    const state = caretState(doc);
    if (!state) return;
    const edit = continueList(state.model.text, state.offset, state.offset);
    if (!edit) return;
    event.preventDefault();
    run(edit);
  };

  const onInput = (event) => {
    if (busy || composing || !typedInsertion(event)) return;
    normalizeAtCaret();
  };

  const onCompositionStart = () => { composing = true; };
  const onCompositionEnd = () => {
    composing = false;
    queueMicrotask(normalizeAtCaret);
  };

  doc.addEventListener('keydown', onKeyDown);
  doc.addEventListener('beforeinput', onBeforeInput);
  doc.addEventListener('input', onInput);
  doc.addEventListener('compositionstart', onCompositionStart);
  doc.addEventListener('compositionend', onCompositionEnd);
}

/* Wraps the selected text, or inserts an empty pair with the caret held between. */
function wrap(doc, before, after = before, placeholder = 'text') {
  const picked = window.getSelection()?.toString() || placeholder;
  insert(doc, before + picked + after);
  for (let i = 0; i < after.length; i += 1) {
    window.getSelection()?.modify?.('move', 'backward', 'character');
  }
}

const TOOLS = [
  { id: 'heading', label: 'Heading', text: 'H', run: doc => insert(doc, '## ') },
  { id: 'bold', label: 'Bold', text: 'B', run: doc => wrap(doc, '**') },
  { id: 'italic', label: 'Italic', text: 'I', run: doc => wrap(doc, '*') },
  { id: 'strike', label: 'Strikethrough', text: 'S', run: doc => wrap(doc, '~~') },
  { id: 'code', label: 'Inline code', text: '<>', run: doc => wrap(doc, '`') },
  { sep: true },
  { id: 'bullet', label: 'Bulleted list', html: ICONS.bullet, run: doc => insert(doc, BULLET + ' ') },
  { id: 'ordered', label: 'Numbered list', html: ICONS.ordered, run: doc => insert(doc, '1. ') },
  { id: 'quote', label: 'Quote', html: ICONS.quote, run: doc => insert(doc, '> ') },
  { sep: true },
  { id: 'link', label: 'Add link', html: ICONS.link, run: doc => wrap(doc, '[', '](https://)', 'text') },
  { sep: true },
  { id: 'undo', label: 'Undo', html: ICONS.undo, run: doc => { doc.focus(); document.execCommand('undo'); } },
  { id: 'redo', label: 'Redo', html: ICONS.redo, run: doc => { doc.focus(); document.execCommand('redo'); } },
];

/** Mount a Markdown editor; returns the frame plus read and write helpers.
 *  The toolbar starts hidden; the grab handle on the top edge shows and hides it.
 *  defaultText shows (greyed) while the field is empty: what applies when nothing is written.
 *  maxLength stops typing and pasting past that many characters and shows a counter.
 *  disabled keeps the text visible but not editable (readOnly also hides the toolbar). */
export function createRichTextEditor({ value = '', label = 'Editor', placeholder, defaultText = '',
  maxLength = 0, readOnly = false, disabled = false, minHeight = 120, maxHeight = 340, onChange = null } = {}) {
  if (!document.getElementById(STYLE_ID)) {
    const style = document.createElement('style');
    style.id = STYLE_ID;
    style.textContent = CSS;
    document.head.append(style);
  }
  const frame = document.createElement('div');
  frame.className = 'rte';
  if (readOnly) frame.dataset.readonly = '';
  const bar = document.createElement('div');
  bar.className = 'rte-bar';
  bar.setAttribute('role', 'toolbar');
  bar.setAttribute('aria-label', 'Formatting');
  const doc = document.createElement('div');
  doc.className = 'rte-doc';
  doc.contentEditable = readOnly ? 'false' : 'true';
  doc.spellcheck = true;
  doc.setAttribute('role', 'textbox');
  doc.setAttribute('aria-multiline', 'true');
  doc.setAttribute('aria-label', label);
  doc.dataset.placeholder = placeholder ?? (defaultText || 'Write something\u2026');
  doc.style.minHeight = minHeight + 'px';
  doc.style.maxHeight = maxHeight + 'px';
  doc.textContent = toDisplayBullets(value);
  for (const tool of TOOLS) {
    if (tool.sep) {
      const sep = document.createElement('span');
      sep.className = 'rte-sep';
      sep.setAttribute('aria-hidden', 'true');
      bar.append(sep);
      continue;
    }
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'rte-btn';
    button.dataset.tool = tool.id;
    button.setAttribute('aria-label', tool.label);
    button.title = tool.label;
    if (tool.html) button.innerHTML = tool.html;
    else button.textContent = tool.text;
    // Keep the caret where it is: the press must not move focus off the document.
    button.addEventListener('mousedown', event => event.preventDefault());
    button.addEventListener('click', () => tool.run(doc));
    bar.append(button);
  }
  const handle = createGrabHandle({
    panel: frame,
    edge: 'top',
    label: 'Show or hide formatting',
    onToggle: open => frame.toggleAttribute('data-bar-open', open),
  });
  const count = maxLength ? document.createElement('span') : null;
  const paintCount = () => { if (count) count.textContent = doc.innerText.replace(/\n$/, '').length + ' / ' + maxLength; };
  if (maxLength) {
    count.className = 'rte-count';
    doc.addEventListener('beforeinput', event => {
      if (!event.inputType.startsWith('insert')) return;
      const picked = window.getSelection()?.toString().length || 0;
      const adding = (event.data ?? event.dataTransfer?.getData('text/plain') ?? '').length || 1;
      if (doc.innerText.replace(/\n$/, '').length - picked + adding > maxLength) event.preventDefault();
    });
    doc.addEventListener('input', paintCount);
  }
  bindListEditing(doc, { maxLength });
  if (onChange) doc.addEventListener('input', () => onChange(toStorageBullets(doc.innerText)));
  const setDisabled = off => {
    if (readOnly) return;
    doc.contentEditable = off ? 'false' : 'true';
    if (off) frame.dataset.disabled = ''; else delete frame.dataset.disabled;
    for (const button of frame.querySelectorAll('.rte-btn, .carousel-chevron')) button.disabled = !!off;
  };
  frame.append(handle.element, bar, doc, ...(count ? [count] : []));
  makeCarousel(bar);
  for (const button of frame.querySelectorAll('.carousel-chevron')) button.addEventListener('mousedown', event => event.preventDefault());
  setDisabled(disabled);
  paintCount();
  return {
    element: frame,
    area: doc,
    getValue: () => toStorageBullets(doc.innerText.replace(/\n$/, '')),
    setValue: next => { doc.textContent = toDisplayBullets(next); paintCount(); },
    setDisabled,
    setDefaultText: text => { doc.dataset.placeholder = text || placeholder || 'Write something\u2026'; },
    focus: () => doc.focus(),
  };
}
