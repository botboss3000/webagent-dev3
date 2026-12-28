'use strict';
// What the stacked-bar charts drawn straight on a page share (the model usage chart, the Abilities
// context chart): their height, round scale steps, bar shape, and where the panel over the bars
// stands. Their look is model-analytics.css.

/** The plot's height, in px, at every width. */
export const HEIGHT = 260;
// The least room, in px, the resting panel needs to sit beside the header's buttons.
const PANEL_BESIDE_MIN = 160;

export function formatTokens(value) {
  const n = Number(value || 0);
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(n >= 10_000_000_000 ? 0 : 1).replace(/\.0$/, '')}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n >= 10_000_000 ? 0 : 1).replace(/\.0$/, '')}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n >= 10_000 ? 0 : 1).replace(/\.0$/, '')}K`;
  return String(Math.round(n));
}

/** A step of 1, 2, 2.5 or 5 × 10ⁿ that splits `value` into about `parts` pieces, so the scale
 *  lines land on round numbers. */
export function niceStep(value, parts = 3) {
  if (!(value > 0)) return 1;
  const raw = value / parts;
  const unit = 10 ** Math.floor(Math.log10(raw));
  const fraction = raw / unit;
  const nice = fraction <= 1 ? 1 : fraction <= 2 ? 2 : fraction <= 2.5 ? 2.5 : fraction <= 5 ? 5 : 10;
  return nice * unit;
}

/** Escapes quotes too: callers use it inside attribute values. */
export function esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

/** A bar's segments meet with no gap; only the top of the whole stack is rounded. */
export function barPath(x, y, w, h, r) {
  const rr = Math.max(0, Math.min(r, w / 2, h));
  return `M${x.toFixed(2)} ${(y + h).toFixed(2)}V${(y + rr).toFixed(2)}Q${x.toFixed(2)} ${y.toFixed(2)} ${(x + rr).toFixed(2)} ${y.toFixed(2)}H${(x + w - rr).toFixed(2)}Q${(x + w).toFixed(2)} ${y.toFixed(2)} ${(x + w).toFixed(2)} ${(y + rr).toFixed(2)}V${(y + h).toFixed(2)}Z`;
}

/** The mark behind a pressed or pointed-at bar, `{centre, half}` in plot pixels. */
export function barMark({ centre, half }, top, height) {
  const mark = document.createElement('div');
  mark.className = 'ac-model-analytics-picked'; mark.setAttribute('aria-hidden', 'true');
  mark.style.cssText = `left:${centre - half}px;width:${half * 2}px;top:${top}px;height:${height}px`;
  return mark;
}

/**
 * LEGEND-PANEL: stands `panel` over the `plot` (drawn `W` px wide) at one edge of its `card`. For a
 * bar (`slot`, {centre, half}) it takes the edge with more room beside that bar and never reaches
 * it. At rest it sits higher, level with the header's `controls` where there is room beside them;
 * otherwise over the plot, on the right when `lighterRight` says that half has less in it.
 * `besideRight` lets the raised panel stand at the right too, up against the controls.
 */
export function placePanel(panel, { plot, card, controls, W, slot = null, lighterRight = false, besideRight = false }) {
  // The card's own edges in plot pixels.
  const inset = 4, gap = 6, box = plot.getBoundingClientRect(), scale = box.width > 0 ? W / box.width : 1;
  const edges = card.getBoundingClientRect();
  const from = edges.width > 0 ? (edges.left - box.left) * scale + inset : 0;
  let to = edges.width > 0 ? (edges.right - box.left) * scale - inset : W;
  let onRight, room = to - from, raise = null;
  if (slot) {
    const leftRoom = slot.centre - slot.half - gap - from, rightRoom = to - (slot.centre + slot.half + gap);
    onRight = rightRoom >= leftRoom;
    room = Math.max(leftRoom, rightRoom);
  } else {
    const held = controls.getBoundingClientRect();
    const beside = (held.left - box.left) * scale - 2 * gap - from;
    if (edges.width > 0 && beside >= PANEL_BESIDE_MIN) { room = beside; raise = (held.top - box.top) * scale; }
    onRight = lighterRight && (raise === null || besideRight);
    if (onRight && raise !== null && held.width > 0) to = (held.left - box.left) * scale - gap;
  }
  panel.style.maxWidth = `${Math.max(0, Math.min(260, room))}px`;
  panel.style.left = onRight ? 'auto' : `${from}px`;
  panel.style.right = onRight ? `${W - to}px` : 'auto';
  panel.style.top = raise === null ? '' : `${raise}px`;
  panel.dataset.side = onRight ? 'right' : 'left';
  panel.classList.toggle('is-resting', !slot);
}
