// What a page shows of a sign-in, read in the extension's own script world: LOOK of the browser inside the app
// (web/pages/agent/browser/signin.js) as a script, since a content script may not run text. sign-ins.test.mjs keeps them equal.
window.__webagentSignInLook = () => JSON.stringify((() => {
  const shows = (e) => e.checkVisibility({ visibilityProperty: true, opacityProperty: true }) && e.getBoundingClientRect().height > 0;
  const only = (s, e) => { try { const all = document.querySelectorAll(s); return all.length === 1 && all[0] === e; } catch { return false; } };
  const named = (e) => [e.id && '#' + CSS.escape(e.id), e.name && 'input[name="' + CSS.escape(e.name) + '"]', e.autocomplete && 'input[autocomplete="' + CSS.escape(e.autocomplete) + '"]', e.type && 'input[type="' + e.type + '"]'].find((s) => s && s.length < 300 && only(s, e)) || '';
  const hint = (e) => [e.getAttribute('autocomplete'), e.name, e.id, e.placeholder, e.getAttribute('aria-label'), ...[...(e.labels || [])].map((l) => l.textContent.slice(0, 200))].filter(Boolean).join(' ').replace(/[a-z](?=[A-Z])|[A-Z](?=[A-Z](?!code)[a-z])/g, '$& ').slice(0, 600);
  const digits = (e) => e.type === 'number' || e.getAttribute('inputmode') === 'numeric' || /^\^?(\[0-9\]|\\d)([*+]|\{[\d,]+\})?\$?$/.test(e.getAttribute('pattern') || '');
  const most = (e) => Number(e.getAttribute('maxlength')) || 0;
  const field = (e) => ({ selector: named(e), value: e.value, hint: hint(e), digits: digits(e) });
  const inputs = [...document.querySelectorAll('input')].filter(shows);
  const passwords = inputs.filter((e) => e.type === 'password');
  const texts = inputs.filter((e) => /^(text|email|tel|number)$/.test(e.type));
  const code = texts.some((e) => /(^|[^a-z0-9])one.?time|(one|1).?time.?(code|pass|pin)|(^|[^a-z])t?otp([^a-z]|$)|(verification|security|authentication|log.?in|sms|2fa|pass|otp).?code/i.test(hint(e)));
  const boxes = texts.some((e) => digits(e) && most(e) >= 4 && most(e) <= 8) || texts.filter((e) => most(e) === 1).length >= 4;
  const first = passwords[0];
  const near = first ? texts.filter((e) => e.form === first.form && e.compareDocumentPosition(first) & 4) : texts;
  // A name like user_password is that of a password shown in plain letters.
  const isPass = (e) => /pass(?!port|eng|age)|pw|kennwort|contrase|senha|secret|heslo|has[lł]o|wachtwoord/i.test([e.id, e.name, e.autocomplete].join(' '));
  const isUser = (e) => e.type === 'email' || (/user|e-?mail|login/i.test([e.id, e.name, e.autocomplete].join(' ')) && !isPass(e));
  const user = near.filter(isUser).at(-1);
  const words = [...document.querySelectorAll('a, button, [role=button], [role=menuitem], input[type=submit]')].slice(0, 3000)
    .map((e) => (e.getAttribute('aria-label') || e.textContent || e.value || '').replace(/\s+/g, ' ').trim()).filter((t) => t && t.length < 40);
  const says = (re) => words.some((t) => re.test(t));
  return { url: location.href, passwords: passwords.slice(0, 5).map(field), user: user ? field(user) : null, code, boxes, count: passwords.concat(texts).filter((e) => e.value).length, plain: texts.some((e) => e.type !== 'email' && isPass(e)), texts: texts.filter((e) => e.value).slice(0, 20).map(named),
    signOut: says(/^(sign|log) ?(out|off)\b|^(abmelden|ausloggen|cerrar sesi[oó]n|salir|(se )?d[eé]connexion|se d[eé]connecter|esci|disconnetti|sair|terminar sess[aã]o|uitloggen|afmelden)\b/i),
    signIn: says(/^(sign|log) ?in\b|^(anmelden|einloggen|iniciar sesi[oó]n|(se )?connexion|se connecter|accedi|entrar|inloggen|aanmelden)\b/i) };
})());
