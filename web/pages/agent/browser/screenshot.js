// The picture of a page that the agent takes for itself and for the chat (docs/browser-page.md, "A picture of
// the page"): what it may show, and how it is made small enough to send. The small ones of the card are picture.js.
import { secretIn } from './picture.js';

/** Why no picture is taken; `kind` as in agent.js `refuse`. */
const refuse = (text) => Object.assign(new Error(text), { kind: 'page_no_picture' });
/** With everything ignored by screen readers too: only then does the engine name the right frame for each place. */
const TREE = { maxNodes: 50_000, includeText: false, includeIgnored: true, includeFrames: true };
const COVER = '#8a8a8a';
// The server takes 200 KB of JSON at most (relay/src/work.rs), with the addresses and dialogs beside the picture; the
// steps of the extension (core.js SHOT_STEPS) and two more.
const MOST = 150_000;
const TALLEST = 4096;
const STEPS = [[1280, 'image/png'], [1280, 'image/jpeg', 0.8], [1280, 'image/jpeg', 0.6], [960, 'image/jpeg', 0.6], [640, 'image/jpeg', 0.6], [480, 'image/jpeg', 0.5], [320, 'image/jpeg', 0.4]];
const SECRET = 'No picture was taken: a password, code or card field on this page is filled in (perhaps one that is hidden now) or was turned into plain letters, or the person typed something for you there. Use read; pictures work again once another page is open.';
const UNSURE = 'No picture was taken: this page shows a part from a website that is not allowed, and it could not be covered for certain. Use read.';
const UNASKED = 'No picture was taken: the page is too busy or too large to check it for passwords first. Try once more in a moment, or use read.';

// A password a page shows in plain letters is an ordinary field to everybody who looks later, so this small script in
// every page says when that happens. Like files.js KEEP_DOWNLOADS it removes its way out before the page's scripts run.
export const REVEALED = '__secretShown';
export const WATCH_SECRETS = `(() => {
  const tell = globalThis.${REVEALED}, I = HTMLInputElement.prototype, E = Element.prototype;
  delete globalThis.${REVEALED};
  const type = Object.getOwnPropertyDescriptor(I, 'type');
  const around = (e, change) => {
    let held = false;
    try { held = type.get.call(e) === 'password'; } catch { /* no input */ }
    const got = change();
    if (held && type.get.call(e) !== 'password') tell('1');
    return got;
  };
  Object.defineProperty(I, 'type', { ...type, set(to) { around(this, () => type.set.call(this, to)); } });
  for (const name of ['setAttribute', 'removeAttribute']) {
    const real = E[name];
    // Only \`type\` matters; pages set others all the time. What is no string is looked at closely, as it can turn into any.
    E[name] = { [name](...given) {
      if (typeof given[0] === 'string' && (given[0].length !== 4 || given[0].toLowerCase() !== 'type')) return real.apply(this, given);
      return around(this, () => real.apply(this, given));
    } }[name];
  }
  // The rarer ways (setAttributeNS, toggleAttribute, the attribute's own value and so on), also in closed parts.
  const seen = new MutationObserver((changes) => {
    for (const { target, oldValue } of changes) {
      if (oldValue?.toLowerCase() === 'password' && target instanceof HTMLInputElement && type.get.call(target) !== 'password') tell('1');
    }
  });
  const look = { attributes: true, attributeFilter: ['type'], attributeOldValue: true, subtree: true };
  seen.observe(document, look);
  const attach = E.attachShadow;
  E.attachShadow = { attachShadow(...given) {
    const part = attach.apply(this, given);
    seen.observe(part, look);
    return part;
  } }.attachShadow;
})()`;

