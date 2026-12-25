// The only picture links the app paints: one kept with an agent, or one shipped with the app
// (link_ok in crates/modules/webapp/src/chat_images.rs). The pattern leaves nothing to escape in CSS.
const LINK = /^\/(?:chat-images\/[\w-]{1,128}\/[0-9a-f]{32}|web\/chat-images\/[\w-]{1,64})\.(?:png|jpg|webp|gif|avif|svg)$/;

/** `src` when it is a picture this app keeps, else ''. */
export const pictureLink = (src) => (typeof src === 'string' && LINK.test(src) ? src : '');
