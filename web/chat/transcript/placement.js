// Presented panels (choice, form, status, to-do cards) belong to the run that made them: each sits
// after the run's row at or before its stored position (`after_seq`), else the run's last row.
// A run with no drawn row (its user message was itself a panel's answer and it wrote no reply)
// places the panel after the last row of any run at or before `after_seq`. A panel with no place
// yet waits hidden while older rows are still undrawn.

/** Moves every panel card in `list` to its place. `hasEarlier()` tells whether older rows are undrawn. */
export function placeCards(list, hasEarlier = () => false) {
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
    if (!after) { card.hidden = hasEarlier(); continue; }
    card.hidden = false;
    const anchor = chained.get(after) || after;
    if (anchor.nextElementSibling !== card) anchor.after(card);
    chained.set(after, card);
  }
}
