// Row order: a message lands where its sequence number puts it, not at the end, so a message
// that arrives late (a recovered gap, an edited row) keeps its place among its neighbours.

/** The row already drawn for a message id, or null. */
export function rowFor(list, id) {
  if (!id) return null;
  const key = CSS.escape(id);
  return list.querySelector(`[data-message-id="${key}"], [data-public-id="${key}"]`);
}

/** Inserts `row` before the first row with a higher seq; rows without a seq (cards, status lines) never count. */
export function insertRow(list, row) {
  const seq = Number(row.dataset.seq);
  if (!Number.isFinite(seq) || seq <= 0) { list.append(row); return; }
  const before = [...list.children].find((node) => Number(node.dataset.seq) > seq);
  list.insertBefore(row, before || null);
}
