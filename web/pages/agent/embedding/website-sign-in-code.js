// The code the card "Sign-in From Your Website" gives a website's developer. The three server samples were run with
// their libraries, and the passes they made are checked in crates/modules/client_pass/src/pass/samples.rs: run them
// again after a change here.
/** The page's part: fetches a pass from the website's own server and names the function in the chat's tag. */
export const pageCode = (origin, agentId) => `<script>
async function chatPass() {
  const r = await fetch('/chat-pass', { credentials: 'same-origin', cache: 'no-store' });
  if (!r.ok) throw new Error('No pass');
  return (await r.json()).pass;
}
</script>
<script src="${origin}/web/embed/loader.js" data-agent="${agentId}" data-identify="chatPass" async></script>`;

/** The server's part in three languages, as [name, code]; `user` is the person signed in there. */
export const serverCode = (connection, kid) => [
  ['Node (jsonwebtoken)', `const pass = jwt.sign({ name: user.name }, process.env.CHAT_SECRET,
  { algorithm: 'HS256', keyid: '${kid}', audience: '${connection}', subject: String(user.id), expiresIn: 300 });`],
  ['PHP (firebase/php-jwt)', `$now = time();
$pass = JWT::encode(['sub' => (string) $user->id, 'aud' => '${connection}', 'iat' => $now, 'exp' => $now + 300,
  'name' => $user->name], getenv('CHAT_SECRET'), 'HS256', '${kid}');`],
  ['Python (PyJWT)', `now = int(time.time())
chat_pass = jwt.encode({"sub": str(user.id), "aud": "${connection}", "iat": now, "exp": now + 300, "name": user.name},
    os.environ["CHAT_SECRET"], algorithm="HS256", headers={"kid": "${kid}"})`],
];

/** What the developer has to keep to. */
export const RULES = [
  'Make the pass on your server, at an address of your own such as /chat-pass, for the person in your own sign-in session. Never take the person from the request.',
  'Nobody signed in: answer {"pass": null}.',
  'Keep the secret on the server. Send Cache-Control: no-store, and do not open the address to other websites (CORS).',
  'sub is your permanent ID for the person. Never give an ID to somebody else later, and avoid email addresses.',
  'Somebody signs in without a page load: call WebAgentWidget.identify(chatPass). At sign-out: WebAgentWidget.signOut().',
  'For somebody you removed or blocked, stop giving passes. Their access here ends within the hour.',
];
