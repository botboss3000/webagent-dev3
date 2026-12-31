// MCP connections are agent-scoped. These controls do not grant tool permission.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import { createTextRow } from '../../../components/config-rows/config-rows.js';
import { buildConfigRow } from './ability-row-controls/ability-row-controls.js';
import { blockRow, dressSettings, listRow, PLUG_ICON } from './rows.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};
const button = text => { const el = node('button', 'btn btn-sm', text); el.type = 'button'; return el; };
const input = (label, value = '', type = 'text') => {
  const el = node('input', 'ac-input'); el.type = type; el.value = value;
  el.maxLength = 2048; el.setAttribute('aria-label', label); return el;
};
const field = (name, control, desc = '') => buildConfigRow({ name, desc, control });
const buttons = (...list) => { const el = node('div', 'cfr-actions'); el.append(...list); return el; };
const output = result => {
  if (result?.status && result.status !== 'ok' && result.status !== 'success' && result.status !== 'completed') {
    throw new Error('MCP operation was not completed.');
  }
  return result?.output || result;
};
const httpsEndpoint = value => {
  try {
    const url = new URL(value);
    return url.protocol === 'https:' && !url.username && !url.password && !url.hash;
  } catch { return false; }
};

export function buildMcpControls({ ability, request, scope, canManage, status }) {
  if (ability.id !== 'mcp') return null;
  // Rows like the ability's others: one for the connections as a whole, one for each, then the search.
  const panel = node('section', 'ab-rows v3-mcp-settings');
  const reload = button('Reload');
  reload.setAttribute('aria-label', 'Reload MCP connections');
  const head = listRow({ icon: PLUG_ICON, name: 'MCP connections', desc: 'Loading MCP connections…', control: reload });
  head.classList.add('ab-whole-text');
  const notice = head.querySelector('.list-hint');
  notice.setAttribute('role', 'status');
  const list = node('div', 'ab-rows');
  const editor = node('div');
  const discovery = node('div', 'ab-rows');
  panel.append(head, list, discovery, editor);
  // Connections belong to the agent, not to a level: any level view edits them for its managers.
  const editable = canManage === true;
  const base = scope + '/mcp';
  let revision = null, generation = 0, busy = false, available = false;
  const current = token => panel.isConnected && token === generation;
  const report = text => {
    if (!panel.isConnected) return;
    notice.textContent = text;
    if (status?.isConnected) status.textContent = text;
  };
  const locks = () => {
    for (const el of panel.querySelectorAll('button, input')) {
      el.disabled = busy || (el !== reload && (!editable || !available || revision === null));
    }
  };
  const failure = error => report(error?.status === 409
    ? 'Connections changed. Reload MCP connections before saving again.'
    : 'MCP request failed. Check the connection and your access, then reload before retrying a save.');
  const act = async (operation, onSuccess) => {
    if (busy || !panel.isConnected) return;
    busy = true; const token = ++generation; locks();
    try {
      const result = await operation();
      if (current(token)) await onSuccess(result, token);
    } catch (error) { if (current(token)) failure(error); }
    finally { if (current(token)) { busy = false; locks(); } }
  };
  const load = async () => {
    if (busy) return;
    await act(() => request(base), result => {
      revision = result.revision; available = result.available === true;
      editor.replaceChildren(); list.replaceChildren();
      for (const connection of result.connections || []) {
        const content = node('div', 'ab-help');
        content.append(node('p', 'ac-hint', 'Allowed tools: ' + ((connection.allowed_tools || []).join(', ') || 'None')));
        // Every manager may turn a connection off or remove it; the rest stays with the person who added it.
        const own = connection.can_edit !== false;
        if (editable && available) {
          const edit = button('Edit connection'); edit.onclick = () => openEditor(connection);
          const toggle = button(connection.enabled ? 'Disable connection' : 'Enable connection');
          toggle.onclick = async () => {
            const verb = connection.enabled ? 'Disable' : 'Enable';
            if (!await confirmDialog({title: verb + ' the MCP connection “' + connection.name + '”?', approveLabel: verb,
              text: own ? undefined : 'Only the person who added it can enable it again.'})) return;
            mutate(connection.id, 'PUT', { connection: {
              name: connection.name, endpoint: connection.endpoint, enabled: !connection.enabled,
              allowed_tools: connection.allowed_tools || [],
            } });
          };
          const remove = button('Remove connection');
          remove.onclick = async () => {
            if (await confirmDialog({title: 'Remove the MCP connection “' + connection.name + '”?', text: 'Its stored credential is removed too.', approveLabel: 'Remove', danger: true})) mutate(connection.id, 'DELETE', {});
          };
          if (!own) content.append(node('p', 'ac-hint', 'Someone else added this connection. You can disable or remove it; only they can change or enable it.'));
          content.append(buttons(...(own ? [edit, toggle] : connection.enabled ? [toggle] : []), remove));
        }
        list.append(blockRow({ icon: PLUG_ICON, name: connection.name, content,
          desc: (connection.enabled ? 'On' : 'Off') + ' · ' + connection.endpoint }));
      }
      report(available ? (editable ? 'Choose the tools each connection may expose to this agent.' : 'MCP connections are read-only in this view.')
        : 'The MCP plugin is unavailable. Install and enable it to manage connections.');
      if (available && !list.childElementCount) report('No connections yet. ' + (editable ? 'Search for a server or add one by its address.' : 'They are read-only in this view.'));
      renderDiscovery();
    });
  };
  const mutate = (id, method, body) => {
    if (!editable || !available || revision === null || busy) return;
    // Revision fences reject another tab's edits; an uncertain write is never replayed.
    act(async () => {
      try {
        return await request(base + '/connections/' + encodeURIComponent(id), method,
          { expected_revision: revision, ...body });
      } catch (error) {
        revision = null; // Reconcile a failed or uncertain write with a fresh read.
        throw error;
      }
    }, async (_, token) => {
        revision = null;
        report('MCP connection saved. Reloading…');
        const result = await request(base);
        if (!current(token)) return;
        revision = result.revision;
        busy = false;
        await load();
      });
  };
  const openEditor = (connection = {}) => {
    if (!editable || !available || busy || connection.can_edit === false) return;
    editor.replaceChildren();
    const name = input('Connection name', connection.name || ''); name.maxLength = 120;
    const endpoint = input('MCP server HTTPS endpoint', connection.endpoint || '', 'url');
    const bearer = input('Bearer credential (optional)', '', 'password');
    bearer.autocomplete = 'new-password';
    const enabled = input('Enable this connection', '', 'checkbox'); enabled.checked = connection.enabled === true;
    const tools = node('div', 'ab-rows');
    const inspect = button('Inspect server tools');
    const save = button('Save connection');
    const cancel = button('Cancel'); cancel.onclick = () => editor.replaceChildren();
    let inspectedEndpoint = connection.id ? endpoint.value : null;
    let selected = new Set(connection.allowed_tools || []);
    let knownTools = connection.tools || [];
    const renderTools = () => {
      tools.replaceChildren(node('p', 'ac-hint', 'Select allowed tools explicitly. No tools are selected for a new connection.'));
      for (const tool of knownTools) {
        const check = input('Allow MCP tool ' + tool.name, '', 'checkbox'); check.checked = selected.has(tool.name);
        check.onchange = () => check.checked ? selected.add(tool.name) : selected.delete(tool.name);
        tools.append(field(tool.name, check, tool.description || ''));
      }
      if (!knownTools.length) tools.append(node('p', 'ac-hint', 'No tools discovered. Inspect the endpoint before adding a connection.'));
      locks();
    };
    endpoint.oninput = () => { inspectedEndpoint = null; selected.clear(); knownTools = []; renderTools(); };
    inspect.onclick = () => {
      if (!httpsEndpoint(endpoint.value.trim())) { report('Enter an HTTPS endpoint without embedded credentials or a fragment.'); return; }
      act(() => request(base + '/inspect', 'POST', { endpoint: endpoint.value.trim(), ...(bearer.value ? { bearer: bearer.value } : {}) }), result => {
        knownTools = output(result).tools || []; selected.clear(); inspectedEndpoint = endpoint.value.trim(); renderTools();
        report('Tools inspected. Select allowed tools, then save.');
      });
    };
    save.onclick = () => {
      if (!name.value.trim() || !httpsEndpoint(endpoint.value.trim())) { report('Enter a name and valid HTTPS endpoint.'); return; }
      if (inspectedEndpoint !== endpoint.value.trim()) { report('Inspect this endpoint and select allowed tools before saving.'); return; }
      const body = { connection: { name: name.value.trim(), endpoint: endpoint.value.trim(),
        enabled: enabled.checked, allowed_tools: [...selected] } };
      if (bearer.value) body.bearer = bearer.value;
      bearer.value = '';
      mutate(connection.id || crypto.randomUUID(), 'PUT', body);
    };
    const fields = node('div', 'ab-rows');
    fields.append(field('Name', name), field('HTTPS endpoint', endpoint),
      field('Bearer credential', bearer, connection.id ? 'Leave it blank to keep the saved one.' : 'Optional. Stored privately and never shown to the agent.'),
      field('Enabled', enabled));
    const form = node('div', 'ab-row-band ab-help');
    form.append(node('p', 'ab-row-label', connection.id ? 'Edit MCP connection' : 'Add MCP connection'),
      fields, buttons(inspect), tools, buttons(save, cancel));
    editor.append(form);
    renderTools();
  };
  const renderDiscovery = () => {
    discovery.replaceChildren();
    if (!editable || !available) return;
    const query = createTextRow(discovery, { title: 'Find a server', maxLength: 200 });
    dressSettings([query.row], PLUG_ICON);
    const search = button('Search MCP servers');
    const add = button('Add HTTPS endpoint'); add.onclick = () => openEditor();
    const results = node('div', 'ab-rows');
    // The buttons stand under the field, at the right as a form's do.
    const actions = buttons(search, add);
    actions.classList.add('ab-form-actions');
    search.onclick = () => act(() => request(base + '/search', 'POST', { query: query.getValue().trim() }), result => {
      results.replaceChildren();
      for (const server of output(result).servers || []) {
        const choose = button('Review and add');
        choose.onclick = () => openEditor({ name: server.name, endpoint: server.endpoint });
        results.append(listRow({ icon: PLUG_ICON, name: server.name, control: choose, desc: [server.description, server.endpoint].filter(Boolean).join('\n') }));
      }
      if (!results.childElementCount) results.append(node('p', 'ac-hint', 'No matching servers. Add a known HTTPS endpoint instead.'));
      report('Search complete. Review a server before adding it.');
    });
    discovery.append(actions, results);
  };
  reload.onclick = load;
  // The ability body is attached synchronously after construction. All later
  // callbacks require the same mounted generation and cannot resurrect a page.
  queueMicrotask(load);
  return panel;
}
