'use strict';

// A phone's back press is a history pop. A surface that opens in place claims that pop
// instead of letting the browser leave the page, so back closes the surface and the
// page behind it stays where it was.
//
// Ported from legacy shared/history-back/history-back.js. The shell's single popstate
// listener (web/shell/shell.js) asks consumeBack() first; nothing claims a press by
// itself, so a surface opts in only while it is open.

const layers = [];
let selfPops = 0;
let waiting = [];
let answered = false;

/** The shell calls this once its popstate listener is installed. */
export function answerBack() {
  answered = true;
}

/** Whether a page listener answers back presses; a surface outside the shell (the embed widget) leaves back alone. */
export function backAnswered() {
  return answered;
}

/** Claim the next back press for one open surface; the release drops its entry when the surface closes itself. */
export function pushBackHandler(handler) {
  const layer = { handler };
  try {
    history.pushState({ ...history.state, webagentBack: true }, '', location.href);
  } catch {
    // Without history the surface still opens; back simply leaves it.
    return () => {};
  }
  layers.push(layer);
  return () => {
    const at = layers.lastIndexOf(layer);
    // A back press already consumed the entry, so there is nothing left to drop.
    if (at < 0) return;
    layers.splice(at, 1);
    if (history.state && history.state.webagentBack) {
      selfPops += 1;
      history.back();
    }
  };
}

/**
 * Resolves once the browser has dropped the entries of surfaces that closed themselves. history.back()
 * lands later, so opening another page before it does would be undone by it: await this first. Gives up
 * waiting after half a second, for a page where nothing answers back presses.
 */
export function backSettled() {
  if (!selfPops) return Promise.resolve();
  return new Promise((resolve) => {
    waiting.push(resolve);
    setTimeout(resolve, 500);
  });
}

// Esc on a keyboard closes the newest open surface the way a phone's back press does; with
// nothing open it does nothing, so it never leaves the page.
let layersAtEscape = 0;

/** The shell installs this once: Esc presses back for the newest claimed surface. */
export function installEscapeClose(target = window) {
  target.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') layersAtEscape = layers.length;
  }, true);
  target.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.repeat) return;
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    // A surface that answered this Esc itself already dropped its layer: one press closes one surface.
    if (!layers.length || layers.length < layersAtEscape) return;
    event.preventDefault();
    history.back();
  });
}

/** The shell's single popstate listener asks this first; true means a surface consumed the press. */
export function consumeBack() {
  if (selfPops > 0) {
    selfPops -= 1;
    if (!selfPops) for (const done of waiting.splice(0)) done();
    return true;
  }
  const layer = layers.pop();
  if (!layer) return false;
  return layer.handler() !== false;
}
