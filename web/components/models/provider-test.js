import { requestTouchVibration } from '../vibrate/vibrate.js';
/** The Test row of the add-model form: real calls with the typed key that show whether the provider
 * works here. `state()` gives {preset, provider, api_key, model}; `run(input)` sends the test;
 * `onTested(untested)` hears whether the provider is still marked "Not tested". */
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
  const inputs = () => { const { provider, api_key, model } = state(); return JSON.stringify([provider, api_key, model]); };

  function refresh() {
    const { preset, api_key, model } = state();
    row.hidden = !run || !preset?.testable;
    row.style.display = row.hidden ? 'none' : '';
    if (row.hidden || busy) return;
    button.disabled = !api_key || !model;
    if (shown && shown === inputs()) return;
    shown = '';
    const missing = !api_key ? ' Enter an API key first.' : !model ? ' Choose a model below first.' : '';
    text.replaceChildren((preset.untested ? 'Nobody has tested this provider here yet. ' : '')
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
    const { provider, api_key, model } = state();
    const asked = inputs();
    busy = true; button.disabled = true; button.textContent = 'Testing…';
    text.replaceChildren('Testing. This can take a minute.');
    try {
      const result = await run({ provider, api_key, model });
      onTested(provider, result.untested === true);
      show(result);
    } catch (error) { text.replaceChildren(error?.message || 'The test could not run.'); }
    busy = false; button.textContent = 'Test'; shown = asked;
    refresh();
  });
  return { row, refresh };
}
