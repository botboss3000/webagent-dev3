/** What the model forms need of each provider's settings file, by provider id. `rows` is the answer
 * of `GET /models/providers`. */
export const providerPresets = rows => Object.fromEntries(rows.map(row => [row.provider, {
  name: row.name, base_url: row.base_url, models: row.models || [],
  efforts: row.efforts || [], default_effort: row.default_effort || '',
  // No test of it ever passed; it can be used all the same.
  untested: row.untested === true,
  // `"listed": false` in its file: only models already saved keep using it.
  listed: row.listed !== false,
  // Its settings file can't be used, so nothing new can be added.
  broken: !!row.error,
  // The Test button works for the providers a settings file describes.
  testable: !!row.api_style && !row.error,
}]));

/** The provider choice for an address of the person's own. It has no settings file: the address and
 * format are kept with their key. */
export const CUSTOM = { name: 'Custom', base_url: '', models: [], efforts: [], default_effort: '', testable: true };

/** The part of a request that describes the person's own provider; nothing for other providers, or
 * for a new key alone, which keeps the address of the key it replaces. */
export const customPart = row => (row.provider === 'custom' && row.api_style
  ? { custom: { base_url: row.base_url, api_style: row.api_style } } : {});

/** Throws when the address of the person's own provider can't be saved. The server checks it again;
 * here it is checked before the model is saved, which happens ahead of its key. */
export function requireAddress(row) {
  if (row.provider !== 'custom' || !row.api_style) return;
  const url = URL.canParse(row.base_url || '') ? new URL(row.base_url) : null;
  const named = url && /\.[a-z][^.]*\.?$/i.test(url.hostname) && !/\.(localhost|local|internal)\.?$/i.test(url.hostname);
  if (!named || url.protocol !== 'https:' || url.username || url.password || /[?#]/.test(row.base_url) || row.base_url.length > 200) {
    throw Error('Use a public HTTPS base URL with a name, such as https://api.example.com/v1');
  }
}

/** Throws when a new model of `preset` can't be saved. */
export function requireUsable(preset) {
  if (preset.broken) throw Error(`The settings file of ${preset.name} can't be used`);
}

/** The provider's name in a list of choices. */
export const optionText = preset => preset.name + (preset.untested ? ' (Not tested)' : '');
