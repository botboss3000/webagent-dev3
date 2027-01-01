// What a site needs from other addresses, for the owner's list of helper addresses (docs/browser-visitors.md).
import { covers } from './agent-rules.js';

/** The names in a list setting, as the server separates them (crates/modules/browser). */
export const namesIn = (text) => [...new Set(String(text ?? '').split(/[,;\uff0c\u3001\s]+/).map((entry) => {
  const name = entry.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '').split(/[/:?#]/)[0].toLowerCase();
  return name.replace(/\.$/, '');
}).filter(Boolean))];

/** Hosts where anybody can put files, or where one name serves everybody's: listing one opens all of it to visitors. */
const SHARED = ['jsdelivr.net', 'unpkg.com', 'esm.sh', 'githubusercontent.com', 'github.io', 'github.com', 'gitlab.io', 'gitlab.com', 'codepen.io', 'glitch.me',
  'amazonaws.com', 'storage.googleapis.com', 'firebasestorage.googleapis.com', 'googleusercontent.com', 'script.google.com', 'docs.google.com', 'drive.google.com', 'sites.google.com',
  'translate.goog', 'web.app', 'firebaseapp.com', 'appspot.com', 'run.app', 'core.windows.net', 'azurewebsites.net', 'cloudfront.net', 'pages.dev', 'workers.dev', 'r2.dev',
  'netlify.app', 'vercel.app', 'herokuapp.com', 'onrender.com', 'digitaloceanspaces.com', 'b-cdn.net', 'imgur.com', 'pastebin.com', 'res.cloudinary.com', 'dropboxusercontent.com', 'discordapp.com'];
export const isShared = (host) => covers(SHARED, host);

/** The hosts among `asked` that a visitor would not get: [{ host, shared }], by name. `helpers` may hold `*.name`. */
export function missing(asked, { sites, helpers, blocked }) {
  const wide = helpers.filter((name) => name.startsWith('*.')).map((name) => name.slice(2));
  const hosts = new Set(asked.map((host) => host.replace(/:\d+$/, '').replace(/\.$/, '').toLowerCase()));
  return [...hosts].filter((host) => host.includes('.') && !covers(sites, host) && !covers(blocked, host) && !covers(wide, host) && !helpers.includes(host))
    .sort().map((host) => ({ host, shared: isShared(host) }));
}
