'use strict';
// Account > My models: the signed-in user's own connections and model entries, saved whole
// through /models/me/models. No agent is involved: roles and aliases belong to agent pages.
import { catalogCapabilityFlags } from './v3-adapter.js';
import { CUSTOM, customPart, providerPresets as presetsOf, requireAddress, requireUsable } from './provider-presets.js';

const json = (data, status = 200) => new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } });
const CAPS = ['decision', 'text', 'vision', 'image', 'voice', 'video'];
const capsOf = p => CAPS.filter(c => c === 'text' ? p.text_capable !== false : !!p[c + '_capable']);
const isBridge = provider => String(provider || '').endsWith('_bridge');
const path = id => '/models/me/connections/' + encodeURIComponent(id);

// Plain wording for the two refusals the server gives a stale or foreign save.
export function myModelsError(error) {
  if (error?.status === 409) return Error('Your models were changed somewhere else (another tab or device). The list has been reloaded; make your change again.');
  if (error?.status === 403) return Error('Not allowed: you can only save your own models, and bridge models only on computers you paired yourself.');
  return error;
}

export function createMyModelsAdapter(request, { onReloaded } = {}) {
  let data = null, presets = null;
  const pending = new Map(); // unsaved row id → connection created for a sign-in
  async function read() { data = await request('/models/me/models'); return data; }
  async function providerPresets() {
    presets ||= presetsOf((await request('/models/providers')).providers);
    return presets;
  }
  const previewModels = async provider => ((await providerPresets())[provider]?.models || []).map(m => ({ id: m.id, name: m.name || m.id,
    text_capable: true, vision_capable: (m.input || []).includes('image') }));
  const stored = id => (data.stored_credentials || []).includes(id);
  const rows = () => Object.values(data.entries).map(e => {
    const c = data.connections[e.connection_id] || {};
    return { entry_id: e.id, connection_id: e.connection_id, provider: c.transport, model: e.upstream_model, display_name: e.display_name,
      ...(data.custom || {})[e.connection_id],
      api_key: '', catalog_origin: 'byo', ...catalogCapabilityFlags([...e.capabilities], c.transport),
      bridge_clients: e.bridge_clients || [], bridge_route: e.bridge_route || '',
      auto_resume_on_usage_reset: !!e.auto_resume_on_usage_reset, own_entry: true, credential_configured: stored(e.connection_id), health: (data.health || {})[e.id] || null };
  });
  // Any write the server refuses as stale reloads the list before the message is shown.
  async function guarded(work) {
    try { return await work(); }
    catch (error) {
      if (error?.status === 409) { await read().catch(() => {}); onReloaded?.(); }
      throw myModelsError(error);
    }
  }
  async function save({ providers }) {
    const known = { ...await providerPresets(), custom: CUSTOM };
    const connections = {}, entries = {};
    for (const p of providers) {
      if (!/^[!-~]{1,200}$/.test(p.model || '')) throw Error('Invalid model ID');
      if (p.api_key && (isBridge(p.provider) || p.provider === 'openai_subscription' || !/^[!-~]{8,512}$/.test(p.api_key))) throw Error('Invalid API key');
      if (p.api_key) requireAddress(p);
      const old = data.entries[p.entry_id];
      if (!old && !known[p.provider]) throw Error('Unsupported provider');
      if (!old) requireUsable(known[p.provider]);
      const id = p.entry_id || 'model-' + crypto.randomUUID();
      const connectionId = old?.connection_id || p.connection_id || pending.get(id) || 'connection-' + crypto.randomUUID();
      connections[connectionId] = data.connections[connectionId] || { id: connectionId, owner_id: data.owner_id, transport: p.provider,
        credential_ref: '', allowed_agents: [], revision: 1, revoked: false };
      const entry = { ...(old || { id, owner_id: data.owner_id, connection_id: connectionId, allowed_agents: [], revision: 1 }),
        upstream_model: old?.upstream_model || p.model, display_name: p.display_name || p.model, capabilities: capsOf(p) };
      delete entry.bridge_clients; delete entry.bridge_route; delete entry.auto_resume_on_usage_reset;
      if (isBridge(p.provider)) {
        if (p.auto_resume_on_usage_reset) entry.auto_resume_on_usage_reset = true;
        if (p.bridge_clients?.length) entry.bridge_clients = [...p.bridge_clients];
        if (p.bridge_route) entry.bridge_route = p.bridge_route;
      }
      entries[id] = entry;
      p.entry_id = id; p.connection_id = connectionId;
    }
    // Connections no entry uses are left out, so the server drops them with their keys.
    await guarded(async () => { data = await request('/models/me/models', 'PUT', { revision: data.revision, connections, entries }); });
    for (const id of [...pending.keys()]) if (data.entries[id]) pending.delete(id);
    for (const p of providers) if (p.api_key) {
      await guarded(() => request(path(p.connection_id) + '/key', 'POST', { api_key: p.api_key, ...customPart(p) }));
      p.api_key = '';
    }
    await read();
    for (const p of providers) p.credential_configured = stored(p.connection_id);
    return { providers };
  }
  // A sign-in needs a saved connection: an unsaved subscription row gets one first.
  async function connectionFor(entryId) {
    const known = data.entries[entryId]?.connection_id || pending.get(entryId);
    if (known) return { id: entryId, connectionId: known };
    const id = entryId || 'model-' + crypto.randomUUID(), connectionId = 'connection-' + crypto.randomUUID();
    const connections = { ...data.connections, [connectionId]: { id: connectionId, owner_id: data.owner_id, transport: 'openai_subscription',
      credential_ref: '', allowed_agents: [], revision: 1, revoked: false } };
    await guarded(async () => { data = await request('/models/me/models', 'PUT', { revision: data.revision, connections, entries: data.entries }); });
    pending.set(id, connectionId);
    return { id, connectionId };
  }
  const adapter = {
    loadConfig: async () => { await read(); return { provider: '', role_assignments: {}, roster: rows() }; },
    // The model table's health poll reads fresh health without changing `data` or its revision.
    refreshHealth: async () => {
      const fresh = await request('/models/me/models');
      return Object.entries(fresh?.health || {}).map(([entry_id, health]) => ({ entry_id, health }));
    },
    checkModelHealth: entryId => request('/models/health/check', 'POST', { entry_id: entryId }),
    clearModelHealth: entryId => request('/models/health/clear', 'POST', { entry_id: entryId }),
    loadPresets: providerPresets,
    saveRoster: save,
    fetchModels: async ({ provider, api_key, entry_id, ...own }) => {
      const connectionId = data?.entries[entry_id]?.connection_id || pending.get(entry_id);
      if (!api_key?.trim() && connectionId && stored(connectionId)) {
        try { return await request(path(connectionId) + '/discover', 'POST', {}); }
        catch (error) { return { models: await previewModels(provider), preview: true, preview_message: error.message }; }
      }
      if (provider === 'openai_subscription' || !api_key?.trim() && (await providerPresets())[provider]?.models?.length)
        return { models: await previewModels(provider), preview: true };
      return request('/models/discovery', 'POST', { provider, api_key, ...customPart({ provider, ...own }) });
    },
    fetchModelInfo: async (model, provider) => {
      const m = (await providerPresets())[provider]?.models.find(row => row.id === model);
      return m ? { ...(m.context ? { context: m.context } : {}), ...(m.max_output ? { max_output: m.max_output } : {}) } : {};
    },
    fetchModelUsage: async () => null,
    testProvider: input => request('/models/providers/test', 'POST', input),
    // A connection's own stored key (the row's "Remove credential" button).
    canDeleteConnectionKey: p => !!p.connection_id && !isBridge(p.provider) && p.provider !== 'openai_subscription',
    deleteConnectionKey: async p => { await guarded(() => request(path(p.connection_id) + '/key', 'DELETE')); await read(); p.credential_configured = false; },
    // Named API keys (the Saved key row) live in the caller's own vault; values come back only to them.
    listCredentials: () => request('/models/me/credentials'),
    loadCredential: label => request('/models/me/credentials/load', 'POST', { label }),
    saveCredential: input => request('/models/me/credentials', 'PUT', input),
    deleteCredential: label => request('/models/me/credentials', 'DELETE', { label }),
    bridgeClients: () => request('/models/bridge/clients'),
    pairBridge: () => request('/models/bridge/pairing', 'POST'),
    revokeBridgeClient: id => request('/models/bridge/clients/' + encodeURIComponent(id), 'DELETE'),
    // The table's subscription control speaks reference paths; map them to the /me routes.
    subscriptionRequest: async (rowPath, options = {}) => {
      const url = new URL(rowPath, location.origin), entryId = url.searchParams.get('entry_id');
      try {
        if (url.pathname.endsWith('/model-credentials/validate')) {
          const { provider, api_key, ...own } = JSON.parse(options.body || '{}');
          await request('/models/discovery', 'POST', { provider, api_key, ...customPart({ provider, ...own }) }); return json({ validated: true });
        }
        if (url.pathname.endsWith('/login/start')) {
          const { id, connectionId } = await connectionFor(entryId);
          const auth = await guarded(() => request(path(connectionId) + '/authorization', 'POST'));
          await read(); return json({ ...auth, entry_id: id });
        }
        const connectionId = data.entries[entryId]?.connection_id || pending.get(entryId);
        if (url.pathname.endsWith('/login/reset')) {
          if (connectionId) await guarded(() => request(path(connectionId) + '/authorization/reset', 'POST'));
          return json({ reset: true });
        }
        if (url.pathname.endsWith('/auth/status')) {
          if (!connectionId) return json({ chatgpt_authorized: false });
          await read(); return json({ chatgpt_authorized: stored(connectionId), account: { email: '' } });
        }
      } catch (error) { return json({ detail: error.message || 'Request failed' }, error.status || 400); }
      return json({ detail: 'Not available on My models' }, 501);
    },
  };
  return { adapter, reload: read };
}
