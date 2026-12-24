// Authorized access: the caller's GitHub credentials and grants on the ability page. The
// user adds, edits and removes reach here without a chat; the token value only ever goes
// to the vault route and comes back as status.
import { createConfigForm, createConfigList, createSelectRow, createTextRow, createToggleRow } from '../../../components/config-rows/config-rows.js';
import { credentialState, credentialWords, expiryWords, formProblem, grantChips, parseList, reachWords } from './authorized-access-rules.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

function button(label, className, onClick) {
  const element = node('button', className, label);
  element.type = 'button';
  element.addEventListener('click', onClick);
  return element;
}

// One reach/access/extra-permission form, shared by Add and Edit.
function grantEditor({ grant, credential, credentials, provider, agentId, request, onSaved, onCancel }) {
  const wrap = node('div', 'authorized-access-editor');
  const list = createConfigList(wrap, { label: grant ? 'Edit access' : 'Add access' });
  const form = createConfigForm(wrap, {});
  const scope = grant?.scope || {};
  const rows = {};
  if (credentials.length > 1) {
    rows.credential = createSelectRow(list, { title: 'Token', options: credentials.map((name) => [name, name]),
      value: credential, form, key: 'credential' });
  }
  rows.reach = createSelectRow(list, {
    title: 'Reach',
    options: [['account', 'All repositories this token can reach'], ['repos', 'Only these repositories'],
      ['branch', 'Only these branches of one repository']],
    value: scope.kind || 'account', form, key: 'reach',
  });
  rows.repos = createTextRow(list, { title: 'Repositories', hint: 'owner/name, comma separated', stacked: true,
    maxLength: 2000, placeholder: 'octo-user/site, octo-user/docs', form, key: 'repos',
    value: (scope.repos || []).map((repo) => repo.name).join(', ') });
  rows.repo = createTextRow(list, { title: 'Repository', maxLength: 201, placeholder: 'octo-user/site',
    form, key: 'repo', value: scope.repo ? scope.repo.name : '' });
  rows.branches = createTextRow(list, { title: 'Branches', hint: '* matches any run of characters', stacked: true,
    maxLength: 1000, placeholder: 'main, agent/*', form, key: 'branches',
    value: (scope.branches || []).join(', ') });
  rows.access = createSelectRow(list, { title: 'Access', options: [['read', 'Read only'], ['read_write', 'Read and write']],
    value: grant?.access || 'read', form, key: 'access' });
  rows.merge = createToggleRow(list, { title: 'Merge pull requests', value: !!grant?.allow?.merge, form, key: 'merge' });
  rows.forcePush = createToggleRow(list, { title: 'Force push a branch', value: !!grant?.allow?.force_push, form, key: 'force_push' });
  rows.deleteBranch = createToggleRow(list, { title: 'Delete branches', value: !!grant?.allow?.delete_branch, form, key: 'delete_branch' });
  rows.createRepo = createToggleRow(list, { title: 'Create repositories', value: !!grant?.allow?.create_repo, form, key: 'create_repo' });
  rows.agents = createSelectRow(list, { title: 'Which agents', options: [['this', 'Only this agent'], ['all', 'All my agents']],
    value: (grant?.agents || ['*']).includes('*') ? 'all' : 'this', form, key: 'agents' });
  rows.expires = createSelectRow(list, {
    title: 'Expires',
    options: grant
      ? [['keep', 'Keep current'], ['1', 'In 1 day'], ['7', 'In 7 days'], ['30', 'In 30 days'], ['0', 'Never']]
      : [['0', 'Never'], ['1', 'In 1 day'], ['7', 'In 7 days'], ['30', 'In 30 days']],
    value: grant ? 'keep' : '0', form, key: 'expires',
  });
  rows.note = createTextRow(list, { title: 'Note', maxLength: 120, placeholder: 'What this access is for',
    value: grant?.note || '', form, key: 'note' });
  const sync = () => {
    const reach = rows.reach.getValue();
    rows.repos.row.style.display = reach === 'repos' ? '' : 'none';
    rows.repo.row.style.display = reach === 'branch' ? '' : 'none';
    rows.branches.row.style.display = reach === 'branch' ? '' : 'none';
    rows.createRepo.setDisabled(reach !== 'account');
    if (reach !== 'account') rows.createRepo.setValue(false);
  };
  rows.reach.control.addEventListener('change', sync);
  sync();
  const bar = node('div', 'authorized-access-editor-actions');
  const state = node('span', 'cfr-form-state');
  state.setAttribute('role', 'status');
  const save = button('Save access', 'ac-btn ac-btn-primary', async () => {
    const values = form.values();
    const repos = parseList(values.repos);
    const branches = parseList(values.branches);
    const problem = formProblem({ reach: values.reach, repos, repo: (values.repo || '').trim(), branches });
    if (problem) {
      state.textContent = problem;
      return;
    }
    save.disabled = true;
    state.textContent = 'Saving…';
    const body = {
      provider,
      credential: values.credential || credential,
      scope_kind: values.reach,
      repos,
      repo: (values.repo || '').trim(),
      branches,
      access: values.access,
      allow: {
        merge: !!values.merge,
        force_push: !!values.force_push,
        delete_branch: !!values.delete_branch,
        create_repo: !!values.create_repo,
      },
      agents: values.agents,
      expires_days: values.expires === 'keep' ? null : Number(values.expires),
      note: values.note || '',
      agent_id: agentId,
    };
    try {
      if (grant) {
        await request('/git-hosts/grants/' + encodeURIComponent(grant.grant_id), 'PATCH', body);
      } else {
        await request('/git-hosts/access', 'POST', body);
      }
    } catch (error) {
      state.textContent = error?.message || 'Access was not saved';
      save.disabled = false;
      return;
    }
    onSaved(grant ? 'Access updated.' : 'Access granted.');
  });
  bar.append(state, save, button('Cancel', 'ac-btn', onCancel));
  wrap.append(bar);
  return wrap;
}

