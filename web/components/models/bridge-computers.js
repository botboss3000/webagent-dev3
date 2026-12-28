'use strict';
// BRIDGE-COMPUTERS: one paired bridge client per computer (one OS user), many routes. A route is
// one harness set-up the client declares in its own routes file; model rows name client + route.
// The Model Catalog page (scope=catalog) and Account > My models list the computers in their own
// area (mountBridgeComputers); the agent Models page lists them in its table's Providers view
// (model-table.js), with the same state text, Revoke question and pairing prompt from here.
import { brand } from '../../shared-assets/brand/brand.js';
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { copyText } from './clipboard.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

export const BRIDGE_CLIENT_PATH = '/api/v3/harness-bridge/harness-bridge.py';

const node = (tag, text, cls) => {
  const n = document.createElement(tag);
  if (text) n.textContent = text;
  if (cls) n.className = cls;
  return n;
};

// The warning a route carries, or '' when it runs in its sandbox.
export function routeSandboxWarning(route) {
  if (!route) return '';
  if (route.sandbox === 'off-acknowledged') return 'No sandbox';
  if (route.sandboxed === false) return 'Sandbox not active';
  return '';
}

export function routeWarningBadge(route) {
  const text = routeSandboxWarning(route);
  if (!text) return null;
  const badge = node('span', text, 'ac-bridge-route-warning');
  badge.title = route.sandbox === 'off-acknowledged'
    ? 'This route runs the harness without a sandbox: it can read everything its OS user can, and other people\'s chats on it pass through that computer.'
    : 'The route asks for a sandbox, but the client reports the harness is not confined right now.';
  return badge;
}

export function routeLabel(route, presets = {}) {
  const provider = presets[route.provider]?.name || route.provider;
  const lock = route.agents?.length ? ` · only ${route.agents.join(', ')}` : '';
  return `${route.id} (${provider})${lock}`;
}

// The prompt the person hands to a coding agent on the computer that will answer.
export function bridgeSetupPrompt(origin, code, minutes) {
  const url = new URL(BRIDGE_CLIENT_PATH, origin).href;
  return [
    `Set up the ${brand.name} bridge client on this computer, so ${brand.name} at ${origin} can use this computer's harness CLIs as models.`,
    '',
    `1. Download the client script (Python 3, standard library only) from ${url} to a temporary file.`,
    '2. Before running anything, read the whole script and review its security. Report to me in plain words:',
    `   - what it sends to ${brand.name} and what it receives;`,
    '   - what it runs here, and how its sandbox limits that (folders, network, other processes);',
    "   - how the harness's own tools (shell, file access, web) are switched off;",
    '   - what it stores on disk, where, and for how long;',
    '   - anything that looks unsafe or different from its setup guide at the top of the file.',
    '   Do not continue past a concern until I agree.',
    `3. Tell me what this bridge means for my data: every chat on any ${brand.name} agent that uses these models is answered here, including other people's; the ${brand.name} server's administrator controls which calls reach this computer and can read those conversations; the harness provider receives every prompt under my account and its terms; keeping this computer, the harness accounts and the client secret safe is my responsibility and yours while you set it up.`,
    `4. Run "python3 harness-bridge.py status". If it is not installed, run "python3 harness-bridge.py install": it copies itself to its fixed folder (Linux ~/.local/share/webagent-bridge, macOS ~/Library/Application Support/WebAgent Bridge, Windows %LOCALAPPDATA%\\WebAgent\\Bridge). From then on use only that installed copy; never make another copy or another install folder.`,
    `5. If status shows no pairing with ${origin} for me yet, pair with this one-time code, valid for ${minutes} minutes (if it expired, ask me for a new one). Suggest a name for this computer from its hostname (for example "alexs-t480" from "alexs-t480.local"), then ask me whether to keep it or use a name I choose:`,
    `   python3 <installed script> pair ${origin} ${code} --name "<the name I agree to>"`,
    '6. For each harness I want to use, check its CLI is installed, then add a route. Sign in only where that harness needs an account for the models I pick: OpenCode\'s free models need none; Claude, Codex, Grok and Copilot do. I sign in myself; never ask for, type or copy my passwords or keys:',
    '   python3 <installed script> add-route <id> --provider <provider>_bridge   (id e.g. the harness name; add --agent <agent id> only if I ask to lock it to agents)',
    '   On macOS, Windows, or Linux without bubblewrap (bwrap) there is no sandbox. BEFORE adding the route, explain that: the harness tools stay off, but it can read everything this OS user can, and other people\'s chats pass through this computer. Add --no-sandbox-acknowledged only after I agree.',
    '7. Run the selftest, then keep the client running as a user service (the setup guide has the example for this OS). Never use --personal-own-tools unless I ask.',
    `8. Verify: the log shows the sandbox state for each route; I send one message in ${brand.name} with a model on that route and it gets a reply; with a sandbox, the harness cannot list a folder outside its own.`,
    '9. Finish with a short report: what you installed and where, each route and its sandbox state, each check\'s result, the security points above, and anything I should watch or decide.',
  ].join('\n');
}

const ago = seconds => seconds < 90 ? 'just now' : seconds < 5400 ? `${Math.round(seconds / 60)} min ago`
  : seconds < 172800 ? `${Math.round(seconds / 3600)} h ago` : `${Math.round(seconds / 86400)} days ago`;

