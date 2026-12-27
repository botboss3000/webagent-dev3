// Sending with retry. Network errors, timeouts, rate limits and 5xx answers are retried with the
// same client_message_id; the server replays its receipt for a repeated id, so a retry never posts twice.
export const transient = (error) => !error.status || error.status === 408 || error.status === 429 || error.status >= 500;

/** Runs `send()`, retrying transient failures up to 4 times with doubling back-off. */
export async function sendWithRetry(send, note = () => {}) {
  for (let attempt = 0; ; attempt++) {
    try { return await send(); } catch (error) {
      if (attempt >= 4 || !transient(error)) throw error;
      note('Connection problem — retrying…');
      await new Promise((resolve) => setTimeout(resolve, 1000 * 2 ** attempt));
    }
  }
}
