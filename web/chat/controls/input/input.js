// The composer's text field. It carries no behaviour of its own: draft saving, Enter
// handling and autosizing are the composer's decisions, taken from config, so this
// control only renders the field that config describes.

export function create(settings = {}) {
  const field = document.createElement('textarea');
  field.id = 'chat-input';
  field.className = 'composer-input';
  field.rows = Number(settings.rows) > 0 ? Number(settings.rows) : 1;
  field.setAttribute('aria-label', settings.label || 'Message');
  if (typeof settings.placeholder === 'string' && settings.placeholder) {
    field.placeholder = settings.placeholder;
  }
  // The Enter policy (newline | send | auto) is read by the session; the phone's action key follows it.
  const enter = ['newline', 'send', 'auto'].includes(settings.enter_behavior) ? settings.enter_behavior : 'newline';
  field.dataset.enter = enter;
  field.setAttribute('enterkeyhint', enter === 'send' ? 'send' : 'enter');
  // The list Enter policy (list | send): list editing reads it; list is the default.
  field.dataset.listEnter = ['list', 'send'].includes(settings.list_enter) ? settings.list_enter : 'list';
  field.autocomplete = 'off';
  field.autocapitalize = 'off';
  field.spellcheck = true;
  const boundedPx = (value, fallback, max = 64) => {
    const configured = Number(value);
    return Number.isFinite(configured) ? Math.min(max, Math.max(0, configured)) : fallback;
  };
  const padding = [
    boundedPx(settings.padding_top_px, 0),
    boundedPx(settings.padding_right_px, 0),
    boundedPx(settings.padding_bottom_px, 0),
    boundedPx(settings.padding_left_px, 0),
  ];
  const topFade = boundedPx(settings.scroll_top_fade_px, 0, 4);
  const bottomFade = boundedPx(settings.scroll_bottom_fade_px, 0, 4);
  // A custom property, not inline padding: the composer's surface paint clears inline padding
  // on every element it paints when the surface block names none, which wiped these insets.
  field.style.setProperty('--composer-input-padding', padding.map((value) => `${value}px`).join(' '));
  const fontSize = Number(settings.font_size_px);
  if (Number.isFinite(fontSize) && fontSize > 0) field.style.fontSize = `${fontSize}px`;

  const syncScrollFade = () => {
    const scrollable = field.scrollHeight > field.clientHeight;
    const scrolled = scrollable && field.scrollTop > 0;
    const topActive = scrolled && topFade > 0;
    const bottomActive = scrolled && bottomFade > 0
      && field.scrollTop + field.clientHeight < field.scrollHeight - 1;
    let mask = '';
    if (topActive && bottomActive) {
      mask = `linear-gradient(to bottom, transparent 0, #000 ${topFade}px, #000 calc(100% - ${bottomFade}px), transparent 100%)`;
    } else if (topActive) {
      mask = `linear-gradient(to bottom, transparent 0, #000 ${topFade}px, #000 100%)`;
    } else if (bottomActive) {
      mask = `linear-gradient(to bottom, #000 0, #000 calc(100% - ${bottomFade}px), transparent 100%)`;
    }
    field.style.webkitMaskImage = mask;
    field.style.maskImage = mask;
  };
  field.addEventListener('scroll', syncScrollFade, { passive: true });
  field.addEventListener('input', syncScrollFade);
  syncScrollFade();
  return field;
}
