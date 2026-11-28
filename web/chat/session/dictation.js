// Dictation, ported from ui/chat/controls/composer-media.js: the composer's mic streams audio
// through the old capture module (ui/chat/controls/audio-capture.js) to the session's voice
// endpoint, and the transcript is written at the cursor while the field is read-only. A
// dictation of three or more words gets the server's tidy pass, applied only if the field is
// unchanged. The old letter-by-letter typing effect is not carried over: text appears whole.

import { createAudioCapture } from '../../../ui/chat/controls/audio-capture.js';

const LABELS = { requesting_microphone: 'Waiting for microphone permission…', reconnecting: 'Reconnecting…', tidying: 'Tidying dictation…' };

export function mountDictation({ composer, sessionId, client, note }) {
  const field = () => composer.querySelector('.composer-input');
  const mic = () => composer.querySelector('.composer-btn-mic');
  let around = null;
  let voiceState = 'idle';
  let pendingTidy = null;

  function paint() {
    const button = mic();
    if (!button) return;
    const recording = ['listening', 'reconnecting'].includes(voiceState);
    const busy = voiceState !== 'idle' && !recording;
    button.classList.toggle('recording', recording);
    button.classList.toggle('transcribing', busy);
    button.setAttribute('aria-pressed', String(voiceState !== 'idle'));
    button.title = recording ? 'Stop dictation' : busy ? LABELS[voiceState] || 'Finishing dictation…' : 'Dictate';
  }
  function state(value) {
    voiceState = value;
    if (value === 'idle' && field()) field().readOnly = false;
    paint();
  }
  function write(text) {
    const input = field();
    if (!around || !input) return;
    const target = String(text || '');
    const lead = around.before && target && !/\s$/.test(around.before) ? ' ' : '';
    const trail = around.after && target && !/^\s/.test(around.after) ? ' ' : '';
    Object.assign(around, { lead, trail });
    input.value = around.before + lead + target + (target ? trail : '') + around.after;
    const at = (around.before + lead + target).length;
    input.setSelectionRange(at, at);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
  function release() {
    around = null;
    if (field()) field().readOnly = false;
  }
  function tidy(text) {
    const kept = around;
    const typed = field()?.value;
    const token = {};
    pendingTidy = token;
    release();
    state('tidying');
    client.voiceAudio(sessionId, { op: 'tidy', text }).then((result) => {
      const input = field();
      if (pendingTidy !== token || around || !result?.tidied || typeof result.text !== 'string' || !input || input.value !== typed) return;
      const head = kept.before + (kept.lead || '') + result.text;
      input.value = head + (kept.trail || '') + kept.after;
      input.setSelectionRange(head.length, head.length);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }).catch(() => {}).finally(() => {
      if (pendingTidy === token) { pendingTidy = null; if (voiceState === 'tidying') state('idle'); }
    });
  }

  const capture = createAudioCapture({
    send: (id, body) => client.voiceAudio(id, body),
    onState: state,
    onText: write,
    onComplete: (text) => {
      write(text);
      const words = String(text || '').trim();
      if (!words) note('No speech detected.');
      if (words.split(/\s+/).length >= 3) tidy(words);
      else release();
    },
    onError: (error) => {
      release();
      note(error.name === 'NotAllowedError' ? 'Microphone permission is blocked. Allow it in the browser site controls.' : 'Dictation failed: ' + error.message);
    },
  });

  async function begin() {
    const input = field();
    if (!input) return;
    pendingTidy = null;
    around = { before: input.value.slice(0, input.selectionStart), after: input.value.slice(input.selectionEnd) };
    input.readOnly = true;
    try { if (!await capture.start(sessionId)) release(); } catch (error) { release(); note(error.message); }
  }

  // The composer rebuilds its buttons, so the mic is found by delegation.
  const onClick = (event) => {
    if (!event.target.closest('.composer-btn-mic')) return;
    if (capture.active) void capture.finish();
    else void begin();
  };
  composer.addEventListener('click', onClick);
  return {
    destroy() {
      composer.removeEventListener('click', onClick);
      capture.cancel();
      release();
    },
  };
}
