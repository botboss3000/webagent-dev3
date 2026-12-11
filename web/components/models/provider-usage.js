'use strict';
// Provider Usage Stats card (Model Catalog, My models, agent Model page): one row per provider
// account the page's models use. A bridge route on a paired computer is one account and shows the
// limits its client last reported (status, % used per window, reset times); other providers do not
// report limits yet. Each row opens to its models with WebAgent's own token figures.
import { limitsText } from '../../chat/core/activity.js';

const NAMES = {
  claude_bridge: 'Claude Code', codex_bridge: 'Codex', opencode_bridge: 'OpenCode', copilot_bridge: 'Copilot',
  gemini_bridge: 'Gemini CLI', grok_bridge: 'Grok', antigravity_bridge: 'Antigravity', muse_bridge: 'Muse',
  openai_subscription: 'ChatGPT subscription', openai_api: 'ChatGPT API', anthropic_api: 'Claude API', deepseek: 'DeepSeek', openrouter: 'OpenRouter',
  gemini: 'Gemini API', groq: 'Groq', together: 'Together', mistral: 'Mistral', fireworks: 'Fireworks', xai: 'Grok API',
  perplexity: 'Perplexity', deepinfra: 'DeepInfra', local: 'Local models', abacus: 'Abacus', typesafe: 'Typesafe',
};
const providerName = (provider) => NAMES[provider] || String(provider || 'Unknown provider');
const count = (n) => (n >= 1e6 ? (n / 1e6).toFixed(1) + 'M' : n >= 1000 ? (n / 1000).toFixed(1) + 'k' : String(n || 0));
const ago = (at) => {
  const minutes = Math.max(0, Math.round((Date.now() / 1000 - at) / 60));
  return minutes < 1 ? 'just now' : minutes < 60 ? minutes + ' min ago' : minutes < 1440 ? Math.round(minutes / 60) + ' h ago'
    : Math.round(minutes / 1440) + ' d ago';
};

/** Rows of the card from the page's models ({entry_id, display_name, model, provider, bridge_route,
 * bridge_clients}) and paired computers ({id, name, routes: [{id, provider, limits}]}): one row per
 * bridge route the models use, then one per other provider. */
export function providerRows(models, clients = []) {
  const rows = new Map();
  const add = (key, row, model) => {
    if (!rows.has(key)) rows.set(key, { ...row, models: [] });
    rows.get(key).models.push(model);
  };
  for (const model of models) {
    if (!String(model.provider || '').endsWith('_bridge')) {
      add('provider:' + model.provider, { title: providerName(model.provider), limits: null }, model);
      continue;
    }
    const picked = (model.bridge_clients || []).filter(Boolean);
    let placed = false;
    for (const client of clients) {
      if (picked.length && !picked.includes(client.id)) continue;
      const route = (client.routes || []).find((r) => r.provider === model.provider
        && (!model.bridge_route || r.id === model.bridge_route));
      if (!route) continue;
      add('route:' + client.id + ':' + route.id, { title: providerName(model.provider), subtitle: (client.name || 'Paired computer')
        + ' · route ' + route.id, limits: route.limits || null, bridge: true }, model);
      placed = true;
    }
    if (!placed) add('bridge:' + model.provider, { title: providerName(model.provider), subtitle: 'Paired computer not shown here',
      limits: null, bridge: true }, model);
  }
  return [...rows.values()];
}

/** A model catalog entry ({id, transport or connection_id, upstream_model, display_name, bridge_client(s),
 * bridge_route}) as the card's model shape; an agent or account catalog keeps the transport on the
 * entry's connection. */
export const entryModel = (e, connections = {}) => ({ entry_id: e.id, display_name: e.display_name, model: e.upstream_model,
  provider: e.transport || connections[e.connection_id]?.transport, bridge_route: e.bridge_route || '',
  bridge_clients: e.bridge_clients || (e.bridge_client ? [e.bridge_client] : []) });

/** Tokens per upstream model over the last `days` days from a usage analytics response. */
export function recentTokens(analytics, days = 7) {
  const since = new Date(Date.now() - days * 864e5).toISOString().slice(0, 10);
  const totals = {};
  for (const day of analytics?.days || []) {
    if (day.date < since) continue;
    for (const [model, value] of Object.entries(day.models || {})) totals[model] = (totals[model] || 0) + (value.usage_tokens || 0);
  }
  return totals;
}

/** Mount the card. `load()` resolves to {models, clients, analytics, note}; `totals(model)` to one
 * model's totals ({total_input_tokens, total_output_tokens}) or null. Returns {reload, destroy}. */
