// Presented panels (choice, form, status, to-do cards) belong to the run that made them: each sits
// after the run's row at or before its stored position (`after_seq`), else the run's last row.
// A run with no drawn row (its user message was itself a panel's answer and it wrote no reply)
// places the panel after the last row of any run at or before `after_seq`. A panel with no place
// yet stays hidden, so it never shows out of sequence, until a row after `after_seq` is drawn;
// it then sits just before that row. An answered form keeps a short note in its place; its
// completed copy stands in for the answer message (left out of the transcript), so the copy sits
// just before the first row of the answer's run, and stays hidden until that row is drawn.

// Whether the field with focus sits inside this card (false where there is no document).
const holdsFocus = (card) => {
  const focused = globalThis.document?.activeElement;
  return Boolean(focused && focused !== card && typeof card.contains === 'function' && card.contains(focused));
};

// Whether the card already follows `anchor` with only non-message nodes (activity groups) between:
// such a card is in place, and moving it again would jump the view and drop focus.
const placedAfter = (anchor, card) => {
  for (let node = anchor.nextElementSibling; node; node = node.nextElementSibling) {
    if (node === card) return true;
    if (node.dataset?.publicId || node.dataset?.seq || node.dataset?.componentId || node.dataset?.componentCopy) return false;
  }
  return false;
};

/** Moves every panel card in `list` to its place. `hasEarlier()` tells whether older rows are undrawn. */
export function placeCards(list, hasEarlier = () => false) {
  for (const copy of [...list.children].filter((node) => node.dataset.componentCopy)) {
    const run = copy.dataset.componentAnswerRun;
    const answerRow = [...list.children].find((node) => (node.dataset.runId === run || node.dataset.turnId === run) && !node.dataset.componentId && !node.dataset.componentCopy);
    copy.hidden = !answerRow;
    if (answerRow && answerRow.previousElementSibling !== copy) answerRow.before(copy);
  }
  const chained = new Map();
  const cards = [...list.children].filter((node) => node.dataset.componentRun)
    .sort((a, b) => Number(a.dataset.componentCreated || 0) - Number(b.dataset.componentCreated || 0));
  for (const card of cards) {
    const run = card.dataset.componentRun;
    const rows = [...list.children].filter((node) => (node.dataset.runId === run || node.dataset.turnId === run) && !node.dataset.componentId);
    const afterSeq = Number(card.dataset.componentAfter);
    let after;
    if (afterSeq > 0) for (const row of rows) if (Number(row.dataset.seq) <= afterSeq) after = row;
    after ||= rows.at(-1);
    if (!after && afterSeq > 0) {
      for (const node of list.children) if (!node.dataset.componentId && Number(node.dataset.seq) <= afterSeq) after = node;
    }
    if (!after) {
      const next = afterSeq > 0 && !hasEarlier()
        && [...list.children].find((node) => !node.dataset.componentId && Number(node.dataset.seq) > afterSeq);
      card.hidden = !next;
      if (next && next.previousElementSibling !== card && !holdsFocus(card)) next.before(card);
      continue;
    }
    card.hidden = false;
    const anchor = chained.get(after) || after;
    // Moving a node drops the focus inside it, so a card someone is typing in stays where it is.
    if (!placedAfter(anchor, card) && !holdsFocus(card)) anchor.after(card);
    chained.set(after, card);
  }
}
