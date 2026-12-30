/**
 * Purpose: List editing for the app's plain-text Markdown fields: trigger normalization,
 * Enter continuation and exit, Backspace marker removal, and the display/storage bullet pair
 * (editors show a centered dot, stored Markdown keeps "- "). Pure over a text value and caret
 * offsets, so the policy is testable without a browser.
 */

/** The bullet the editors show and continue (U+2022 BULLET). */
export const BULLET = '\u2022';
/** The bullet stored in Markdown and sent to the agent. */
export const MARKDOWN_BULLET = '-';

/** True when a DOM input event is a trusted text insertion that may complete a list trigger. */
export function typedInsertion(event) {
  return Boolean(event && event.isTrusted && event.inputType === 'insertText' && (!event.data || event.data.endsWith(' ')));
}

const BULLET_MARKERS = new Set(['-', '*', '+', BULLET]);
const THEMATIC_BREAK = /^[ \t]*([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const FENCE_OPEN = /^[ \t]*(`{3,}|~{3,})(.*)$/;
const FENCE_CLOSE = /^[ \t]*(`+|~+)[ \t]*$/;

/* The fence a line opens, or null: three or more backticks or tildes, and a backtick opener's
   info string may not hold a backtick (so a one-line ```code``` run is not a fence). */
function fenceOpener(line) {
  const match = FENCE_OPEN.exec(line);
  if (!match) return null;
  if (match[1][0] === '`' && match[2].includes('`')) return null;
  return { char: match[1][0], length: match[1].length };
}

/* True when the line closes the fence: the same character, at least as long as the opener, and
   nothing but spaces or tabs after it. */
function fenceCloser(line, fence) {
  const match = FENCE_CLOSE.exec(line);
  return Boolean(match && match[1][0] === fence.char && match[1].length >= fence.length);
}

/* For each line, whether it belongs to a fenced code block: the fence's opening and closing lines
   and everything between them. */
function scanFences(lines) {
  const inside = [];
  let fence = null;
  for (const line of lines) {
    if (fence) {
      inside.push(true);
      if (fenceCloser(line, fence)) fence = null;
    } else {
      fence = fenceOpener(line);
      inside.push(fence !== null);
    }
  }
  return inside;
}

/* True when the line ending at `end` in `value` sits inside a fenced code block. */
function inFenceAt(value, end) {
  const inside = scanFences(value.slice(0, end).split('\n'));
  return inside[inside.length - 1] === true;
}

function lineStartOf(value, index) {
  return value.lastIndexOf('\n', index - 1) + 1;
}

function lineEndOf(value, index) {
  const at = value.indexOf('\n', index);
  return at < 0 ? value.length : at;
}

/**
 * Parses one line as a Markdown list item. Returns the item's indentation, marker, content
 * start and content, or null when the line is not a list item.
 */
export function parseListItem(line) {
  if (THEMATIC_BREAK.test(line)) return null;
  const indent = /^[ \t]*/.exec(line)[0];
  const rest = line.slice(indent.length);
  const bullet = /^([-*+\u2022])([ \t]+)/.exec(rest);
  if (bullet) {
    return {
      kind: 'bullet',
      indent,
      marker: bullet[1],
      contentStart: indent.length + bullet[0].length,
      content: rest.slice(bullet[0].length),
    };
  }
  const ordered = /^(\d{1,9})([.)])([ \t]+)/.exec(rest);
  if (ordered) {
    return {
      kind: 'ordered',
      indent,
      marker: ordered[2],
      delimiter: ordered[2],
      number: Number(ordered[1]),
      contentStart: indent.length + ordered[0].length,
      content: rest.slice(ordered[0].length),
    };
  }
  return null;
}

/**
 * The edit that turns a freshly typed trigger at the start of a line into the canonical marker:
 * any bullet becomes "• " and an ordered marker becomes "N. ". Returns null when there is
 * nothing to change (or the text before the caret is not a trigger).
 */
export function normalizeTrigger(value, caret = value.length) {
  if (!Number.isInteger(caret) || caret < 0 || caret > value.length) return null;
  const start = lineStartOf(value, caret);
  const line = value.slice(start, caret);
  const bullet = /^([ \t]*)([-*+\u2022]) $/.exec(line);
  const ordered = bullet ? null : /^([ \t]*)(\d{1,9})([.)]) $/.exec(line);
  if (!bullet && !ordered) return null;
  if (bullet && bullet[2] === BULLET) return null;
  if (ordered && ordered[3] === '.') return null;
  if (inFenceAt(value, lineEndOf(value, caret))) return null;
  if (bullet) return { from: start + bullet[1].length, to: caret, text: `${BULLET} `, caret };
  return { from: start + ordered[1].length, to: caret, text: `${ordered[2]}. `, caret };
}

