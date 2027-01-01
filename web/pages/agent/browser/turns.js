// The worker's turns (worker.js). What the app sends it, such as a read, a press or "are you there?", waits while it is busy.

/**
 * `letIn()` lets what the app sent go first. `oneByOne(fetch)` is that `fetch`, with its answers handed over one at a
 * time and a turn between: an answer runs the page's own code at once, half a second on a heavy page, and many
 * together blocked the worker for the sum.
 */
export function createTurns() {
  const { port1, port2 } = new MessageChannel();
  const waiting = [];
  port1.onmessage = () => waiting.shift()();
  const letIn = () => new Promise((done) => { waiting.push(done); port2.postMessage(0); });
  let handed = Promise.resolve();
  const oneByOne = (fetch) => async (...args) => {
    try { return await fetch(...args); } finally { await (handed = handed.then(letIn)); }
  };
  return { letIn, oneByOne };
}