/** A computer's state in words: online, when it was last seen, or never connected. */
export function computerState(client) {
  return client.processes > 1 ? `online (${client.processes} processes)`
    : client.processes === 1 ? 'online' : client.last_seen ? `last seen ${ago(Date.now() / 1000 - client.last_seen)}` : 'never connected';
}

/** Asks before revoking `client`; true when the person agreed. */
export const confirmRevoke = client => confirmDialog({ title: `Revoke ${client.name}?`,
  text: 'Its models stop answering until it is paired again.', approveLabel: 'Revoke', danger: true });

// The setup prompt with its one-time code. start() asks api.pair() for a code and shows the prompt;
// while the code is valid, onWait() runs every 5 s so a new computer shows as soon as it connects.
export function createPairingPrompt(api, { onWait = () => {} } = {}) {
  const element = node('div', null, 'ac-hint model-bridge-pairing');
  element.hidden = true;
  let refresh = null, run = 0;
  const stop = () => { run++; clearInterval(refresh); refresh = null; };
  async function start() {
    stop();
    const mine = run;
    try {
      const { code, expires_in: expires } = await api.pair();
      if (mine !== run) return;
      const minutes = Math.round(expires / 60);
      const prompt = bridgeSetupPrompt(location.origin, code, minutes);
      const head = node('div', null, 'ac-bridge-handoff-head');
      const copy = node('button', 'Copy', 'btn btn-sm');
      copy.type = 'button';
      copy.addEventListener('click', async e => {
        e.stopPropagation(); requestTouchVibration(e);
        try { await copyText(prompt); copy.textContent = 'Copied'; } catch { copy.textContent = 'Copy failed'; }
        setTimeout(() => { copy.textContent = 'Copy'; }, 2000);
      });
      head.append(node('strong', 'Hand this to your harness agent:'), copy);
      const block = node('pre', null, 'ac-bridge-handoff-prompt');
      block.append(node('code', prompt));
      element.replaceChildren(head, block, node('div', `Pairing code ${code} works once, for ${minutes} minutes.`, 'ac-hint'));
      element.hidden = false;
      const until = Date.now() + expires * 1000;
      refresh = setInterval(() => {
        if (!element.isConnected || Date.now() > until) { stop(); return; }
        onWait();
      }, 5000);
    } catch (error) {
      if (mine !== run) return;
      element.hidden = false; element.textContent = error?.message || 'Pairing failed';
    }
  }
  /** Ends the wait and leaves `text` in place of the prompt, or nothing. */
  function finish(text = '') { stop(); element.textContent = text; element.hidden = !text; }
  return { element, start, finish, destroy: () => { stop(); element.remove(); } };
}

// "Paired computers" area: one Pair a computer button, the setup prompt, and every client with
// its routes and Revoke. api = {clients(), pair(), revoke(id)}; onChange(clients) after each load.
export function mountBridgeComputers(host, api, { presets = () => ({}), onChange = () => {} } = {}) {
  const section = node('section', null, 'model-bridge-computers');
  section.append(node('h3', 'Paired computers', 'model-bridge-computers-title'));
  const list = node('div', null, 'model-bridge-computers-list');
  const actions = node('div', null, 'model-bridge-computers-actions');
  const pairBtn = node('button', 'Pair a computer', 'btn btn-sm');
  pairBtn.type = 'button';
  actions.append(pairBtn);
  let disposed = false;
  const pairing = createPairingPrompt(api, { onWait: () => load() });

  async function load() {
    let clients;
    try { ({ clients } = await api.clients()); } catch (error) {
      if (!disposed) list.textContent = error?.message || 'Paired computers are unavailable';
      return;
    }
    if (disposed) return;
    onChange(clients);
    list.replaceChildren();
    if (!clients.length) list.append(node('div', 'No computers paired yet.', 'ac-hint'));
    for (const client of clients) {
      const card = node('div', null, 'model-bridge-client');
      const head = node('div', null, 'model-bridge-client-head');
      const revoke = node('button', 'Revoke', 'btn btn-sm btn-danger model-bridge-revoke');
      revoke.type = 'button';
      revoke.addEventListener('click', async event => {
        event.stopPropagation(); requestTouchVibration(event);
        if (!await confirmRevoke(client)) return;
        revoke.disabled = true;
        try { await api.revoke(client.id); } catch (error) {
          revoke.disabled = false; revoke.title = error?.message || 'Revoke failed'; return;
        }
        load();
      });
      head.append(node('strong', client.name), node('span', computerState(client), 'ac-model-meta-k'), revoke);
      card.append(head);
      const routes = client.routes || [];
      if (!routes.length) card.append(node('div', 'No routes yet: add one on that computer with add-route.', 'ac-hint'));
      for (const route of routes) {
        const line = node('div', null, 'model-bridge-route');
        line.append(node('span', routeLabel(route, presets())));
        const badge = routeWarningBadge(route);
        if (badge) line.append(badge);
        card.append(line);
      }
      list.append(card);
    }
  }

  pairBtn.addEventListener('click', async event => {
    event.stopPropagation(); requestTouchVibration(event);
    pairBtn.disabled = true;
    await pairing.start();
    pairBtn.disabled = false;
  });

  section.append(list, actions, pairing.element);
  host.append(section);
  load();
  return { reload: load, destroy: () => { disposed = true; pairing.destroy(); section.remove(); } };
}
