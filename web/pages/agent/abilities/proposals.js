// New ability: an agent's manager asks the administrators for an ability it does not have yet,
// and follows their own proposals' stages here (docs/ability-proposals.md). Only the person's own
// proposals are listed; the server refuses guests, test accounts and other sign-ins.
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};
const button = (text, cls = '') => { const el = node('button', ('btn btn-sm ' + cls).trim(), text); el.type = 'button'; return el; };

/** The words a proposer reads for each stage (crates/modules/issue_reporting/src/proposals.rs). */
export const STAGE_LABELS = {
  submitted: 'Submitted', in_review: 'In review', answer_needed: 'Your answer needed', design_ready: 'Design ready',
  building: 'Building', ready_to_try: 'Ready to try', done: 'Done', declined: 'Declined',
};

const area = (label, limit, placeholder) => {
  const el = node('textarea', 'ac-input v3-proposal-text');
  el.rows = 3; el.maxLength = limit; el.placeholder = placeholder; el.setAttribute('aria-label', label);
  return el;
};
const field = (name, control) => {
  const el = node('div', 'ac-gate-param'), slot = node('div', 'ac-gate-param-control');
  const label = node('label', 'ac-gate-param-name', name);
  control.id = 'proposal-' + Math.random().toString(36).slice(2);
  label.htmlFor = control.id;
  slot.append(control); el.append(label, slot); return el;
};
const reference = () => (globalThis.crypto?.randomUUID?.() || String(Date.now()) + Math.random().toString(36).slice(2));

/** The New ability card for `agentId`; `send(path, method, body)` is the page's request. */
export function buildProposals({ agentId, send }) {
  const card = node('section', 'card ab-card v3-proposals');
  card.setAttribute('aria-label', 'New ability');
  const head = node('div', 'v3-proposals-head');
  const open = button('New ability', 'btn-primary');
  head.append(node('h3', '', 'Missing an ability?'), open);
  const hint = node('p', 'ac-hint', 'Describe an ability you would like this agent to have. The administrators review it, may ask you questions, and tell you here how it goes.');
  const form = node('div', 'v3-proposal-form');
  form.hidden = true;
  const what = area('What should it do?', 2000, 'For example: read my calendar and tell me what is next');
  const example = area('An example of using it', 2000, 'For example: "What do I have after lunch?"');
  const needs = area('Services or accounts it needs (optional)', 1000, 'For example: Google Calendar');
  needs.rows = 2;
  const result = node('p', 'ac-hint v3-proposal-result');
  result.setAttribute('role', 'status');
  const submit = button('Send proposal', 'btn-primary');
  const cancel = button('Cancel');
  const actions = node('div', 'v3-proposal-actions');
  actions.append(submit, cancel);
  form.append(field('What should it do?', what), field('An example of using it', example), field('Services or accounts it needs (optional)', needs), actions);
  const list = node('ul', 'v3-proposal-list');
  list.setAttribute('aria-label', 'Your proposals');
  card.append(head, hint, form, result, list);

  // One reference per filled-in form, so a resend after a lost answer files nothing twice.
  let pending = reference();
  let busy = false;
  const ready = () => { submit.disabled = busy || !what.value.trim() || !example.value.trim(); };
  what.oninput = example.oninput = ready;
  const show = (rows) => {
    list.replaceChildren();
    const own = rows.filter((row) => row.agent === agentId);
    if (!own.length) return;
    list.append(node('li', 'it-label', 'Your proposals'));
    for (const row of own) {
      const item = node('li', 'v3-proposal-row');
      const stage = node('span', 'v3-proposal-stage', STAGE_LABELS[row.stage] || row.stage);
      stage.dataset.stage = row.stage;
      item.append(node('span', 'v3-proposal-title', row.title), stage);
      if (row.stage_reason) item.append(node('span', 'ac-hint v3-proposal-reason', row.stage_reason));
      list.append(item);
    }
  };
  const load = async () => {
    try { show((await send('/ability-proposals')).proposals || []); }
    catch { list.replaceChildren(); }
  };
  open.addEventListener('click', () => { form.hidden = false; open.hidden = true; result.textContent = ''; ready(); what.focus(); });
  cancel.addEventListener('click', () => { form.hidden = true; open.hidden = false; });
  submit.addEventListener('click', async () => {
    if (busy) return;
    busy = true; ready(); result.textContent = 'Sending…';
    try {
      await send('/ability-proposals', 'POST', { agent: agentId, what: what.value, example: example.value, needs: needs.value, reference: pending });
      what.value = example.value = needs.value = '';
      pending = reference();
      form.hidden = true; open.hidden = false;
      result.textContent = 'Sent. The administrators will look at it; its stage shows below.';
      await load();
    } catch (error) {
      result.textContent = 'Not sent: ' + (error?.message || 'try again');
    } finally { busy = false; ready(); }
  });
  ready();
  void load();
  return card;
}