export function mountProviderUsage(host, { load, totals = async () => null, description = '' }) {
  let generation = 0;
  const card = document.createElement('section');
  card.className = 'card provider-usage';
  card.setAttribute('aria-label', 'Provider Usage Stats');
  const head = document.createElement('div');
  head.className = 'card-head provider-usage-head';
  const title = document.createElement('h3');
  title.className = 'card-title';
  title.textContent = 'Provider Usage Stats';
  const refresh = document.createElement('button');
  refresh.type = 'button';
  refresh.className = 'ac-btn ac-btn-sm ac-btn-ghost';
  refresh.textContent = 'Refresh';
  head.append(title, refresh);
  const hint = document.createElement('p');
  hint.className = 'card-hint';
  hint.textContent = description || 'Each provider account your models use: its usage limits where the provider reports them, and each model\'s tokens.';
  const list = document.createElement('div');
  list.className = 'provider-usage-list';
  const note = document.createElement('p');
  note.className = 'card-note';
  note.hidden = true;
  card.append(head, hint, list, note);
  host.replaceChildren(card);

  function limitsBlock(limits) {
    const block = document.createElement('div');
    block.className = 'provider-usage-limits';
    if (!limits) {
      block.textContent = 'Limits not reported by this provider yet';
      block.classList.add('is-muted');
      return block;
    }
    for (const line of limitsText(limits, { long: true })) {
      const row = document.createElement('div');
      row.textContent = line;
      block.append(row);
    }
    if (!block.childElementCount) block.textContent = 'Within its limits';
    if (limits.updated) {
      const when = document.createElement('div');
      when.className = 'provider-usage-updated';
      when.textContent = 'Reported ' + ago(limits.updated);
      block.append(when);
    }
    return block;
  }

  function modelList(row, recent) {
    const table = document.createElement('div');
    table.className = 'provider-usage-models';
    for (const model of row.models) {
      const line = document.createElement('div');
      line.className = 'provider-usage-model';
      const name = document.createElement('span');
      name.className = 'provider-usage-model-name';
      name.textContent = model.display_name || model.model;
      const figures = document.createElement('span');
      figures.className = 'provider-usage-model-figures';
      figures.textContent = recent ? count(recent[model.model] || 0) + ' tokens in 7 days' : '';
      line.append(name, figures);
      table.append(line);
      // Totals since the last usage reset load when the row opens, one request per model.
      void totals(model).then((t) => {
        if (!t || !line.isConnected) return;
        const since = count(t.total_input_tokens || 0) + ' in · ' + count(t.total_output_tokens || 0) + ' out since reset';
        figures.textContent = figures.textContent ? figures.textContent + ' · ' + since : since;
      }).catch(() => {});
    }
    return table;
  }

  async function reload() {
    const mine = ++generation;
    refresh.disabled = true;
    try {
      const { models = [], clients = [], analytics = null, note: text = '' } = await load();
      if (mine !== generation) return;
      const recent = analytics ? recentTokens(analytics) : null;
      const rows = providerRows(models, clients);
      list.replaceChildren();
      if (!rows.length) {
        const empty = document.createElement('p');
        empty.className = 'card-note';
        empty.textContent = 'No models yet.';
        list.append(empty);
      }
      for (const row of rows) {
        const item = document.createElement('details');
        item.className = 'provider-usage-row';
        if (row.limits?.status === 'over') item.classList.add('is-over');
        const summary = document.createElement('summary');
        const label = document.createElement('span');
        label.className = 'provider-usage-label';
        const name = document.createElement('span');
        name.className = 'provider-usage-name';
        name.textContent = row.title;
        label.append(name);
        if (row.subtitle) {
          const sub = document.createElement('span');
          sub.className = 'provider-usage-sub';
          sub.textContent = row.subtitle;
          label.append(sub);
        }
        const status = document.createElement('span');
        status.className = 'provider-usage-status';
        status.textContent = row.limits?.status === 'over' ? 'Over limit'
          : row.limits ? (limitsText(row.limits) || 'Within limits') : row.models.length + (row.models.length === 1 ? ' model' : ' models');
        summary.append(label, status);
        item.append(summary, limitsBlock(row.limits));
        let filled = false;
        item.addEventListener('toggle', () => {
          if (item.open && !filled) { filled = true; item.append(modelList(row, recent)); }
        });
        list.append(item);
      }
      note.hidden = !text;
      note.textContent = text;
    } catch (error) {
      if (mine !== generation) return;
      list.replaceChildren();
      const failed = document.createElement('p');
      failed.className = 'card-note';
      failed.textContent = 'Could not load provider usage: ' + error.message;
      list.append(failed);
    } finally {
      if (mine === generation) refresh.disabled = false;
    }
  }
  refresh.onclick = () => void reload();
  void reload();
  return { reload, destroy: () => { generation++; host.replaceChildren(); } };
}
