'use strict';
// No imports, so node tests can load it.

// A tool's repeat-guard counts in one phrase, or '' when it has none.
export function repeatText(counts) {
  const said = [['held', counts?.held], ['approved', counts?.approved], ['declined', counts?.declined], ['expired', counts?.expired], ['low-risk', counts?.low]]
    .filter(([, count]) => count > 0).map(([word, count]) => count + ' ' + word);
  return said.length ? 'repeats: ' + said.join(', ') : '';
}
