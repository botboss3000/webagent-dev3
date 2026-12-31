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

/** Throws when a new model of `preset` can't be saved. */
export function requireUsable(preset) {
  if (preset.broken) throw Error(`The settings file of ${preset.name} can't be used`);
}

/** The provider's name in a list of choices. */
export const optionText = preset => preset.name + (preset.untested ? ' (Not tested)' : '');
