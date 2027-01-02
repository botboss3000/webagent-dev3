// Page triggers inside the widget page (docs/widget-triggers.md). The website sends an event
// name and data; the agent owner's rules (from the descriptor) decide which events become
// suggestions, with which text and for how long. Only declared fields are kept, each bounded, so
// a forged event can only produce text the owner wrote. Pure functions plus a small store over
// the browser storages, so the rules can be tested without a page.

/** Suggestions kept at once; the newest ones show first. */
export const MAX_SUGGESTIONS = 8;
const NAME = /^[a-z0-9_.-]{1,64}$/;

/** The declared fields of `rule` taken from page `data`: text trimmed of control characters
 * and cut to its length, numbers finite. Returns null when a field the template uses is
 * missing. */
export function fieldValues(rule, data) {
  const values = {};
  const source = data && typeof data === 'object' ? data : {};
  for (const field of rule.fields || []) {
    const raw = source[field.name];
    if (raw === undefined || raw === null || raw === '') continue;
    if (field.kind === 'number') {
      const number = Number(raw);
      if (Number.isFinite(number)) values[field.name] = number;
    } else {
      values[field.name] = String(raw).replace(/[\u0000-\u001f\u007f]/g, ' ').trim().slice(0, field.max_length || 64);
    }
  }
  for (const name of placeholders(rule.template)) if (!(name in values)) return null;
  return values;
}

/** The field names `{{ name }}` placeholders in `template` refer to. */
export function placeholders(template) {
  return [...String(template || '').matchAll(/\{\{\s*([^}]*?)\s*\}\}/g)].map((match) => match[1]);
}

/** `template` with each placeholder replaced by its value. */
export function fill(template, values) {
  return String(template).replace(/\{\{\s*([^}]*?)\s*\}\}/g, (_, name) => String(values[name] ?? ''));
}

/** When a suggestion of `rule` made at `now` (ms) stops showing; a `page` or `visit` one never
 * expires by time (its storage ends it). A number, so it survives JSON. */
export function expiry(rule, now) {
  if (rule.lifetime === 'days') return now + (rule.days || 1) * 86_400_000;
  return Number.MAX_SAFE_INTEGER;
}

/** The suggestions `event` with `data` produces under `rules`, given the visitor's fire `history`
 * ({ruleId: lastFiredMs}) at `now`. Each carries its rule id, text and expiry. */
export function suggestionsFor(rules, event, data, history, now) {
  if (typeof event !== 'string' || !NAME.test(event)) return [];
  const made = [];
  for (const rule of rules || []) {
    if (rule.event !== event) continue;
    const last = history?.[rule.id];
    if (last !== undefined && rule.once_per_visitor) continue;
    if (last !== undefined && rule.cooldown_seconds && now - last < rule.cooldown_seconds * 1000) continue;
    const values = fieldValues(rule, data);
    if (!values) continue;
    made.push({
      id: rule.id, text: fill(rule.template, values),
      lifetime: rule.lifetime || 'visit', at: now, expires: expiry(rule, now),
    });
  }
  return made;
}

/** `list` with `items` added: a newer suggestion of the same rule replaces the older one, expired
 * ones go, the newest `MAX_SUGGESTIONS` stay, newest first. */
export function merge(list, items, now) {
  const byRule = new Map();
  for (const item of [...(list || []), ...items]) {
    if (item.expires <= now) continue;
    const kept = byRule.get(item.id);
    if (!kept || kept.at <= item.at) byRule.set(item.id, item);
  }
  return [...byRule.values()].sort((a, b) => b.at - a.at).slice(0, MAX_SUGGESTIONS);
}

/** Suggestions and fire history for one agent across the three lifetimes: `page` in memory,
 * `visit` in sessionStorage, `days` in localStorage. Storage may be unavailable (private
 * windows, blocked site data); then everything lives for the page. */
export function createSuggestionStore(agentId, { session = globalThis.sessionStorage, local = globalThis.localStorage, clock = () => Date.now() } = {}) {
  const keys = { visit: `webagent.widget.suggestions:${agentId}`, days: `webagent.widget.suggestions.kept:${agentId}`, history: `webagent.widget.triggers.fired:${agentId}` };
  const read = (storage, key, fallback) => { try { const value = JSON.parse(storage?.getItem(key) || 'null'); return value ?? fallback; } catch { return fallback; } };
  const write = (storage, key, value) => { try { storage?.setItem(key, JSON.stringify(value)); } catch { /* storage blocked: page only */ } };
  let list = merge([...read(session, keys.visit, []), ...read(local, keys.days, [])], [], clock());
  const history = read(local, keys.history, {});
  const save = () => {
    write(session, keys.visit, list.filter((item) => item.lifetime === 'visit'));
    write(local, keys.days, list.filter((item) => item.lifetime === 'days'));
  };
  return {
    /** The current suggestions, newest first. */
    list() { list = merge(list, [], clock()); return list.slice(); },
    /** Add what `event` with `data` produces under `rules`; returns the new suggestions. */
    fire(rules, event, data) {
      const now = clock();
      const made = suggestionsFor(rules, event, data, history, now);
      if (!made.length) return [];
      for (const item of made) history[item.id] = now;
      write(local, keys.history, history);
      list = merge(list, made, now);
      save();
      return made;
    },
    /** Nothing is kept of this visitor. */
    forget() {
      list = [];
      for (const [storage, key] of [[session, keys.visit], [local, keys.days], [local, keys.history]]) try { storage?.removeItem(key); } catch { /* storage blocked: page only */ }
    },
    /** Remove and return the suggestion of rule `id` (undefined when none). */
    take(id) {
      const item = list.find((entry) => entry.id === id);
      list = list.filter((entry) => entry.id !== id);
      save();
      return item;
    },
  };
}
