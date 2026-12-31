import { requestTouchVibration } from '../vibrate/vibrate.js';
/** The Test row of the add-model form: real calls with the typed key that show whether the provider
 * works here. `state()` gives {preset, input: {provider, api_key, model, custom}}; `run(input)` sends the
 * test; `onTested(input, untested)` hears whether the provider is still marked "Not tested". */
export function createProviderTest({ state, run, onTested }) {
  const row = document.createElement('div');
  row.className = 'list-row cfr-row ac-model-cfg-row ac-model-cfg-several list-item-static ac-provider-test';
  row.innerHTML = '<span class="list-text"><span class="list-title">Test</span></span>';
  const control = document.createElement('span');
  control.className = 'list-control ac-model-cfg-control';
  const button = document.createElement('button');
  button.type = 'button'; button.className = 'btn btn-sm'; button.textContent = 'Test';
  const text = document.createElement('div');
  text.className = 'ac-hint'; text.setAttribute('role', 'status');
  control.append(button, text); row.append(control);
  // A result belongs to the provider, key and model it was made with.
  let busy = false, shown = '';
  const inputs = () => JSON.stringify(state().input);

  function refresh() {
    const { preset, input: { api_key, model, custom } } = state();
    row.hidden = !run || !preset?.testable;
    row.style.display = row.hidden ? 'none' : '';
    if (row.hidden || busy) return;
    button.disabled = !api_key || !model || custom?.base_url === '';
    if (shown && shown === inputs()) return;
    shown = '';
    const missing = custom?.base_url === '' ? ' Enter a base URL first.' : !api_key ? ' Enter an API key first.' : !model ? ' Choose a model below first.' : '';
    text.replaceChildren((!preset.untested ? '' : custom ? 'You have not tested this provider yet. ' : 'Nobody has tested this provider here yet. ')
      + 'Makes three small calls with your key: the model list, a reply and a tool call.' + missing);
  }

  function show(result) {
    const lines = result.steps.map(step => {
      const line = document.createElement('div');
      line.className = 'ac-provider-test-step'; line.dataset.result = step.result;
      line.textContent = `${{ passed: '✓', failed: '✗' }[step.result] || '–'} ${step.name}: ${step.detail}`;
      return line;
    });
    const end = document.createElement('div');
    end.textContent = result.passed ? 'This provider works.'
      : 'The test did not pass. You can still add the model.' + (result.reported ? ' The administrators were told.' : '');
    text.replaceChildren(...lines, end);
  }

  button.addEventListener('click', async event => {
    event.stopPropagation(); requestTouchVibration(event);
    const { input } = state(), asked = inputs();
    busy = true; button.disabled = true; button.textContent = 'Testing…';
    text.replaceChildren('Testing. This can take a minute.');
    try {
      const result = await run(input);
      onTested(input, result.untested === true);
      show(result);
    } catch (error) { text.replaceChildren(error?.message || 'The test could not run.'); }
    busy = false; button.textContent = 'Test'; shown = asked;
    refresh();
  });
  return { row, refresh };
}
