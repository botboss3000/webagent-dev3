// Placeholder transcript shown until a session is attached, so surfaces and wrapping can be checked.
export const SAMPLES = [
  { role: 'user', text: 'Can you summarise what we changed in the composer today?' },
  {
    role: 'agent',
    text: 'Three releases landed: the field takes its own row when the composer is active, the bar is sized from its whole grid, and a configured size below 44 px still keeps a full touch target.',
  },
  { role: 'agent', text: 'This bubble is a placeholder, so the surfaces and wrapping can be checked at both widths.' },
  { role: 'user', text: 'Good. Keep going with the messages config.' },
  { role: 'agent', text: 'Will do. Next up is the header, then the scroll behaviour under the composer.' },
  { role: 'user', text: 'How does a long message wrap?' },
  {
    role: 'agent',
    text: 'Like this: a long reply wraps inside the bubble at the column width, keeps the same corner as a one-line bubble, and never pushes the composer down. This one runs on for several lines on purpose so the wrapping and line spacing can be judged on a phone and on a wide desktop column alike.',
  },
  { role: 'user', text: 'ok' },
  { role: 'agent', text: 'Short replies stay pills.' },
  { role: 'user', text: 'What about lists?\n- one\n- two\n- three' },
  { role: 'agent', text: 'Line breaks are kept:\n1. First item\n2. Second item\n3. Third item' },
  { role: 'user', text: 'Scroll test message one.' },
  { role: 'agent', text: 'Scroll test reply one, a little longer than the message it answers.' },
  { role: 'user', text: 'Scroll test message two, with a URL https://dev.webagent.live/web/index.html#/chat that should wrap.' },
  { role: 'agent', text: 'Scroll test reply two.' },
  { role: 'user', text: 'Scroll test message three.' },
  {
    role: 'agent',
    text: 'Scroll test reply three. These last few exist so the transcript is taller than the panel and passes behind the composer and the header when it scrolls.',
  },
  { role: 'user', text: 'Last one before the composer.' },
  { role: 'agent', text: 'This is the newest message, at the bottom of the transcript.' },
];
