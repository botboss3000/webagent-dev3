// Packages one browser's build on disk: node build.mjs chrome|firefox OUT_DIR writes the
// unpacked folder OUT_DIR/<browser>/ and its archive beside it (the same bytes the install page
// zips), for loading by hand or for store signing.
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {BUILDS, packed} from './builds.js';
import {zip} from './zip.js';

const [browser, out] = process.argv.slice(2);
const build = BUILDS[browser];
if (!build || !out) {
  console.error('usage: node build.mjs chrome|firefox OUT_DIR');
  process.exit(2);
}
const folder = join(out, browser);
mkdirSync(folder, {recursive: true});
const files = Object.entries(build.files).map(([name, source]) => {
  const bytes = packed(source, new Uint8Array(readFileSync(new URL(source, import.meta.url))));
  writeFileSync(join(folder, name), bytes);
  return {name: build.folder + name, bytes};
});
writeFileSync(join(out, build.archive), zip(files));
console.log(join(out, build.archive));
