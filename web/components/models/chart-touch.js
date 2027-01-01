// A finger on a chart: one that moves up or down scrolls the page and leaves the chart as it is, one that
// taps or moves sideways reads the chart. The chart's own area needs `touch-action: pan-y`, so the browser
// takes an up or down move over (pointercancel). A mouse or pen is never held back.
const SIDEWAYS = 8;

/** A chart asks it in each handler: `holds(event)` on pointerdown, true while it is not yet known what the
 *  finger does; `turns(event)` on pointermove, 'holds' as before or 'reads' once it goes sideways; `taps(event)`
 *  on pointerup, true when it only tapped; `drops(event)` on pointercancel, true when it never read the chart. */
export function createChartTouch() {
  let held = null;
  const mine = event => held?.id === event.pointerId;
  const letGo = event => { const was = mine(event); if (was) held = null; return was; };
  return {
    holds(event) {
      held = event.pointerType === 'touch' ? { id: event.pointerId, x: event.clientX, y: event.clientY } : null;
      return !!held;
    },
    turns(event) {
      if (!mine(event)) return '';
      const x = Math.abs(event.clientX - held.x), y = Math.abs(event.clientY - held.y);
      if (x < SIDEWAYS || x <= y) return 'holds';
      held = null;
      return 'reads';
    },
    taps: letGo,
    drops: letGo,
    clear() { held = null; },
  };
}
