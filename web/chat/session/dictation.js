// Dictation, ported from web/chat/controls/composer-media.js: the composer's mic streams audio
// through the old capture module (web/chat/controls/audio-capture.js) to the session's voice
// endpoint, and the transcript is typed at the cursor, letter by letter. The field stays
// editable (a read-only field drops a phone's keyboard); typing into it hands it back and ends
// the dictation. A dictation of three or more words gets the server's tidy pass, applied only if
// the field is unchanged. The microphone opens when the press goes down, not when it lifts.

import { createAudioCapture } from '../controls/audio-capture.js';
import { createDictationPill } from './dictation-pill.js';

const LABELS = { requesting_microphone: 'Waiting for microphone permission…', reconnecting: 'Reconnecting…', tidying: 'Tidying dictation…' };
// Delay between typed characters of new transcript text.
const TYPE_MS = 18;
// Voice loudness (dBFS of each recorded block) mapped to the mic's pulse: quiet at the floor,
// full at the ceiling. The pulse rises with each block and falls back by DECAY per block.
const FLOOR_DB = -55;
const CEIL_DB = -15;
const DECAY = 0.8;

export function mountDictation({ composer, sessionId, client, note, onActive = () => {} }) {
  const field = () => composer.querySelector('.composer-input');
  const mic = () => composer.querySelector('.composer-btn-mic');
  // Composer text around the insertion point, captured when dictation starts, and the
  // transcript being typed into it.
  let around = null;
  let typingTimer = null;
  let voiceState = 'idle';
  let lagging = false;
  let pendingTidy = null;
  let disposed = false;
  // The glimmer pill around the text being dictated, empty until the first words arrive.
  const pill = createDictationPill();
  let level = 0;

  // The mic pulses with the voice while recording: --mic-level (0–1) sizes its red circle.
  function pulse(loudness) {
    const db = 20 * Math.log10(Math.max(loudness, 1e-6));
    const target = Math.min(1, Math.max(0, (db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)));
    level = Math.max(target, level * DECAY);
    mic()?.style.setProperty('--mic-level', level.toFixed(2));
  }

  // The mic is red (.recording) from the tap that starts a dictation until the tap that stops it,
  // microphone permission included, and plain again at once after: finishing and tidying the
  // transcript show only in its label. A slow connection while recording turns the red circle
  // orange (.lagging) until the upload backlog drains.
  function paint() {
    const button = mic();
    if (!button) return;
    const recording = ['requesting_microphone', 'listening', 'reconnecting'].includes(voiceState);
    button.classList.toggle('recording', recording);
    button.classList.toggle('lagging', recording && lagging);
    if (!recording) { level = 0; button.style.removeProperty('--mic-level'); }
    button.setAttribute('aria-pressed', String(recording));
    const label = voiceState === 'listening' ? 'Stop dictation' : voiceState === 'idle' ? 'Dictate' : LABELS[voiceState] || 'Finishing dictation…';
    button.title = label + (recording && lagging ? ' (slow connection, catching up)' : '');
    button.setAttribute('aria-label', button.title);
  }
  function state(value) {
    voiceState = value;
    // The screen stays awake from the microphone request until the transcript is finished.
    onActive(value !== 'idle');
    if (value === 'idle') {
      lagging = false;
      stopTyping();
    }
    paint();
  }
  function stopTyping() {
    clearTimeout(typingTimer);
    typingTimer = null;
  }
  function show(text) {
    const input = field();
    if (!input) return;
    const shown = text.slice(0, around.shown);
    const trail = around.shown >= text.length && text ? around.trail : '';
    input.value = around.before + around.lead + shown + trail + around.after;
    pill.show(input, around.before + around.lead, shown, trail + around.after);
    const at = (around.before + around.lead + shown).length;
    input.setSelectionRange(at, at);
    input.scrollTop = input.scrollHeight;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
  // New transcript text is typed one character at a time; a correction (the transcript no
  // longer extends what was shown) applies at once.
  function write(text) {
    if (!around) return;
    const target = String(text || '');
    around.lead = around.before && target && !/\s$/.test(around.before) ? ' ' : '';
    around.trail = around.after && target && !/^\s/.test(around.after) ? ' ' : '';
    const grows = target.startsWith(around.target);
    around.target = target;
    if (!grows) {
      stopTyping();
      around.shown = target.length;
      show(target);
    } else if (!typingTimer) {
      typeNext();
    }
  }
  function typeNext() {
    typingTimer = null;
    if (!around || around.shown >= around.target.length) return;
    around.shown++;
    show(around.target);
    typingTimer = setTimeout(typeNext, TYPE_MS);
  }
  // Runs once the typing has caught up.
  function afterTyping(fn) {
    if (typingTimer) setTimeout(() => afterTyping(fn), 30);
    else fn();
  }
  // Hands the field back with the caret after the dictated text.
  function release() {
    stopTyping();
    pill.hide();
    around = null;
    const input = field();
    if (!input) return;
    if (!disposed && document.activeElement !== input) input.focus();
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
      if (pendingTidy !== token || disposed || around || !result?.tidied || typeof result.text !== 'string' || !input || input.value !== typed) return;
      const head = kept.before + kept.lead + result.text;
      input.value = head + kept.trail + kept.after;
      input.setSelectionRange(head.length, head.length);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }).catch(() => {}).finally(() => {
      if (pendingTidy === token) { pendingTidy = null; if (voiceState === 'tidying') state('idle'); }
    });
  }

  const capture = createAudioCapture({
    send: (id, body) => client.voiceAudio(id, body),
    onState: state,
    onLag: (on) => { lagging = !!on; paint(); },
    onLevel: pulse,
    onText: write,
    onComplete: (text) => {
      write(text);
      afterTyping(() => {
        if (!around) return;
        const words = String(text || '').trim();
        if (!words) note('No speech detected.');
        if (words.split(/\s+/).length >= 3) tidy(words);
        else release();
      });
    },
    onError: (error) => {
      release();
      note(error.name === 'NotAllowedError' ? 'Microphone permission is blocked. Allow it in the browser site controls and try again.' : 'Dictation failed: ' + error.message);
    },
  });

  // A read-only field (a viewer who cannot send) takes no dictation.
  async function begin() {
    const input = field();
    if (!input || input.readOnly) return;
    pendingTidy = null;
    around = {
      before: input.value.slice(0, input.selectionStart),
      after: input.value.slice(input.selectionEnd),
      target: '', shown: 0, lead: '', trail: '',
    };
    pill.show(input, around.before + (around.before && !/\s$/.test(around.before) ? ' ' : ''), '', around.after);
    try { if (!await capture.start(sessionId)) release(); } catch (error) { release(); note(error.message); }
  }
  // Drops the dictation, keeping what was typed.
  function abandon() {
    pendingTidy = null;
    stopTyping();
    pill.hide();
    capture.cancel();
    if (voiceState === 'tidying') state('idle');
    around = null;
  }

  // The composer rebuilds its buttons, so the mic is found by delegation. The microphone starts
  // opening on press-down; the click that follows only resumes audio (touch allows that only at
  // release), and a press that turns into a scroll cancels. Other clicks toggle.
  let pressed = false;
  const onPointerDown = (event) => {
    pressed = false;
    const button = event.target.closest('.composer-btn-mic');
    if (!button || event.button || button.disabled || capture.active) return;
    pressed = true;
    void begin();
  };
  const onPointerCancel = (event) => {
    if (!pressed || !event.target.closest('.composer-btn-mic')) return;
    pressed = false;
    abandon();
  };
  const onClick = (event) => {
    if (event.target.closest('.composer-btn-mic')) {
      if (pressed) { pressed = false; capture.resume(); return; }
      if (capture.active) void capture.finish();
      else void begin();
      return;
    }
    // Clicking into the field while dictating stops it and keeps the caret where it landed.
    const input = field();
    if (!around || event.target !== input) return;
    const start = input.selectionStart;
    const end = input.selectionEnd;
    abandon();
    input.setSelectionRange(start, end);
  };
  composer.addEventListener('pointerdown', onPointerDown);
  composer.addEventListener('pointercancel', onPointerCancel);
  // Typing while the transcript is being written takes the field back: the dictation stops
  // where it is and the keystroke lands at the caret.
  const onBeforeInput = (event) => {
    if (around && event.target === field()) abandon();
  };
  composer.addEventListener('click', onClick);
  composer.addEventListener('beforeinput', onBeforeInput);
  return {
    // Send takes the text as it stands: an unfinished dictation stops so no later words or tidy
    // write the sent text back into the cleared field.
    cancel: abandon,
    destroy() {
      disposed = true;
      composer.removeEventListener('pointerdown', onPointerDown);
      composer.removeEventListener('pointercancel', onPointerCancel);
      composer.removeEventListener('click', onClick);
      composer.removeEventListener('beforeinput', onBeforeInput);
      capture.cancel();
      stopTyping();
      pill.hide();
      around = null;
    },
  };
}
