// Asset version for the web/ UI (used for the chat partial in chat/chat.js). Source keeps the
// placeholder 'dev'; when the broker freezes a release it sets this to a hash of every web/
// file and each ?v= stamp in index.html and embed/embed.html to that file's content hash
// (build-service/README.md, "Web cache stamps"). Never bump it by hand.

export const WEB_ASSET_VERSION = 'dev';