// The inline token replacement form for one credential; the value is posted once and
// never stored in the page or shown again.
function tokenForm({ credentialName, provider, request, onSaved, onCancel }) {
  const form = node('form', 'authorized-access-token');
  const input = document.createElement('input');
  input.type = 'password';
  input.autocomplete = 'off';
  input.required = true;
  input.maxLength = 8192;
  input.dataset.secret = 'true';
  input.placeholder = 'Paste the GitHub token';
  input.setAttribute('aria-label', 'GitHub token for ' + credentialName);
  const state = node('p', 'ac-hint');
  state.setAttribute('role', 'status');
  form.append(input, state);
  const save = async (event) => {
    event.preventDefault();
    if (!input.value) return input.focus();
    state.textContent = 'Saving…';
    try {
      await request('/git-hosts/credentials/' + encodeURIComponent(credentialName), 'POST', { value: input.value, provider });
    } catch (error) {
      input.value = '';
      state.textContent = error?.message || 'Token not saved';
      return;
    }
    input.value = '';
    onSaved();
  };
  form.addEventListener('submit', save);
  const actions = node('div', 'authorized-access-editor-actions');
  actions.append(node('span', 'ac-hint', 'The token goes straight to your vault.'),
    button('Save token', 'ac-btn ac-btn-primary', save), button('Cancel', 'ac-btn', onCancel));
  const wrap = node('div', 'authorized-access-editor');
  wrap.append(form, actions);
  return wrap;
}

