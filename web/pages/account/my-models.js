'use strict';
// Account > My models: the signed-in user's own models and paired bridge computers, in the
// shared model table. Agents this user owns pick from these and from the Model Catalog.
import { mountModelTable } from '../../components/models/model-table.js';
import { catalogCapabilityFlags } from '../../components/models/v3-adapter.js';

export function mountMyModels(host, request) {
  let disposed = false;
  for (const href of ['/web/components/models/models-base.css', '/web/components/models/reference.css']) {
    const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = href; host.append(link);
  }
  const title = document.createElement('h2'); title.className = 'account-section-title'; title.textContent = 'My models';
  const hint = document.createElement('p'); hint.className = 'account-pref-desc';
  hint.textContent = 'Your own models and the computers you paired for bridge models. Agents you own can use them.';
  const tableHost = document.createElement('div');
  host.append(title, hint, tableHost);
  const adapter = {
    loadPresets: async () => {
      const { providers } = await request('/models/providers');
      return Object.fromEntries(providers.map(p => [p.provider, { name: p.name, base_url: p.base_url, validated: p.validated }]));
    },
    loadConfig: async () => {
      const data = await request('/models/me/catalog');
      return { provider: '', role_assignments: {}, roster: (data.entries || []).map(e => ({
        entry_id: e.id, provider: e.transport, model: e.upstream_model, display_name: data.aliases?.[e.id] || e.display_name,
        api_key: '', catalog_origin: 'byo', ...catalogCapabilityFlags(e.capabilities, e.transport) })) };
    },
    saveRoster: async () => { throw Error('Saving models here is not available yet'); },
    fetchModelUsage: async () => null,
    bridgeClients: () => request('/models/bridge/clients'),
    pairBridge: () => request('/models/bridge/pairing', 'POST'),
    revokeBridgeClient: id => request('/models/bridge/clients/' + encodeURIComponent(id), 'DELETE'),
  };
  const table = mountModelTable(tableHost, { adapter, catalogReadOnly: true,
    fetchFn: async () => new Response('{}', { status: 501 }) });
  return () => { if (disposed) return; disposed = true; table.destroy(); host.replaceChildren(); };
}
