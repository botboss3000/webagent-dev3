// The glimmer pill shown in the composer field while a dictation writes into it (dictation.js).
// A textarea cannot style part of its text, so the pill is a click-through layer laid over the
// field: a hidden copy of the field's text, styled like it, measures where the dictated text sits
// (one pill per wrapped line), and the layer follows the field each frame while it shows. Before
// any text arrives the pill is an empty EMPTY_PX-wide placeholder at the insertion point.

import { wearLook } from '../../components/appearance/panel-look.js';

const EMPTY_PX = 16;
// Line pieces this narrow hold only a space wrapped at the end of a line.
const SPACE_PX = 6;
// The field's text metrics the hidden copy needs to wrap the same way.
const COPIED = [
  'fontFamily', 'fontSize', 'fontWeight', 'fontStyle', 'fontVariant', 'fontStretch', 'letterSpacing',
  'wordSpacing', 'lineHeight', 'textTransform', 'textIndent', 'tabSize', 'wordBreak',
  'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft',
];

export function createDictationPill() {
  let field = null;
  let layer = null;
  let inner = null;
  let frame = 0;

  // Where `text` falls in `input` when it sits between `before` and `after`: one rectangle per
  // line it occupies, relative to the field's padding box.
  function measure(input, before, text, after) {
    const style = getComputedStyle(input);
    const copy = document.createElement('div');
    for (const name of COPIED) copy.style[name] = style[name];
    Object.assign(copy.style, {
      position: 'fixed', top: '0', left: '-10000px', visibility: 'hidden', border: '0',
      boxSizing: 'content-box', whiteSpace: 'pre-wrap', overflowWrap: 'break-word',
      width: `${input.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)}px`,
    });
    const mark = document.createElement('span');
    mark.textContent = text || '​';
    copy.append(before, mark, `${after}​`);
    document.body.append(copy);
    const origin = copy.getBoundingClientRect();
    // A space left at a line break measures as its own sliver of a line; it gets no pill.
    const rects = [...mark.getClientRects()]
      .filter((r, i, all) => !text || all.length === 1 || r.width > SPACE_PX)
      .map((r) => ({ x: r.left - origin.left, y: r.top - origin.top, w: text ? r.width : EMPTY_PX, h: r.height }));
    copy.remove();
    return rects;
  }

  // Keeps the layer on the field (the composer glides and the page scrolls) and the pills on the
  // field's own scroll position.
  function follow() {
    frame = 0;
    if (!layer) return;
    if (!field?.isConnected) { hide(); return; }
    const box = field.getBoundingClientRect();
    Object.assign(layer.style, { left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px` });
    inner.style.transform = `translate(${field.clientLeft - field.scrollLeft}px, ${field.clientTop - field.scrollTop}px)`;
    frame = requestAnimationFrame(follow);
  }

  /** Draws the pill around `text`, the dictated part of `input` between `before` and `after`. */
  function show(input, before, text, after) {
    field = input;
    // The field's placeholder would show behind an empty pill, so it is hidden while the pill is.
    input.classList.add('is-dictating');
    if (!layer) {
      layer = document.createElement('div');
      layer.className = 'dictation-pill-layer';
      layer.setAttribute('aria-hidden', 'true');
      inner = document.createElement('div');
      layer.append(inner);
      document.body.append(layer);
    }
    wearLook(layer, input);
    layer.style.color = getComputedStyle(input).color;
    inner.replaceChildren(...measure(input, before, text, after).map((r) => {
      const pill = document.createElement('div');
      pill.className = 'dictation-pill';
      Object.assign(pill.style, { left: `${r.x - 4}px`, top: `${r.y - 1}px`, width: `${r.w + 8}px`, height: `${r.h + 2}px` });
      return pill;
    }));
    if (!frame) follow();
  }

  function hide() {
    field?.classList.remove('is-dictating');
    cancelAnimationFrame(frame);
    frame = 0;
    layer?.remove();
    layer = null;
    inner = null;
    field = null;
  }

  return { show, hide };
}
