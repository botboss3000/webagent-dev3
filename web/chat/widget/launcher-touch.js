// Optional touch feedback, for the app (components/vibrate) and the website widget (window.js). A
// file of its own, so a small page does not load the widget for it.
/** Accepts one stage object; a missing or malformed stage falls back to the legacy single duration. */
function stageTiming(config, stage) {
  const value = config?.[stage];
  if (value && typeof value === 'object' && typeof value.enabled === 'boolean' && Number.isSafeInteger(value.duration_ms) && value.duration_ms >= 0) return value;
  if (!value && stage === 'release' && Number.isSafeInteger(config?.duration_ms) && config.duration_ms >= 0) return {enabled: true, duration_ms: config.duration_ms};
  return null;
}

/** Builds a synchronous pulse callback from current validated UI settings; unavailable APIs stay quiet.
 * Stage "impact" fires on touch-down, stage "release" on a completed tap; each carries its own duration.
 * The settings getter is local: embedded hosts receive configuration data, never a forwarded haptic request.
 */
export function createTouchVibration(getConfig) {
  return (event, stage = 'release') => {
    try {
      const config = getConfig();
      if (config?.enabled !== true) return;
      const timing = stageTiming(config, stage === 'impact' ? 'impact' : 'release');
      if (!timing || timing.enabled !== true || timing.duration_ms <= 0) return;
      if (stage !== 'impact' && event?.detail === 0) return;
      const touch = event?.pointerType ? event.pointerType === 'touch' : window.matchMedia?.('(pointer: coarse)').matches;
      if (!touch || typeof navigator.vibrate !== 'function') return;
      navigator.vibrate(timing.duration_ms);
    } catch { /* Optional feedback cannot block control activation. */ }
  };
}