/**
 * The edit for Enter at a collapsed caret on a list item: a non-empty item gets a newline and
 * the next marker (the same bullet, or the next number with the same delimiter); an empty item
 * loses its marker and stays an empty plain line. Null outside a list item, before the item's
 * content, or with a selection.
 */
export function continueList(value, selStart = value.length, selEnd = selStart) {
  if (selStart !== selEnd || selStart < 0 || selStart > value.length) return null;
  const lineStart = lineStartOf(value, selStart);
  const lineEnd = lineEndOf(value, selStart);
  if (inFenceAt(value, lineEnd)) return null;
  const line = value.slice(lineStart, lineEnd);
  const item = parseListItem(line);
  if (!item) return null;
  if (selStart - lineStart < item.contentStart) return null;
  if (line.slice(item.contentStart).trim() === '') {
    return { from: lineStart, to: lineEnd, text: '', caret: lineStart };
  }
  const next = item.kind === 'bullet' ? `${item.marker} ` : `${item.number + 1}${item.marker} `;
  const insert = `\n${item.indent}${next}`;
  return { from: selStart, to: selStart, text: insert, caret: selStart + insert.length };
}

/** True when Enter on this selection would continue or exit a list item. */
export function enterContinuesList(value, selStart = value.length, selEnd = selStart) {
  return continueList(value, selStart, selEnd) !== null;
}

/**
 * The edit for Backspace with the caret right after a list item's marker and spaces: the
 * marker is removed and the line keeps its indentation and text.
 */
export function removeMarker(value, selStart = value.length, selEnd = selStart) {
  if (selStart !== selEnd || selStart < 0 || selStart > value.length) return null;
  const lineStart = lineStartOf(value, selStart);
  const lineEnd = lineEndOf(value, selStart);
  if (inFenceAt(value, lineEnd)) return null;
  const item = parseListItem(value.slice(lineStart, lineEnd));
  if (!item) return null;
  if (selStart - lineStart !== item.contentStart) return null;
  const from = lineStart + item.indent.length;
  return { from, to: lineStart + item.contentStart, text: '', caret: from };
}

/* Replaces the marker character of each bullet line outside fenced code blocks. */
function mapBulletLines(text, replacement) {
  const lines = String(text).split('\n');
  const inside = scanFences(lines);
  return lines.map((line, index) => {
    if (inside[index] || THEMATIC_BREAK.test(line)) return line;
    return line.replace(/^([ \t]*)([-*+\u2022])([ \t]+)/, (whole, indent, bullet, space) => (
      BULLET_MARKERS.has(bullet) ? `${indent}${replacement}${space}` : whole
    ));
  }).join('\n');
}

/** Stored Markdown shown in an editor: bullet lines display the centered dot. Code fences stay as written. */
export function toDisplayBullets(text) {
  return mapBulletLines(text, BULLET);
}

/** Editor text saved as Markdown: bullet lines store "- ". Code fences stay as written. */
export function toStorageBullets(text) {
  return mapBulletLines(text, MARKDOWN_BULLET);
}
