// The sounds of pop-ups, made in the browser; the server knows their names (choices.rs, SOUNDS).
// A sound plays once for several pop-ups at once, in one tab, at this device's volume.

/** id: name and notes, each [start second, pitch, length, wave, loudness]. */
export const SOUNDS = {
  chime: ['Chime', [[0, 784, 0.5, 'sine', 1], [0.12, 1175, 0.7, 'sine', 0.8]]],
  bell: ['Bell', [[0, 1047, 1.1, 'sine', 1], [0, 2637, 0.6, 'sine', 0.3], [0, 4186, 0.25, 'sine', 0.15]]],
  drop: ['Drop', [[0, 1320, 0.16, 'sine', 1], [0.09, 880, 0.28, 'sine', 0.9]]],
  knock: ['Knock', [[0, 190, 0.1, 'triangle', 1.6], [0.15, 170, 0.12, 'triangle', 1.6]]],
  rise: ['Rise', [[0, 523, 0.22, 'triangle', 0.8], [0.1, 659, 0.22, 'triangle', 0.8], [0.2, 784, 0.45, 'triangle', 0.8]]],
  none: ['No sound', []],
};

const VOLUME = 'webagent.pops.volume';
const LAST = 'webagent.pops.sounded';
const APART_MS = 1000;

let audio = null;

/** This device's volume, 0 to 100. */
export function volume() {
  try {
    const kept = localStorage.getItem(VOLUME);
    return kept === null ? 60 : Math.max(0, Math.min(100, Number(kept) || 0));
  } catch { return 60; }
}
export function setVolume(value) {
  try { localStorage.setItem(VOLUME, String(value)); } catch { /* This visit keeps the old one. */ }
}

export function play(id) {
  const notes = SOUNDS[id]?.[1] || [];
  const loud = volume();
  if (!notes.length || !loud) return;
  try {
    audio ||= new (window.AudioContext || window.webkitAudioContext)();
    // Before the first tap in the page a browser keeps this silent.
    void audio.resume().catch(() => {});
    if (audio.state === 'closed') return;
    const now = audio.currentTime + 0.02;
    for (const [at, pitch, length, wave, part] of notes) {
      const tone = audio.createOscillator();
      const gain = audio.createGain();
      tone.type = wave;
      tone.frequency.value = pitch;
      gain.gain.setValueAtTime(0, now + at);
      gain.gain.linearRampToValueAtTime(0.3 * part * (loud / 100) ** 1.5, now + at + 0.008);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + at + length);
      tone.connect(gain).connect(audio.destination);
      tone.start(now + at);
      tone.stop(now + at + length + 0.02);
    }
  } catch { /* No sound here. */ }
}

/** Plays `id` for a pop-up, unless any tab of this browser made a sound a moment ago. */
export function ring(id) {
  try {
    if (Date.now() - Number(localStorage.getItem(LAST)) < APART_MS) return;
    localStorage.setItem(LAST, String(Date.now()));
  } catch { /* Each tab for itself. */ }
  play(id);
}

/** Nearest first: this row's own sound (the agent's row when it comes from one), then what the row follows. */
export function soundFor(choices, type, agent = '') {
  const own = agent ? choices.agents[agent]?.types?.[type]?.sound : choices.types[type]?.sound;
  return own || commonSound(choices, type, agent);
}
/** What a row sounds like while it has no sound of its own. */
export function commonSound(choices, type, agent = '') {
  return (agent && choices.agents[agent]?.sound) || (agent && choices.types[type]?.sound) || choices.sound || choices.defaults.sound;
}
