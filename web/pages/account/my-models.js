'use strict';
// Account > My models: the signed-in user's own models and paired bridge computers, in the
// shared model table. Agents this user owns pick from these and from the Model Catalog.
import { mountModelTable } from '../../components/models/model-table.js';
import { createMyModelsAdapter } from '../../components/models/my-models-adapter.js';
import { mountProviderUsage, entryModel } from '../../components/models/provider-usage.js';

export function mountMyModels(host, request) {
  let disposed = false;
  for (const href of ['/web/components/models/models-base.css', '/web/components/models/reference.css', '/web/components/models/provider-usage.css']) {
    const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = href; host.append(link);
  }
  const title = document.createElement('h2'); title.className = 'account-section-title'; title.textContent = 'My models';
  const hint = document.createElement('p'); hint.className = 'account-pref-desc';
  hint.textContent = 'Your own models and the computers you paired for bridge models. Agents you own can use them.';
  const usageHost = document.createElement('div');
  const tableHost = document.createElement('div');
  host.append(title, hint, usageHost, tableHost);
  // Your own models' provider accounts. Token figures need an agent, so they are on each agent's Model page.
  mountProviderUsage(usageHost, {
    description: 'Each provider account your own models use, with its usage limits where the provider reports them.',
    load: async () => {
      const [mine, clients] = await Promise.all([request('/models/me/models'), request('/models/bridge/clients').catch(() => ({ clients: [] }))]);
      return { models: Object.values(mine.entries || {}).map((e) => entryModel(e, mine.connections || {})).filter((m) => m.provider),
        clients: clients.clients || [],
        note: 'Token figures per model are on each agent\'s Model page.' };
    },
  });
  let table = null;
  // A save refused as stale reloads the list; the table then shows the plain 409 message.
  const { adapter } = createMyModelsAdapter(request, { onReloaded: () => { if (!disposed) table?.reload(); } });
  // catalogOnly: no roles or aliases here, they belong to each agent's Model page.
  table = mountModelTable(tableHost, { adapter, catalogOnly: true, inlineCatalogAdd: true, manualModelEntry: true,
    cardText: {
      savedTitle: 'Your models',
      saved: 'Models you added with your own keys, sign-ins or paired computers. Open a row to change its name, key or capabilities. Each agent chooses its own roles on its Model page.',
      add: 'Choose a provider and a model, give it a display name, then press + to add it to your models.',
    },
    fetchFn: async () => new Response('{}', { status: 501 }) });
  return () => { if (disposed) return; disposed = true; table.destroy(); host.replaceChildren(); };
}
