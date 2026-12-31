# tinybrowser

The JavaScript half of [`@tinybrowser/wasm`](https://www.npmjs.com/package/@tinybrowser/wasm) 0.0.28
(MIT; `LICENSE`, `NOTICE` and `CREDITS.md` are the package's own), the engine of the browser on an
agent's Browser page (`docs/browser-page.md`). The WebAssembly half and the fonts are too large for this
folder: the server fetches the same version (`crates/modules/browser/relay/src/engine.rs`).

`engine.js` exports `createTinyBrowser` and `instantiate`. To make it for another version:

```bash
npm install @tinybrowser/wasm@VERSION @effect/platform-node effect esbuild
echo "export {createTinyBrowser} from '@tinybrowser/wasm/promise'; export {instantiate} from '@tinybrowser/wasm/instantiate';" > entry.js
npx esbuild entry.js --bundle --format=esm --target=es2022 --minify --legal-comments=none \
  '--external:node:*' '--external:@effect/platform-node*' \
  "--banner:js=/*! tinybrowser VERSION | MIT | see LICENSE and NOTICE in this folder */" --outfile=engine.js
```

Then change the version in `web/vendor/package-lock.json` and the paths, sizes and fingerprints in
`engine.rs`, in the same release.
