// Widget test page: adds the embed snippet for ?agent= to this page, then opens ?session= in the
// widget through its public API (WebAgentWidget.selectSession), as an embedding site would.
const params = new URLSearchParams(location.search);
const agent = params.get('agent') || '';
const session = params.get('session') || '';
const status = document.getElementById('status');
const say = (text, error = false) => { status.textContent = text; status.dataset.state = error ? 'error' : ''; };

document.getElementById('snippet').textContent = `<script src="${location.origin}/web/embed/loader.js" data-agent="${agent}" async></script>`;
if (!agent) {
  say('No agent given: open this page from a session\'s "Open in widget".', true);
} else {
  const script = Object.assign(document.createElement('script'), { src: '/web/embed/loader.js', async: true });
  script.dataset.agent = agent;
  document.body.append(script);
  script.addEventListener('load', () => {
    const widget = window.WebAgentWidget;
    if (!widget) { say('The widget loader did not start.', true); return; }
    widget.on('error', ({ message }) => say(`${message} To test here, turn on website embedding for this agent and allow the origin ${location.origin} (Agents → Identity → Website chat widget).`, true));
    // The API waits for the widget to be ready; a refused origin surfaces through 'error' above.
    const show = () => widget.open()
      .then(() => session && widget.selectSession(session))
      .then(() => say(session ? 'Widget open on the chosen session.' : 'Widget open.'))
      .catch((error) => say(`Widget could not open: ${error.message}`, true));
    const retry = document.getElementById('retry');
    retry.hidden = !session;
    retry.addEventListener('click', show);
    show();
  });
}
