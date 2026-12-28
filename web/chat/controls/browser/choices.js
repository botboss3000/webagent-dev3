// The Browser row's text: what it shows and offers, kept apart from the panel so it can be tested
// without a page.

const NAMES = { server: 'Server browser', own: 'Own browser', unknown: 'Not chosen yet' };

/** The row's value: the browser in use, and who chose it. */
export function summary(browser) {
  const name = NAMES[browser?.browser] || NAMES.unknown;
  return browser?.chosen_by === 'agent' ? name + ' (agent)' : name;
}

/** What to show after choosing Own, from GET /browser/devices: nothing when a linked browser is
 * online, else what to do. The choice stays Own either way; the server browser is never used instead. */
export function ownReadiness(devices) {
  if (!devices?.length) return {state: 'not_linked', text: 'Your browser is not linked yet. Install the browser extension in Chrome or Firefox and link it; until then the agent cannot use a browser in this chat.'};
  if (!devices.some((d) => d.online)) return {state: 'offline', text: 'Your linked browser is not open. Open the browser where you installed the extension; until then the agent cannot use a browser in this chat.'};
  return null;
}

/** The choices: either browser, and handing the choice back to the agent. */
export function choices(browser) {
  const agentNote = browser?.chosen_by === 'agent' && browser.reason
    ? 'The agent chose this: ' + browser.reason
    : 'The agent picks one when it needs a browser and says why.';
  return [
    { id: 'server', name: NAMES.server, note: "The app's own private browser.", selected: browser?.chosen_by === 'person' && browser.browser === 'server' },
    { id: 'own', name: NAMES.own, note: 'The browser of whoever is asking, through the browser extension; they see what the agent does.', selected: browser?.chosen_by === 'person' && browser.browser === 'own' },
    { id: 'agent', name: 'Let the agent choose', note: agentNote, selected: browser?.chosen_by !== 'person' },
  ];
}
