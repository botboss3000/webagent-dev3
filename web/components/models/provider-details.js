'use strict';
// Provider details for the model table (model-table.js): the provider accounts a model runs on, shown
// in a tooltip from the provider name in the model's expanded row. A bridge route on a paired computer
// is one account and shows the limits its client last reported (status, % used per window, reset
// times); other providers do not report limits yet.
import { limitsText } from '../../chat/core/activity.js';

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const ago = (at) => {
  const minutes = Math.max(0, Math.round((Date.now() / 1000 - at) / 60));
  return minutes < 1 ? 'just now' : minutes < 60 ? minutes + ' min ago' : minutes < 1440 ? Math.round(minutes / 60) + ' h ago'
    : Math.round(minutes / 1440) + ' d ago';
};

/** The provider accounts a model ({provider, bridge_route, bridge_clients}) runs on among the paired
 * computers ({id, name, routes: [{id, provider, limits}]}), each {key, bridge, place, limits}. A bridge
 * model not pinned to a computer runs on every computer with a matching route. */
export function modelAccounts(model, clients = []) {
  if (!String(model.provider || '').endsWith('_bridge')) return [{ key: 'provider:' + model.provider, bridge: false, limits: null }];
  const picked = (model.bridge_clients || []).filter(Boolean);
  const accounts = [];
  for (const client of clients) {
    if (picked.length && !picked.includes(client.id)) continue;
    const route = (client.routes || []).find((r) => r.provider === model.provider
      && (!model.bridge_route || r.id === model.bridge_route));
    if (route) {
      accounts.push({ key: 'route:' + client.id + ':' + route.id, bridge: true,
        place: (client.name || 'Paired computer') + ' · route ' + route.id, limits: route.limits || null });
    }
  }
  return accounts.length ? accounts
    : [{ key: 'bridge:' + model.provider, bridge: true, place: 'Paired computer not shown here', limits: null }];
}

/** Whether every account the model runs on reports it is over its usage limit. */
export const overLimit = (accounts) => accounts.length > 0 && accounts.every((a) => a.limits?.status === 'over');

/** The tooltip's markup: the provider name, then per account its computer and route, its limits with
 * when they were reported, and the names of the other models on it (`others(key)`). */
export function providerTipHtml(name, accounts, others = () => []) {
  const parts = ['<div class="ac-provider-tip-name">' + esc(name) + '</div>'];
  for (const account of accounts) {
    const lines = [];
    if (account.place) lines.push('<div class="ac-provider-tip-place">' + esc(account.place) + '</div>');
    const limits = account.limits;
    if (!limits) lines.push('<div class="ac-provider-tip-muted">Limits not reported by this provider yet</div>');
    else {
      const text = limitsText(limits, { long: true });
      for (const line of text.length ? text : ['Within its limits']) {
        lines.push('<div' + (limits.status === 'over' ? ' class="ac-provider-tip-over"' : '') + '>' + esc(line) + '</div>');
      }
      if (limits.updated) lines.push('<div class="ac-provider-tip-muted">Reported ' + esc(ago(limits.updated)) + '</div>');
    }
    const names = others(account.key);
    if (names.length) {
      lines.push('<div class="ac-provider-tip-muted">' + (account.bridge ? 'Also on this account: ' : 'Also from this provider: ')
        + esc(names.join(', ')) + '</div>');
    }
    parts.push('<div class="ac-provider-tip-account">' + lines.join('') + '</div>');
  }
  return parts.join('');
}
