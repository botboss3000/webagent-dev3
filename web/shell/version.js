// Asset version for the web/ UI (used for the chat partial in chat/chat.js). Source keeps the
// placeholder 'dev'; when the broker freezes a release it sets this to a hash of every web/
// file and each ?v= stamp in index.html and embed/embed.html to that file's content hash
// (build-service/README.md, "Web cache stamps"). Never bump it by hand.

export const WEB_ASSET_VERSION = 'dev';

// A module URL built at run time, with the release stamp the release gives every import
// path it can read (release.stamp_web_assets), so both load the same module once.
export function stampedModule(url) {
  return WEB_ASSET_VERSION === 'dev' ? url : `${url}?v=${WEB_ASSET_VERSION}`;
}
