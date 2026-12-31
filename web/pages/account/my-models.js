'use strict';
// My models (Manage account): the signed-in user's own models and paired bridge computers, in the
// shared model table. Agents this user owns pick from these and from the Model Catalog.
import { mountModelTable } from '../../components/models/model-table.js';
import { createMyModelsAdapter } from '../../components/models/my-models-adapter.js';
import { help, node } from '../shared/account-parts.js';

export function mountMyModels(host, request) {
  let disposed = false;
  for (const href of ['/web/components/models/models-base.css', '/web/components/models/reference.css']) {
    const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = href; host.append(link);
  }
  const tableHost = node('div');
  host.append(help('Models from your own keys, sign-ins and paired computers. Agents you own can use them.'), tableHost);
  let table = null;
  // A save refused as stale reloads the list; the table then shows the plain 409 message.
  const { adapter } = createMyModelsAdapter(request, { onReloaded: () => { if (!disposed) table?.reload(); } });
  // catalogOnly: no roles or aliases here, they belong to each agent's Model page.
  table = mountModelTable(tableHost, { adapter, catalogOnly: true, inlineCatalogAdd: true, addToggle: true, manualModelEntry: true,
    cardText: { savedTitle: '' },
    fetchFn: async () => new Response('{}', { status: 501 }) });
  return () => { if (disposed) return; disposed = true; table.destroy(); host.replaceChildren(); };
}
