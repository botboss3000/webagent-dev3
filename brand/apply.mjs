// After an edit of brand.json or a logo here: node brand/apply.mjs (docs/branding.md).
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
import {render} from './render.mjs';

const web = path => new URL('../web/' + path, import.meta.url);
for (const [path, bytes] of Object.entries(render(name => readFileSync(new URL(name, import.meta.url)), path => readFileSync(web(path))))) {
  if (existsSync(web(path)) && bytes.equals(readFileSync(web(path)))) continue;
  writeFileSync(web(path), bytes);
  console.log('updated web/' + path);
}