export function buildAuthorizedAccess({ provider = 'github', agentId, request }) {
  const providerName = provider === 'gitlab' ? 'GitLab' : 'GitHub';
  const section = node('section', 'authorized-access');
  const head = node('div', 'authorized-access-head');
  head.append(node('strong', 'authorized-access-title', 'Authorized access'));
  const saveFirst = button('Save ' + providerName + ' token', 'ac-btn ac-btn-primary', () => openFirstToken());
  const add = button('Add access', 'ac-btn ac-btn-primary', () => openEditor(null));
  head.append(saveFirst, add);
  const note = node('p', 'ac-hint', '');
  const list = node('div', 'authorized-access-list');
  const status = node('p', 'ac-hint authorized-access-status');
  status.setAttribute('role', 'status');
  section.append(head, note, list, status);
  let data = { grants: [], credentials: [] };
  let editor = null;

  const setStatus = (text) => { status.textContent = text || ''; };
  const closeEditor = () => { editor?.remove(); editor = null; };

  const refresh = async () => {
    try {
      data = await request('/git-hosts/grants');
    } catch (error) {
      note.textContent = 'Authorized access is unavailable: ' + (error?.message || 'reload to retry');
      return;
    }
    render();
  };

  const openEditor = (grant) => {
    closeEditor();
    const credentials = (data.credentials || []).map((entry) => entry.credential).filter(Boolean);
    if (!credentials.length) {
      setStatus('Save a ' + providerName + ' token first; the access editor needs one.');
      return;
    }
    const credential = grant?.credential || credentials[0];
    editor = grantEditor({
      grant,
      credential,
      credentials,
      provider,
      agentId,
      request,
      onSaved: async (message) => {
        closeEditor();
        setStatus(message);
        await refresh();
      },
      onCancel: closeEditor,
    });
    section.insertBefore(editor, list);
    editor.querySelector('select, input, button')?.focus();
  };

  // The first token can be saved here; later replacements use the card's Replace token.
  const openFirstToken = () => {
    const open = list.querySelector('.authorized-access-token-wrap');
    if (open) {
      open.remove();
      return;
    }
    const wrap = node('div', 'authorized-access-token-wrap');
    wrap.append(tokenForm({
      credentialName: provider,
      provider,
      request,
      onSaved: async () => {
        setStatus('Token saved. Check it now to show the account and expiry.');
        await refresh();
      },
      onCancel: () => wrap.remove(),
    }));
    list.prepend(wrap);
    wrap.querySelector('input')?.focus();
  };

  const toggleTokenForm = (container, credentialName) => {
    const open = container.querySelector('.authorized-access-token-wrap');
    if (open) {
      open.remove();
      return;
    }
    const wrap = node('div', 'authorized-access-token-wrap');
    wrap.append(tokenForm({
      credentialName,
      provider,
      request,
      onSaved: async () => {
        setStatus('Token saved. Check it now to refresh the account line.');
        await refresh();
      },
      onCancel: () => wrap.remove(),
    }));
    container.append(wrap);
  };

  const grantRow = (grant) => {
    const row = node('div', 'authorized-access-grant');
    const text = node('div', 'authorized-access-grant-text');
    text.append(node('strong', 'authorized-access-reach', reachWords(grant)));
    const chips = node('div', 'authorized-access-chips');
    for (const label of grantChips(grant)) {
      const chip = node('span', 'authorized-access-chip' + (label === 'expired' ? ' is-warn' : ''), label);
      chips.append(chip);
    }
    text.append(chips);
    const actions = node('div', 'authorized-access-grant-actions');
    actions.append(button('Edit', 'ac-btn', () => openEditor(grant)));
    const remove = button('Remove', 'ac-btn authorized-access-danger', async () => {
      const confirm = node('span', 'authorized-access-confirm');
      confirm.append(node('span', 'ac-hint', 'Remove this access?'),
        button('Remove access', 'ac-btn authorized-access-danger', async () => {
          try {
            await request('/git-hosts/grants/' + encodeURIComponent(grant.grant_id), 'DELETE');
          } catch (error) {
            setStatus(error?.message || 'Access was not removed');
            return;
          }
          setStatus('Access removed. The agent must ask again.');
          await refresh();
        }),
        button('Keep', 'ac-btn', () => render()));
      actions.replaceChildren(confirm);
    });
    actions.append(remove);
    row.append(text, actions);
    return row;
  };

  const credentialCard = (entry) => {
    const card = node('div', 'authorized-access-card');
    const top = node('div', 'authorized-access-credential');
    const identity = node('div', 'authorized-access-identity');
    const metadata = entry.metadata && typeof entry.metadata === 'object' ? entry.metadata : null;
    identity.append(node('strong', 'authorized-access-account', providerName + ' · ' + (metadata?.login || entry.credential)),
      node('span', 'authorized-access-sub', credentialWords(metadata)));
    const state = credentialState(metadata);
    const expiry = metadata
      ? (Number.isFinite(metadata.expires_at_unix) && metadata.expires_at_unix > 0
        ? expiryWords(metadata.expires_at_unix) : 'no expiry')
      : 'not checked';
    const chip = node('span', 'authorized-access-chip' + (state === 'expiring' || state === 'expired' ? ' is-warn' : ''),
      state === 'expired' ? 'token expired' : expiry);
    identity.append(chip);
    const actions = node('div', 'authorized-access-credential-actions');
    const check = button('Check now', 'ac-btn', async () => {
      check.disabled = true;
      setStatus('Checking ' + entry.credential + '…');
      try {
        await request('/git-hosts/credentials/' + encodeURIComponent(entry.credential) + '/check', 'POST', {});
      } catch (error) {
        check.disabled = false;
        setStatus(error?.message || 'The token could not be checked');
        return;
      }
      setStatus('Token checked.');
      await refresh();
    });
    actions.append(check, button('Replace token', 'ac-btn', () => toggleTokenForm(card, entry.credential)));
    top.append(identity, actions);
    // A replaced token keeps working for every agent that has grants on it.
    const kept = node('p', 'ac-hint', 'Replacing the token keeps its grants: agents with access go on using the new token.');
    card.append(top, kept);
    const grants = (data.grants || []).filter((grant) => grant.provider === provider && grant.credential === entry.credential);
    if (!grants.length) card.append(node('p', 'ac-hint', 'No access granted with this token yet.'));
    for (const grant of grants) card.append(grantRow(grant));
    return card;
  };

  const render = () => {
    closeEditor();
    list.replaceChildren();
    const credentials = Array.isArray(data.credentials) ? data.credentials : [];
    const grants = (Array.isArray(data.grants) ? data.grants : []).filter((grant) => grant.provider === provider);
    for (const entry of credentials) list.append(credentialCard(entry));
    saveFirst.hidden = credentials.length > 0;
    add.hidden = !credentials.length;
    add.disabled = !credentials.length;
    if (!credentials.length) {
      note.textContent = 'No ' + providerName + ' token is saved yet. Save one here for your own agents and the app\'s, or ask an agent in a chat for a token form; an agent of another owner uses only a token saved through it.';
    } else if (!grants.length) {
      note.textContent = 'No access granted yet. Add access here, or let the agent ask in the chat.';
    } else {
      note.textContent = 'Access grants are the reach the agent may use. The token’s own permissions remain a second wall.';
    }
    if (credentials.length && !credentials.some((entry) => entry.metadata)) {
      note.textContent = 'Check the saved token once so its account and expiry can be shown.';
    }
  };

  void refresh();
  return section;
}
