// What the agent may do in the Browser page's browser without asking (agent-rules.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { isSecret, reasonToAsk, said, siteProblem } from './agent-rules.js';

test('only allowed websites, a blocked one always loses, and odd spellings do not help', () => {
  const rules = { sites: ['shop.example', 'news.example'], blocked: ['admin.shop.example'], agreed: null };
  const why = (url, more = {}) => siteProblem(url, { ...rules, ...more })?.reason ?? '';
  assert.equal(why('https://shop.example/a'), '');
  assert.equal(why('https://WWW.Shop.example./a'), '');
  assert.equal(why('https://notshop.example/'), 'not_allowed');
  assert.equal(why('https://shop.example.evil.example/'), 'not_allowed');
  assert.equal(why('https://admin.shop.example/'), 'blocked');
  for (const url of ['file:///etc/passwd', 'javascript:alert(1)', 'about:blank', 'nonsense']) assert.equal(why(url), 'address', url);
  assert.equal(why('https://shop.example/', { agreed: [] }), 'ask');
  // Any website, still not a blocked one, and agreed to by its own name only.
  const any = { sites: ['*'] };
  assert.equal(why('https://other.example/', any), '');
  assert.equal(why('https://admin.shop.example/', any), 'blocked');
  assert.equal(why('https://other.example/', { ...any, agreed: ['*'] }), 'ask');
  assert.equal(why('https://a.other.example/', { ...any, agreed: ['other.example'] }), '');
  assert.equal(why('https://www.shop.example/', { agreed: ['shop.example'] }), '');
  assert.equal(why('https://admin.shop.example/', { agreed: ['shop.example'] }), 'blocked');
});

const control = (more) => ({ role: 'button', tag: 'button', type: 'button', name: 'Show more', shown: 'Show more', form: null, submits: false, ...more });
const form = (more) => ({ method: 'get', search: false, button: '', ...more });

test('a press that may cost, send or remove something is asked about', () => {
  for (const name of ['Pay now', 'Delete account', 'Jetzt kaufen', 'Löschen', 'Sign out', 'Check out', 'Checkout']) assert.ok(reasonToAsk(control({ name, shown: name })), name);
  for (const name of ['Show more', 'Paypal help', 'Next', 'Ordered list', 'Posters']) assert.equal(reasonToAsk(control({ name, shown: name })), '', name);
  assert.ok(reasonToAsk(control({ shown: 'Pay now' })), 'the painted words count too');
  assert.match(said(control({ shown: 'Pay now' })), /Show more.*Pay now/);
  assert.ok(reasonToAsk(control({ name: '', shown: '' })));
  assert.ok(reasonToAsk(null));
  const submits = { type: 'submit', submits: true };
  assert.ok(reasonToAsk(control({ ...submits, form: form({ method: 'post' }) })));
  assert.equal(reasonToAsk(control({ ...submits, form: form() })), '');
  assert.equal(reasonToAsk(control({ ...submits, form: form({ method: 'post', search: true }) })), '');
  assert.ok(reasonToAsk(control({ type: 'submit', form: { unknown: true } })), 'a form inside a frame');
});

test('Enter in a field sends its form', () => {
  const field = (its) => ({ ...control({ role: 'textbox', tag: 'input', type: 'text' }), form: its });
  assert.ok(reasonToAsk(field(form({ method: 'post' })), true));
  assert.ok(reasonToAsk(field(form({ button: 'Subscribe' })), true));
  assert.ok(reasonToAsk(field(null), true));
  assert.ok(reasonToAsk(field({ unknown: true }), true));
  assert.ok(reasonToAsk({ ...field(null), tag: 'textarea' }, true), 'Enter sends the message on many chat websites');
  assert.ok(reasonToAsk({ ...field(null), tag: 'div', name: 'Message' }, true));
  for (const tag of ['input', 'textarea']) {
    const named = (its) => reasonToAsk({ ...field(form(its)), tag }, true);
    assert.ok(named({ button: '' }), 'a form with no button, or one without a name');
    assert.equal(named({ button: '', search: true }), '');
  }
  assert.equal(reasonToAsk(field(form({ button: 'Go' })), true), '');
  assert.equal(reasonToAsk(field(form({ method: 'post', search: true })), true), '');
});

test('fields for passwords, codes and cards are secret, others are not', () => {
  const secret = (its) => isSecret({ type: 'text', autocomplete: '', hint: '', ...its });
  for (const its of [{ type: 'password' }, { autocomplete: 'one-time-code' }, { autocomplete: 'billing cc-number' }, { autocomplete: 'current-password' }, { hint: 'cardNumber' }, { hint: 'CVC' }, { hint: 'Verification code' }, { hint: 'user_password' },
    ...['otp_code', 'otpCode', 'userOtp', 'OTPInput', 'OTPcode', 'user_otp 6 digits', 'logInCode', 'loginCode', '1-time code', 'userPin', 'pin_code', 'PIN code', 'Enter the 6-digit code', 'userCVC', 'card_cvv', 'one-time', 'userpincode', '1-time PIN', 'onetimepin', 'totp', 'mfaCode', '2fa', 'auth_code', 'twoFactorCode', 'Digit 1 of 6', 'digit-1', 'cc_number', 'cc-csc', 'ccnum', 'cvn', 'user_pwd', 'passwd'].map((hint) => ({ hint }))]) assert.ok(secret(its), JSON.stringify(its));
  for (const its of [{}, { autocomplete: 'email' }, { hint: 'Comment' }, { hint: 'postcode' }, { hint: 'Discount code' }, { hint: 'zipCode' }, { hint: 'countryCode' }, { hint: 'shipping_address' }, { hint: 'hotpot' }, { hint: 'timezone timezone Time zone' }, { hint: 'time1 time1' }, { hint: 'Best phone time to call' }, { hint: 'cc-email' }, { hint: 'shippingCode' }, { hint: 'cc-recipients' }, { hint: 'spinner opinion' }, { type: 'search', hint: 'q' }]) assert.equal(secret(its), false, JSON.stringify(its));
});

test('a field that says only "code" or "token" is secret, one that says which code is not', () => {
  const secret = (...names) => isSecret({ type: 'text', autocomplete: '', hint: names.join(' '), names });
  for (const names of [['code'], ['token'], ['Code:'], ['codeInput'], ['txtCode'], ['f1', 'Enter the code we sent to your email'], ['Code *'], ['code1'], ['code', 'Value'], ['token', 'API token'], ['your-code'], ['Confirmation code'], ['accessCode'], ['recovery_code'], ['Access token'], ['Verify code']]) assert.ok(secret(...names), names.join());
  for (const names of [['code', 'Discount code'], ['code', 'Zip code'], ['Code name'], ['source_code'], ['code', 'Country code'], ['phoneCode'], ['promoCode', 'Code'], ['encode'], ['barcode'], ['tokens'], ['Token name'], ['Search by code or name'], ['confirmation_email'], ['Access'], ['Company code'], ['Device name'], ['code', 'Booking confirmation: booking code'], ['Your name'], ['']]) assert.equal(secret(...names), false, names.join());
  assert.equal(isSecret({ type: 'search', autocomplete: '', hint: 'code', names: ['code'] }), false);
  assert.equal(isSecret({ type: 'text', autocomplete: 'postal-code', hint: 'code', names: ['code'] }), false);
});