/**
 * The parts of the page of `entry` to cover in a picture, in its own pixels: frames of websites the agent may not see
 * (`allowed(frame)` is false), each with the whole frame around it. Throws when the page holds a secret that is
 * filled in, or something cannot be found out. `isSecret(node, nodes)` says whether a node of the page's tree, in any frame,
 * is a field for a secret, as a read does (agent.js); `entry.revealed`, whether a password field became an
 * ordinary one in any frame (the engine does not say in which).
 */
export function toCover(entry, { allowed, isSecret }) {
  const { tab, main } = entry;
  if (entry.filled || entry.revealed) throw refuse(SECRET);
  const frames = tab.frames();
  const parents = new Map(frames.map(({ id, parent }) => [id, parent]));
  const covered = new Set();
  for (const { id } of frames) {
    if (id === main || allowed(id)) continue;
    let outer = id;
    while (parents.get(outer) !== undefined && parents.get(outer) !== main) outer = parents.get(outer);
    covered.add(outer);
  }
  const under = (id) => { for (let at = id; at !== undefined; at = parents.get(at)) if (covered.has(at)) return true; return false; };
  const shown = frames.map(({ id }) => id).filter((id) => !under(id));
  // Asked in two ways: each frame by itself, as a page cannot look into one of another website, and by the page's tree,
  // which has the closed parts and every kind of text box. The tree leaves frames inside frames out.
  for (const id of shown) {
    const held = secretIn(tab, id);
    if (held !== false) throw refuse(held ? SECRET : UNASKED);
  }
  const { nodes, truncated } = tab.getFullAXTree(TREE);
  if (nodes.some((node) => node.value && shown.includes(node.handle.frame) && isSecret(node, nodes))) throw refuse(SECRET);
  if (truncated) throw refuse(UNASKED);
  const boxes = [];
  for (const { handle, children } of nodes) {
    for (const { frame } of children) {
      if (frame === handle.frame || !covered.delete(frame)) continue;
      if (handle.frame !== main || !/^i?frame$/i.test(tab.nodeState(handle).tagName)) throw refuse(UNSURE);
      const box = tab.nodeBox(handle);
      if (box) boxes.push(box);
    }
  }
  if (covered.size) throw refuse(UNSURE);
  return boxes;
}

/**
 * The picture `make(before)` gives, with what `covers()` says covered. The page may change while it is made, so that is
 * asked right before and after; while a part to cover moves, its place in the picture is not known.
 */
export async function photographed(make, covers) {
  for (let tries = 0; tries < 5; tries++) {
    let before;
    const { image, scale } = await make(() => { before = covers(); });
    const after = covers();
    if (JSON.stringify(before) === JSON.stringify(after)) return develop(image, after, scale);
  }
  throw refuse(UNSURE);
}

/** `image` (ImageData) with `boxes` covered, `scale` image pixels to one of theirs: { image, mime, width, height }, in base64. */
export async function develop(image, boxes, scale) {
  const whole = new OffscreenCanvas(image.width, image.height);
  const paint = whole.getContext('2d', { alpha: false });
  paint.putImageData(image, 0, 0);
  paint.fillStyle = COVER;
  for (const { x, y, width, height } of boxes) {
    const [left, top] = [Math.floor(x * scale) - 1, Math.floor(y * scale) - 1];
    paint.fillRect(left, top, Math.ceil((x + width) * scale) + 1 - left, Math.ceil((y + height) * scale) + 1 - top);
  }
  for (const [widest, type, quality] of STEPS) {
    const by = Math.min(1, widest / image.width, TALLEST / image.height);
    const small = new OffscreenCanvas(Math.max(1, Math.round(image.width * by)), Math.max(1, Math.round(image.height * by)));
    small.getContext('2d', { alpha: false }).drawImage(whole, 0, 0, small.width, small.height);
    const [, data] = new FileReaderSync().readAsDataURL(await small.convertToBlob({ type, quality })).split(',');
    if (data.length <= MOST) return { image: data, mime: type, width: small.width, height: small.height };
  }
  throw refuse('The picture of the page is too large to send, even made smaller. Use read.');
}
