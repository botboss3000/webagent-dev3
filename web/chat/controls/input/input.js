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
  field.autocomplete = 'off';
  field.autocapitalize = 'off';
  field.spellcheck = true;
  const configuredFadePx = Number(settings.scroll_top_fade_px);
  const fadePx = Number.isFinite(configuredFadePx) ? Math.min(4, Math.max(0, configuredFadePx)) : 4;
  field.style.setProperty('--composer-scroll-top-fade', `${fadePx}px`);
  const syncTopFade = () => field.classList.toggle('is-top-faded', fadePx > 0 && field.scrollTop > 0);
  field.addEventListener('scroll', syncTopFade, { passive: true });
  syncTopFade();
  return field;
}
