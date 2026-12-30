// The Ask box's message box: the chat's own composer (chat/composer/composer.js) with the chat's own settings
// (chat-footer.json), holding only the field, Send and Stop. So its pill, field size, buttons and motion are the
// chat's, and change with them.
import {mountComposer} from '../../../../chat/composer/composer.js';
import {loadChatConfig, seedChatConfig} from '../../../../components/chat-config/chat-config.js';
import {toStorageBullets} from '../../../../chat/core/composer-lists.js';

const AGENT = 'designer-ask'; // the key the narrowed settings are held under; no agent has this id
const phone = () => window.matchMedia('(max-width: 800px)').matches;
const cells = (center, right) => ({left: [], center, right});

/** The chat's footer settings with every control but the field, Stop and Send taken out of each stage. */
export function askFooter(footer) {
  const one = {rows: {1: cells(['input'], ['stop', 'send'])}};
  const out = {...footer, idle: one, compact: one, primary: {rows: {1: cells(['input'], []), 2: cells([], ['stop', 'send'])}}, divider: null,
    surface: {...footer.surface, margin_px: 0}}; // it floats alone, so the chat card's inset is left out
  // Enter sends here at every width, as the Ask box always did; Shift+Enter still continues a list.
  out.controls = {...footer.controls, input: {...footer.controls?.input, enter_behavior: 'send', list_enter: 'send', label: 'What should change?'}};
  return out;
}

/**
 * One message box, kept across redraws of the pop-up so the field keeps its text and height.
 * @param {{agent?: string, onInput: (text: string) => void, onSend: (text: string) => void, onStop: () => void}} host
 *   `agent`: whose chat design it wears; empty is the app's own.
 */
export function createAskComposer({agent = '', onInput, onSend, onStop}) {
  const element = Object.assign(document.createElement('div'), {className: 'cd-ask-composer'});
  let state = {text: '', placeholder: '', label: '', busy: false, blocked: false};
  let field = null;
  let mounting = null;

  function paint() {
    element.classList.toggle('session-live', state.busy); // the chat's own class that shows Stop
    if (!field) return;
    field.placeholder = state.placeholder;
    field.setAttribute('aria-label', state.label);
    const send = element.querySelector('.composer-btn-send');
    send.disabled = state.blocked;
    if (field.value !== state.text) { field.value = state.text; field.dispatchEvent(new Event('input', {bubbles: true})); }
  }
  const submit = () => { if (field?.value.trim() && !state.busy && !state.blocked) onSend(toStorageBullets(field.value)); };

  async function mount() {
    const profile = phone() ? 'mobile' : 'desktop';
    const footer = await loadChatConfig('chat-footer.json', {agent, profile});
    seedChatConfig({agent: AGENT, profile, docs: {'chat-footer.json': askFooter(footer)}});
    await mountComposer(element, profile, AGENT);
    field = element.querySelector('.composer-input');
    field.id = 'cd-ask-field'; // the sample chat has the field named chat-input
    field.maxLength = 2000;
    field.addEventListener('input', () => { if (field.value !== state.text) { state.text = field.value; onInput(field.value); } });
    field.addEventListener('keydown', event => {
      if (event.defaultPrevented || event.key !== 'Enter' || event.shiftKey || event.isComposing || event.keyCode === 229) return;
      event.preventDefault();
      submit();
    });
    element.querySelector('.composer-btn-send').addEventListener('click', submit);
    // The chat's bar may be see-through; over the sample it needs a ground of its own, in the bar's shape.
    element.style.borderRadius = getComputedStyle(element.querySelector('.composer-surface')).borderRadius;
    const stop = element.querySelector('.composer-btn-stop');
    stop.setAttribute('aria-label', 'Stop this change');
    stop.title = 'Stop this change';
    stop.addEventListener('click', () => onStop());
    paint();
  }

  return {
    element,
    /** Shows this element's request; the first call after `element` is on the page mounts the box (it measures itself). */
    show(next) {
      state = {...state, ...next};
      paint();
      if (!mounting) mounting = Promise.resolve().then(mount).catch(failure => { mounting = null; throw failure; });
      return mounting;
    },
    focus() { return mounting?.then(() => field.focus({preventScroll: true})); },
    focused: () => !!field && document.activeElement === field,
  };
}
