// The progress control: the place in the composer where chat-footer.json puts the run's progress
// note. It is an empty slot; web/chat/session/progress.js moves the note into it.
export function create() {
  const slot = document.createElement('div');
  slot.className = 'composer-progress-slot';
  return slot;
}
