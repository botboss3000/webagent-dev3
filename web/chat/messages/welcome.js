// The agent's welcome and starter questions in an empty chat (agent_config `welcome`, docs/web-chat-config.md
// "Welcome and starter questions"). Display only: never a message row, never saved, never sent to the model.
// The owner's text is untrusted: drawn with textContent, no Markdown, no HTML, links not made clickable.
// A starter tap types the question into the message box and presses Send, so it takes exactly the path a
// typed message takes (guest creation, rate limits). CSS hides the card once the transcript has a row.

/** Draws `welcome` ({text, starters} or null) at the top of transcript `host`, replacing any earlier one.
 *  `chips: false` leaves the starters to the caller (the website chat puts them in its suggestion row). */
export function mountWelcome(host, welcome, surface, { chips = true } = {}) {
  host.querySelector(':scope > .chat-welcome')?.remove();
  const text = typeof welcome?.text === 'string' ? welcome.text.trim() : '';
  const starters = chips ? starterList(welcome) : [];
  if (!text && !starters.length) return null;
  const card = document.createElement('section');
  card.className = 'chat-welcome';
  card.setAttribute('aria-label', 'Welcome');
  if (text) {
    const body = document.createElement('p');
    body.className = 'chat-welcome-text';
    body.textContent = text;
    card.append(body);
    // Long welcomes stay at four lines on a phone until the reader asks for more.
    requestAnimationFrame(() => {
      if (body.scrollHeight <= body.clientHeight + 1) return;
      const more = document.createElement('button');
      more.type = 'button';
      more.className = 'chat-welcome-more';
      more.textContent = 'More';
      more.addEventListener('click', () => { body.classList.add('chat-welcome-open'); more.remove(); });
      body.after(more);
    });
  }
  if (starters.length) {
    const row = document.createElement('div');
    row.className = 'chat-welcome-starters';
    for (const question of starters) {
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'chat-welcome-starter';
      chip.textContent = question;
      chip.addEventListener('click', () => sendStarter(surface, question));
      row.append(chip);
    }
    card.append(row);
  }
  host.prepend(card);
  return card;
}

/** The starter questions of `welcome`, trimmed, at most four. */
export function starterList(welcome) {
  return (Array.isArray(welcome?.starters) ? welcome.starters : [])
    .filter((item) => typeof item === 'string' && item.trim())
    .map((item) => item.trim())
    .slice(0, 4);
}

/** Types `question` into the composer and presses its Send button. */
export function sendStarter(surface, question) {
  const field = surface.querySelector('.composer-input');
  const send = surface.querySelector('.composer-btn-send');
  if (!field || !send) return;
  field.value = question;
  field.dispatchEvent(new Event('input', { bubbles: true }));
  send.click();
}
