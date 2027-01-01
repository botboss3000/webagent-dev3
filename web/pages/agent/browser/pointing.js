// The worker's half of pointing at something on a website (docs/browser-page.md, "Pointing at
// something"): which element is meant, where it is, what is told about it, and finding it again.
// What stands in a field is never told, so no password, code or card number is.

const MAX_UP = 40;
const TEXT = 1500;
const clean = (text, most) => String(text ?? '').replace(/\s+/g, ' ').trim().slice(0, most);
const idOf = ({ frame, node }) => `${frame} ${node}`;
/** Roles that say nothing by themselves: what is around them is meant when they are inside a line of text. */
const PLAIN = /^(StaticText|InlineTextBox|text|LineBreak|none|presentation)$/i;
const FIELDS = 'input, textarea, select, [contenteditable]';

/** `agent` is agent.js, `active()` the tab that shows, `touched()` tells that the person is at work. */
export function createPointing({ agent, active, touched }) {
  /** What was pressed last: { entry, handle }. */
  let picked = null;

  const above = (tab, handle) => { try { return tab.getPartialAXTree(handle).parent ?? null; } catch { return null; } };

  /** The control at a point, or what is written or shown there when it is in none. */
  function at(entry, x, y) {
    const { tab } = entry;
    const hit = tab.hitTest(x, y);
    if (!hit) return null;
    let plain = null;
    for (let handle = hit, up = 0; handle && up < MAX_UP; handle = above(tab, handle), up++) {
      const { role, ignored } = tab.getPartialAXTree(handle);
      if (agent.isControl(role)) return handle;
      if (!plain && !ignored && !PLAIN.test(role) && tab.nodeState(handle).tagName) plain = handle;
    }
    return plain ?? hit;
  }

  /** Where an element is in the picture; one inside frames counts from its own frame. */
  function boxOf(entry, handle) {
    const { tab } = entry;
    const box = tab.nodeBox(handle);
    if (!box) return null;
    let { x, y } = box;
    let { frame } = handle;
    for (let item = above(tab, handle), up = 0; item && up < 200 && frame !== entry.main; item = above(tab, item), up++) {
      if (item.frame === frame) continue;
      const host = tab.nodeBox(item);
      x += host?.x ?? 0;
      y += host?.y ?? 0;
      ({ frame } = item);
    }
    return { x, y, width: box.width, height: box.height };
  }

  /** { role, name, text } of an element, without what stands in its fields. */
  function about(entry, handle) {
    const { tab } = entry;
    const { role, name } = tab.getPartialAXTree(handle);
    const fields = tab.querySelectorAll(FIELDS, handle);
    const { tagName, editable } = tab.nodeState(handle);
    const own = editable || /^(input|textarea|select)$/i.test(tagName);
    const left = new Set(fields.map(idOf));
    const { nodes, root } = tab.getFullAXTree({ root: handle, maxNodes: 600, includeText: true, includeIgnored: false, includeFrames: false });
    const byId = new Map(nodes.map((item) => [idOf(item.handle), item]));
    const words = [];
    const walk = (item) => {
      if (!item || left.has(idOf(item.handle)) || agent.isEditor(item.role)) return;
      if (/text$/i.test(item.role)) { words.push(item.name || ''); return; }
      for (const child of item.children) walk(byId.get(idOf(child)));
    };
    if (root && !own) walk(byId.get(idOf(root)));
    // An element around a field, or a link in an editor, can be named after what was typed there.
    const called = fields.length || (editable && !agent.isEditor(role)) ? '' : clean(name, 200);
    const text = clean(words.join(' '), TEXT);
    return { role, name: called, text: text === called ? '' : text };
  }

  function scrolled(entry) {
    try {
      const [x, y] = JSON.parse(entry.tab.evaluate('JSON.stringify([scrollX, scrollY])', { timeoutMs: 300 })).map(Number);
      return { x: x || 0, y: y || 0 };
    } catch { return { x: 0, y: 0 }; }
  }
  function placeOf(entry, box) {
    const by = scrolled(entry);
    return { x: Math.round(box.x + by.x), y: Math.round(box.y + by.y) };
  }

  const open = () => {
    const entry = active();
    return entry && !entry.asleep && !entry.kept && !entry.tab.isDisposed() && /^https?:/.test(entry.tab.url()) ? entry : null;
  };

  return {
    /** The element at a point: { box, element }, for the outline; null where there is none. */
    point({ x, y }) {
      const entry = open();
      const handle = entry && at(entry, x, y);
      const box = handle && boxOf(entry, handle);
      if (!box) return null;
      touched();
      return { box, element: about(entry, handle) };
    },

    /** The element is chosen: { chat, box, element } with what the agent is told; `chat` is the tab's. */
    pick({ x, y }) {
      const entry = open();
      const handle = entry && at(entry, x, y);
      const box = handle && boxOf(entry, handle);
      if (!box) return null;
      touched();
      picked = { entry, handle };
      const { tab, url, title } = agent.about(entry);
      const ref = agent.numberOf(entry, handle);
      const what = about(entry, handle);
      return { chat: entry.chat, box, element: { url, title: clean(title, 200), ...what, position: placeOf(entry, box), tab, ...(ref ? { ref } : {}) } };
    },

    /** Where the chosen element is now; null when it is gone or another tab shows. */
    picked() {
      if (!picked || picked.entry !== open()) return null;
      touched();
      try { return boxOf(picked.entry, picked.handle); } catch { return null; }
    },

    drop() { picked = null; },

    /** The tab of the chosen element, or undefined. */
    chosen: () => picked?.entry,

    /** Looks for an element told earlier and brings it into view; its place, or null when it is not there. */
    find({ role, name, text = '', position, ref }) {
      const entry = open();
      if (!entry) return null;
      const { tab } = entry;
      const same = (handle) => {
        try { const now = about(entry, handle); return now.role === role && now.name === name && (Boolean(name) || now.text === text); } catch { return false; }
      };
      const numbered = entry.refs.get(ref);
      let found = numbered && same(numbered) ? numbered : null;
      if (!found) {
        const { nodes } = tab.getFullAXTree({ maxNodes: 6000, includeText: true, includeIgnored: false, includeFrames: true });
        const far = (handle) => {
          const box = boxOf(entry, handle);
          if (!box) return Infinity;
          const now = placeOf(entry, box);
          return Math.abs(now.x - (position?.x ?? 0)) + Math.abs(now.y - (position?.y ?? 0));
        };
        // Names repeat in lists ("Add to cart"): the one nearest to where it was is meant.
        found = nodes.filter((item) => item.role === role && (!name || clean(item.name, 200) === name)).slice(0, 200)
          .map(({ handle }) => ({ handle, far: far(handle) })).sort((a, b) => a.far - b.far).slice(0, 40)
          .find(({ handle }) => same(handle))?.handle;
      }
      if (!found) return null;
      touched();
      tab.scrollIntoView(found);
      picked = { entry, handle: found };
      return boxOf(entry, found);
    },
  };
}
