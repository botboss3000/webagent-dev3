#!/usr/bin/env python3
# ============================================================================================
# SETUP GUIDE — for the person or coding agent (for example Claude Code) installing this file
# ============================================================================================
# What it is: the client for an app's "bridge" model (Claude, OpenCode, Kilo, Freebuff, Codex,
# Antigravity, Gemini, Grok and Copilot Bridges). WebAgent queues each model call for this bridge; this script fetches it, runs it on
# this computer with the matching local CLI harness, and posts the answer back. It never runs
# WebAgent's tools itself: it only returns the model's reply and requested tool calls.
#
# Requirements:
#   - Python 3.9+ (standard library only; nothing to pip install).
#   - Claude Bridge: the `claude` CLI on PATH and signed in (`claude` once interactively, or
#     `claude login`). Calls run as `claude -p` with no CLAUDE.md, settings, hooks or skills.
#   - OpenCode Bridge: the `opencode` CLI installed; free models need no sign-in, subscription models
#     do (`opencode auth login`).
#   - Codex Bridge (prototype): the `codex` CLI installed and signed in (`codex login`).
#   - Antigravity Bridge (prototype): the `agy` CLI installed and signed in (run `agy` once). It keeps
#     its sign-in in the system keyring, so the service needs a user session whose keyring is unlocked.
#   - Gemini Bridge (prototype): the `gemini` CLI installed and signed in (run `gemini` once).
#   - Grok Bridge (prototype): xAI's Grok Build CLI `grok` (formerly Cursor; npm i -g @xai-official/grok,
#     not the community grok-cli) signed in (`grok login --device-code`).
#   - Copilot Bridge (prototype): the `copilot` CLI (npm i -g @github/copilot) signed in (`copilot login`).
#     The sandbox hides the desktop keyring, so its sign-in must be a file: set
#     `copilot config storeTokenPlaintext true` before `copilot login` (the file is mode 0600 in ~/.copilot).
#   - Kilo Bridge: the Kilo Code CLI `kilo` (7.8 or later). Install it as
#     ~/.local/opt/kilo/kilo: unpack kilo-<os>-<arch>.tar.gz (.zip on macOS) from
#     https://github.com/Kilo-Org/kilocode/releases there and check the archive's sha256 against
#     the ACP registry (https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json, "kilo");
#     or `npm i -g @kilocode/cli`. Free models need no sign-in; the others do (`kilo auth login`), and only
#     the free ones are listed until then. Some free models may train on prompts: `kilo models --verbose` says so.
#   - Freebuff Bridge: the `freebuff` CLI signed in (run `freebuff` once), Node.js 18+, `script`
#     (util-linux) and the freebuff-acp adapter:
#       git clone https://github.com/nikiz8485/freebuff-acp ~/.local/opt/freebuff-acp
#     This client starts the adapter itself, one per chat; Freebuff Desktop need not be open. Freebuff
#     answers with the model picked in it (/model); the adapter cannot choose one.
#   - Outbound HTTPS to the server it was paired with.
#
# Install (one client per OS user per computer; every harness and agent uses the same place):
#   The script decides the folder itself:
#     Linux    $XDG_DATA_HOME/webagent-bridge   (default ~/.local/share/webagent-bridge)
#     macOS    ~/Library/Application Support/WebAgent Bridge
#     Windows  %LOCALAPPDATA%\WebAgent\Bridge
#   The script lives in <folder>/bin/harness-bridge.py and keeps its state in
#   <folder>/work/harness-bridge/ (pairings in client.json, routes.json, timing log). An older copy
#   elsewhere still works: its state is always ../work/harness-bridge/ next to its own bin/ folder.
#   Setup flow for any person or agent (run each with python3 <this file> ...):
#   1. `status` prints JSON: installed path, version, pairings (never secrets), routes, service
#      state and whether the sandbox is available. Read it before changing anything.
#   2. Not installed: `install` copies this file into <folder>/bin/, creates the folders (0700) and
#      registers a user service that runs `auto` at login (Linux: systemd --user unit
#      webagent-bridge.service; macOS: LaunchAgent live.webagent.bridge; Windows: Task Scheduler
#      task "WebAgent Bridge" at logon). Running it again updates the copy; `--no-service` skips the
#      service. From then on use the installed copy: <folder>/bin/harness-bridge.py.
#   3. No pairing for that server and owner yet: on WebAgent's Models page start adding a model,
#      choose the bridge provider, press "Pair a client" and run within 10 minutes:
#        python3 <folder>/bin/harness-bridge.py pair https://<your server> ABCD-EFGH --name "My laptop" [--label personal]
#      Each code works once and adds one pairing; a second code (for example the administrator Model
#      Catalog and a personal one) adds a second pairing to the same install. The secrets live in
#      work/harness-bridge/client.json (mode 0600); treat it like a password. `unpair CLIENT_ID`
#      forgets one; revoke it on the Models page too.
#   4. `add-route ID --provider opencode_bridge [--pairing CLIENT_ID]... [--agent AGENT_ID]... [--home PATH]`
#      says which harness answers which pairing's calls (all pairings when none is named; only the
#      listed WebAgent agents when --agent is given). Each route keeps its own chat folders and
#      harness work folders, so two routes of one harness never share sessions; --home gives the
#      harness its own sign-in home. `routes` lists them, `remove-route ID` deletes one.
#   5. The human signs in to each harness that needs an account for the models they use (`claude`,
#      `opencode auth login` for subscription models, `codex login`, ...; with --home: HOME=<that path>
#      <cli> login). OpenCode's free models need no sign-in. Never type, copy or print their credentials.
#      `auto` imports OpenCode credentials from the user's own home into every route that has its
#      own --home the first time it runs (best effort; `import-auth` retries it); routes without
#      --home already share the user's own OpenCode home, so nothing is needed there.
#   6. Restart the service (or run `auto`), run `selftest`, then verify: send a message in WebAgent
#      with the bridge model; the reply should arrive and `stats` should count the call.
#
#   Without a service: `python3 <folder>/bin/harness-bridge.py auto` in a persistent terminal. It
#   long-polls forever, one connection per pairing; WebAgent shows the bridge offline within about a
#   minute of it stopping.
#
# Isolation (enforced by this script since bridge hardening, 2026-11-24):
#   WebAgent never runs its tools here: this client only returns the model's reply and the tool
#   calls it asked for, and WebAgent runs those on its own server under its own permissions and
#   approvals. What runs here is the local harness on WebAgent's prompts, and every chat on an agent
#   using this model is answered here, including other members' and website visitors' chats. So:
#   a. Sandbox (OpenCode, Kilo, Codex, Antigravity, Grok, Copilot): `auto` runs every harness process inside bubblewrap,
#      which shows it only the chat's own folder, the harness's own home (sign-in and session
#      store) and the system read-only: no rest of /home, no /var, no Docker socket, a private /tmp
#      and process list. Install it first: Debian/Ubuntu `sudo apt install bubblewrap`. `auto`
#      refuses to start, naming what is missing, when a route with "sandbox": "on" (the default on
#      Linux with bubblewrap) cannot be sandboxed.
#      (systemd's ProtectHome=/PrivateTmp= have no effect in --user units and DynamicUser= is
#      refused there: measured on systemd 261, so they are not used.)
#   b. The harness's own tools stay off: Codex by its feature switches (shell_tool and the other
#      tool families, web search, image viewing); OpenCode paid models "deny", free models "ask"
#      (refused, nobody answers); Kilo "deny"; Grok `--tools mcp__webagent`; Copilot `--available-tools` listing only
#      WebAgent's tools (with "toolSearch": false in its settings.json, so small models take many tools);
#      Antigravity has no switch, so the sandbox is what limits it. Freebuff has none either and its own
#      terminal could read its sign-in: it runs inside the sandbox too, but counts as unsandboxed, so it
#      answers only the owner's chats unless its route is added with --no-sandbox-acknowledged.
#   c. Chats leave nothing on disk: chat folders live in the user's runtime folder (tmpfs), no copy
#      of a request is kept (except for the manual `next`), idle chats are removed after
#      2 hours (cleanup.json), logs name chats by a digest, and no core dumps are written.
#   d. Personal use: `auto --personal-own-tools` runs the harnesses unsandboxed with their own tools
#      as before. WebAgent then sends this client only its link owner's own chats (it reports no
#      sandbox), and the client itself refuses any other. Claude and Gemini are never
#      sandboxed by this script, so they always answer only the owner's chats.
#   e. macOS, Windows, and Linux without bubblewrap have NO sandbox. A route can then only be added
#      with `add-route ... --no-sandbox-acknowledged`, which first prints this warning: the harness runs
#      without any sandbox; its own tools are still switched off by command-line settings where it has
#      them, but nothing else contains it; it can read everything this OS user can; and other people's
#      chats on agents that use this route pass through it. Such routes are reported to WebAgent as
#      "sandbox": "off-acknowledged". Tell the user this before adding one.
#   f. A dedicated home per bridge keeps the harness store apart from your own sessions:
#        add-route ID --provider ... --home ~/webagent-bridge-home
#      then sign the harness in inside that home when it needs an account (the user types their own
#      login; never copy or print credentials for them), e.g. for OpenCode's subscription models:
#      HOME=~/webagent-bridge/home opencode auth login.
#
#   Agents setting this up: check on this computer and tell the user the result of each:
#     - `python3 harness-bridge.py selftest` passes (it runs the real sandbox probe when bwrap exists).
#     - The service log shows "sandbox on for …" after a restart.
#     - Ask the bridge model in WebAgent to list or read a file outside its folder with its own tools
#       (not a WebAgent tool): it gets nothing.
#     - One WebAgent message gets a reply.
#   If a check fails, stop and tell the user before serving calls.
#
# Options: HARNESS_BRIDGE_URL=<origin> overrides the server of a single pairing. Any number of clients,
# and processes of one client, may serve the same bridge provider: each call runs on exactly one of them.
# One install serves every bridge provider and pairing through its routes.
# Updating: an installed service updates itself. Every 10 minutes it downloads the bridge its WebAgent serves,
# installs it when it differs and compiles, and restarts once no call is in flight. By hand: download the file
# again from the Models page, run `install` with it, and restart the service.
# ============================================================================================
"""Harness bridge client: answer WebAgent v3 model calls for one paired bridge provider.

Common to every bridge provider (Claude, OpenCode, Kilo, Freebuff, Codex, Antigravity, Gemini, Grok and
Copilot Bridges).
Download it from a bridge provider on the Models page and run it on the
computer that answers the calls (Python 3 standard library only), then pair it.
Every call is acknowledged before it runs, so any number of clients may serve one
model. WebAgent sends each call's full chat-completions body
and the bridge provider it is for; this client saves it, works out what is new
since the previous call of the same WebAgent chat, and runs that provider's
harness (HARNESSES below).

    status                        JSON: install path, version, pairings (no secrets), routes, service, sandbox
    install [--no-service]        copy this file to the per-OS install folder and register the user service
    pair  URL CODE [--name NAME] [--label LABEL]  add a pairing using the Models page's code
    unpair CLIENT_ID              forget one pairing
    add-route ID --provider P [--pairing CLIENT_ID]... [--agent AGENT_ID]... [--home PATH] [--no-sandbox-acknowledged]
    remove-route ID | routes      delete one route | list them
    next  [--session ID]          wait for the next call; save it, print the delta
    reply CALL_ID FILE|-          post {"content": str, "tool_calls": [{"name", "arguments": {..}}]}
    auto  [--session ID]          answer every call with its provider's harness, resumed per WebAgent chat:
                                  claude_bridge: headless `claude -p` (needs `claude` signed in);
                                  bare: no CLAUDE.md, settings, hooks, memory, skills.
                                  opencode_bridge: `opencode run` (needs `opencode` installed; free models
                                  need no sign-in, subscription models do);
                                  its own tools stay listed but rejected for free models (they require them)
                                  and are hidden for paid ones.
                                  kilo_bridge: `kilo run`, the same way; its own tools are denied;
                                  freebuff_bridge: the freebuff-acp adapter over ACP, one per chat;
                                  the app's tools reach it over MCP; no forks.
                                  codex_bridge (prototype): `codex exec --json`, resumed per chat; own
                                  shell read-only; user config, rules and AGENTS.md ignored.
                                  antigravity_bridge (prototype): `agy --print`, resumed per chat with
                                  --conversation; its own tools are refused (no reviewer); no forks.
                                  gemini_bridge (prototype): `gemini -p`, resumed per chat with --resume;
                                  its own tools excluded; no forks.
                                  grok_bridge (prototype): `grok -p` (Grok Build), resumed per chat with
                                  --resume; only WebAgent's tools (--tools mcp__webagent); no forks.
                                  copilot_bridge (prototype): `copilot -p`, resumed per chat with --resume;
                                  only WebAgent's tools (--available-tools); no forks.
    stats [HOURS]                 summarize auto-mode call timing (work/harness-bridge/timing.jsonl), default 24 h

Session forks (auto mode; Claude, OpenCode, Kilo and Codex): when the CLI can fork a session (Claude Code's
--fork-session, `run --fork` of OpenCode 2.0.32+ and Kilo) this client tells the app so. The app then asks for a
context summary as a fork call: answered from a fork of the chat's session, so it reuses its cached
prefix, without changing the session, state.json or the chat's tool files. After a fold the chat's
next session starts from a checkpoint session holding the summary blocks it shares with the previous
call, so a later fold forks that checkpoint instead of resending them. Freebuff never
forks.

Files live in ../work/harness-bridge/ relative to this script's folder (below: work/harness-bridge/).
Pairings: work/harness-bridge/client.json (mode 0600), {"pairings": [{url, client_id, secret, name, label}]},
written by `pair` (the older single {url, client_id, secret} form is still read). Routes: routes.json.
Server override: $HARNESS_BRIDGE_URL.
Per-chat files: work/harness-bridge/sessions/<webagent-session>/. `usage [--json]` reports what the
bridge keeps on this computer (per-chat folders and the harnesses' session stores); `cleanup [--dry-run]`
runs the clean-up that also runs on its schedule (cleanup.json; daily 03:00 by default).
"""
import base64, calendar, contextlib, ctypes, datetime, difflib, hashlib, hmac, http.client, json, os, queue, re, secrets, shutil, signal, socket, subprocess, sys, tempfile, threading, time, urllib.error, urllib.parse, urllib.request, uuid
from pathlib import Path

try:  # POSIX only; Windows has neither
    import pwd, resource
except ImportError:
    pwd = resource = None

ROOT = Path(__file__).resolve().parent.parent / "work" / "harness-bridge"
LINUX = sys.platform.startswith("linux")
VERSION = "3"  # client protocol: several pairings and routes


def install_dir(platform=None, env=None, home=None):
    """The fixed per-OS install folder, so every harness or agent that sets the bridge up lands in
    the same place: <folder>/bin/harness-bridge.py and <folder>/work/harness-bridge/."""
    platform = platform or sys.platform
    env = os.environ if env is None else env
    home = Path(home or Path.home())
    if platform == "darwin":
        return home / "Library" / "Application Support" / "WebAgent Bridge"
    if platform.startswith("win"):
        return Path(env.get("LOCALAPPDATA") or home / "AppData" / "Local") / "WebAgent" / "Bridge"
    return Path(env.get("XDG_DATA_HOME") or home / ".local" / "share") / "webagent-bridge"


def runtime_dir():
    """Memory-backed folder for everything about chats (their folders, tool files, OpenCode work
    folders): the user's runtime folder (a tmpfs) or /dev/shm, so nothing about a chat is written to
    disk and a reboot or a disk copy yields nothing. One per client folder. Elsewhere than Linux: a
    0700 folder inside the install folder."""
    if not LINUX:
        return ROOT / "runtime"
    base = os.environ.get("XDG_RUNTIME_DIR") or ""
    if not base or not os.path.isdir(base):
        base = "/dev/shm"
    return Path(base) / ("webagent-bridge-" + hashlib.sha256(str(ROOT).encode()).hexdigest()[:12])


RUNTIME = runtime_dir()
SESSIONS = RUNTIME / "sessions"
TIMING = ROOT / "timing.jsonl"
CLIENT = ROOT / "client.json"
ROUTES_FILE = ROOT / "routes.json"
ID_RE = re.compile(r"[A-Za-z0-9_-]{1,64}")
MODEL_ID_RE = re.compile(r"[A-Za-z0-9._/:-]{1,128}")


def parse_pairings(data):
    """client.json -> list of pairings. Reads the new {"pairings": [...]} form and the older single
    {url, client_id, secret} form."""
    data = data or {}
    rows = data.get("pairings") if isinstance(data.get("pairings"), list) else ([data] if data.get("secret") else [])
    out = []
    for row in rows:
        if not (isinstance(row, dict) and row.get("secret") and row.get("client_id") and row.get("url")):
            raise ValueError("client.json: each pairing needs url, client_id and secret")
        out.append({"url": str(row["url"]).rstrip("/"), "client_id": str(row["client_id"]), "secret": row["secret"],
                    "name": row.get("name") or "", "label": row.get("label") or ""})
    return out


def load_pairings():
    pairings = parse_pairings(json.loads(CLIENT.read_text()) if CLIENT.exists() else {})
    if len(pairings) == 1 and os.environ.get("HARNESS_BRIDGE_URL"):
        pairings[0]["url"] = os.environ["HARNESS_BRIDGE_URL"].rstrip("/")
    return pairings


def write_private(path, value):
    """Write JSON atomically with mode 0600."""
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    temp = path.with_name(path.name + f".{os.getpid()}.tmp")
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as file:
        json.dump(value, file, indent=1)
        file.flush()
        os.fsync(file.fileno())
    os.replace(temp, path)


PAIRINGS = load_pairings()
# Names this process to WebAgent: only the process a call was offered to can take and answer it.
INSTANCE = str(uuid.uuid4())
# WebAgent fails an acknowledged call at 30 minutes; a harness stops at 28 and reports it.
HARNESS_SECS = 28 * 60
# Under the server's 60 s offline window (and over its 25 s hold), so a poll that hangs in the
# network path is retried before a waiting call is declared offline.
POLL_TIMEOUT = 35
PREVIEW = 2000  # characters of a long message shown inline; the full text stays in the saved request
# As close to a plain API call as subscription sign-in allows (--bare needs an API key): no
# CLAUDE.md or settings files, hooks, auto-memory, skills or Chrome, and no MCP server but this
# script's stub for WebAgent's tools. The CLI still adds the account email, working directory,
# date and model identity.
# Claude Code defers MCP tool definitions behind a search tool once there are many, so the
# model would see only tool names. WebAgent agents need every schema (to call tools and to
# load their skills by name), so tool search stays off and each call lists the full set the
# server sent; a changed set reaches a resumed session at its next call (the stub rereads
# tools.json), like OpenCode with code mode off (see opencode_config).
CLAUDE_ENV = {"ENABLE_TOOL_SEARCH": "false"}
BARE = ["--setting-sources=", "--settings", '{"autoMemoryEnabled":false}', "--strict-mcp-config",
        "--disable-slash-commands", "--no-chrome"]
AUTO_PROMPT = ("You are the language model behind an agent of an app. Act exactly as that model: follow the "
    "agent instructions and conversation you are given and decide the next assistant turn. The app's tools are "
    "your mcp__harness__* tools (mcp__harness__<name> for the app's tool <name>). Calling one hands it to "
    "the app, which runs it and sends the result in your next message, so after your tool calls end your turn "
    "without waiting. Images are saved as files you may Read. Your final text is the agent's reply.")
OPENCODE_PROMPT = ("You are the language model behind an agent of an app. Act exactly as that model: follow the "
    "agent instructions and conversation you are given and decide the next assistant turn. The app's tools are "
    "your webagent_* tools (webagent_<name> for the app's tool <name>). Calling one hands it to the app, which "
    "runs it and sends the result in your next message, so after your tool calls end your turn without waiting. "
    "To run a command use webagent_shell, never bash; to search, list, read or write files use the app's file "
    "tools (webagent_file_search, webagent_file_list, webagent_file_read, webagent_file_edit, webagent_file_write). "
    "Never use your own tools (bash, grep, glob, list, read, edit, write, patch, webfetch): every use is rejected, "
    "and this computer is not the agent's workspace.")
# The installer puts opencode in ~/.opencode/bin and the snap in /snap/bin, which a systemd PATH usually lacks.
OPENCODE = shutil.which("opencode") or next(
    (str(p) for p in (Path.home() / ".opencode" / "bin" / "opencode", Path("/snap/bin/opencode")) if p.exists()),
    str(Path.home() / ".opencode" / "bin" / "opencode"))
OPENCODE_HOME = RUNTIME / "opencode"
MCP_PREFIX = "webagent_"
KILO = str(Path.home() / ".local" / "opt" / "kilo" / "kilo")
if not Path(KILO).exists():
    KILO = shutil.which("kilo") or KILO


class Flavour:
    """What differs between OpenCode and Kilo Code, a fork of OpenCode 1.x with the same commands and events:
    program, flag that joins a running server, server address prefix and folder parameter. Both are answered by
    the opencode_* functions, which know the program from the chat's work folder (<root>/<name>/<chat>)."""

    def __init__(self, name, cli, attach, api, directory):
        self.name, self.cli, self.attach, self.api, self.directory = name, cli, attach, api, directory
        self.provider = name + "_bridge"
        self.session, self.checkpoint = name + "_session", name + "_checkpoint"
        self.password_env = name.upper() + "_SERVER_PASSWORD"
        self.config_env = name.upper() + "_CONFIG_CONTENT"


OPENCODE_FLAVOUR = Flavour("opencode", OPENCODE, "--server", "/api", "location[directory]")
KILO_FLAVOUR = Flavour("kilo", KILO, "--attach", "", "directory")


def flavour_of(work):
    return KILO_FLAVOUR if Path(work).parent.name == "kilo" else OPENCODE_FLAVOUR


def own_tools(work, model):
    """OpenCode's free models answer only while its own tools are listed ("ask", refused); see opencode_config."""
    return "ask" if flavour_of(work) is OPENCODE_FLAVOUR and model.startswith("opencode/") else "deny"


# Bridge sandbox (bridge hardening, 2026-11-24). Every chat on an agent using this bridge is answered
# here, including other members' and website visitors' chats, so the harnesses whose sandbox is
# measured (SANDBOXED) run each process inside bubblewrap: the system read-only, no /home except
# the chat's own folders and the harness's own home (its sign-in and session store), no /var, no
# /run except DNS (so no Docker socket), a private /tmp, its own process list; the network stays.
# `auto` refuses to start unless check_sandbox() proves this works, unless started with
# --personal-own-tools: then nothing is sandboxed, the harnesses keep their own tools as before, and
# WebAgent (and this client) answer only the link owner's own chats.
SANDBOXED = ("opencode_bridge", "kilo_bridge", "codex_bridge", "antigravity_bridge", "grok_bridge", "copilot_bridge")
HARNESS_NAMES = ("claude_bridge", "opencode_bridge", "kilo_bridge", "freebuff_bridge", "codex_bridge",
                 "antigravity_bridge",
                 "gemini_bridge", "grok_bridge", "copilot_bridge")
SANDBOX = None  # the bwrap path, once check_sandbox() proved it
PERSONAL = False
REAL_HOME = Path(pwd.getpwuid(os.getuid()).pw_dir) if pwd else Path.home()
# Session-bus, agent and display sockets the sandbox must not name (their paths are hidden anyway).
SCRUB_ENV = ("DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "SSH_AUTH_SOCK", "SSH_AGENT_PID", "GPG_AGENT_INFO",
             "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "GNOME_KEYRING_CONTROL")


def confined(routes=None):
    """Bridge providers this process runs inside the sandbox (reported to WebAgent with each poll).
    With routes: the sandboxed providers of those routes whose sandbox is "on"."""
    if PERSONAL or not SANDBOX:
        return []
    if routes is None:
        return list(SANDBOXED)
    return sorted({r["provider"] for r in routes if r["sandbox"] == "on" and r["provider"] in SANDBOXED})


# Routes (routes.json): which harness answers which pairing's calls, for which agents, sandboxed or not.
# Each route has its own chat and work folders under <runtime>/routes/<id>/. The call a thread answers
# carries its route in CURRENT.route (None: an old server's call with no route of its provider here).
SANDBOX_MODES = ("on", "off-acknowledged")
NO_SANDBOX_WARNING = (
    "WARNING: this route runs the harness WITHOUT ANY SANDBOX. Its own tools are still switched off by "
    "command-line settings where it has them, but nothing else contains it: it can read everything this OS "
    "user can read, and other people's chats on agents that use this route pass through it.")


REMOVED_BRIDGES = {"muse_bridge": "Muse"}
IGNORED_ROUTES = set()  # already named on stderr


def validate_routes(data):
    """routes.json -> list of routes, without those of a removed bridge; raises ValueError naming the first
    problem."""
    if not isinstance(data, list):
        raise ValueError("routes.json must be a list")
    seen, out = set(), []
    for row in data:
        if not isinstance(row, dict) or not ID_RE.fullmatch(str(row.get("id", ""))):
            raise ValueError(f"route id must match [A-Za-z0-9_-]{{1,64}}: {row!r}"[:200])
        rid = row["id"]
        if rid in seen:
            raise ValueError(f"duplicate route id {rid}")
        seen.add(rid)
        if row.get("provider") in REMOVED_BRIDGES:
            if rid not in IGNORED_ROUTES:
                IGNORED_ROUTES.add(rid)
                print(f"route {rid}: the {REMOVED_BRIDGES[row['provider']]} bridge was removed; this route is ignored",
                      file=sys.stderr)
            continue
        if row.get("provider") not in HARNESS_NAMES:
            raise ValueError(f"route {rid}: unknown provider {row.get('provider')!r}")
        pairings = row.get("pairings", "all")
        if pairings != "all" and not (isinstance(pairings, list) and all(isinstance(p, str) for p in pairings)):
            raise ValueError(f"route {rid}: pairings must be \"all\" or a list of client ids")
        agents = row.get("agents") or []
        if not (isinstance(agents, list) and all(isinstance(a, str) and ID_RE.fullmatch(a) for a in agents)):
            raise ValueError(f"route {rid}: agents must be a list of agent ids")
        if row.get("sandbox") not in SANDBOX_MODES:
            raise ValueError(f"route {rid}: sandbox must be one of {SANDBOX_MODES}")
        home = row.get("home")
        if home is not None and not (isinstance(home, str) and home):
            raise ValueError(f"route {rid}: home must be a path")
        out.append({"id": rid, "provider": row["provider"], "pairings": pairings, "agents": agents,
                    "sandbox": row["sandbox"], **({"home": home} if home else {})})
    return out


def saved_routes():
    return json.loads(ROUTES_FILE.read_text()) if ROUTES_FILE.exists() else []


def load_routes():
    return validate_routes(saved_routes())


def only_removed_routes():
    """Whether every saved route is for a removed bridge. No routes at all means "answer every bridge", which
    is not what such a computer was set up for."""
    return bool(saved_routes()) and not load_routes()


def routes_of(pairing, routes):
    return [r for r in routes if r["pairings"] == "all" or pairing.get("client_id") in r["pairings"]]


def route_for(call, routes):
    """(route, refusal). A call naming a route is answered only by that route, for its provider and
    (when the route lists agents) one of its agents; a call without one (an older server) uses the
    first route of its provider, or none."""
    name = call.get("route")
    if name is None:
        return next((r for r in routes if r["provider"] == call.get("provider")), None), None
    route = next((r for r in routes if r["id"] == name), None)
    if not route:
        return None, f"unknown route {str(name)[:64]!r}"
    if route["provider"] != call.get("provider"):
        return None, f"route {name} serves {route['provider']}, not {call.get('provider')}"
    if route["agents"] and call.get("agent_id") not in route["agents"]:
        return None, f"route {name} does not serve agent {str(call.get('agent_id'))[:64]!r}"
    return route, None


def current_route():
    return getattr(CURRENT, "route", None)


# Each route's latest limit snapshot (route id, or the provider for a call without a route):
# {"provider", "status": "ok"|"over", "windows": [{"name", "used_percent", "resets_at"}],
#  "detail", "updated"}. Sent with every poll and in each reply's usage as "limits".
LIMITS, LIMITS_LOCK = {}, threading.Lock()


def note_limits(provider, windows=None, status=None, detail=None, key=None):
    """Record what a harness reported about its account's limits for the current route."""
    route = current_route()
    key = key or (route["id"] if route else provider)
    windows = [w for w in windows or [] if isinstance(w.get("used_percent"), (int, float))]
    if status is None:
        status = "over" if any(w["used_percent"] >= 100 for w in windows) else "ok"
    with LIMITS_LOCK:
        LIMITS[key] = {"provider": provider, "status": status, "windows": windows,
                       **({"detail": detail[:260]} if detail else {}), "updated": int(time.time())}


def clear_failed_limit(key):
    """A call that answered proves the account works again: drop an "over" note that only a
    failed call recorded (no reported windows), so the next replies stop carrying it. A harness
    that reports windows keeps its own snapshot."""
    with LIMITS_LOCK:
        snap = LIMITS.get(key)
        if snap and snap["status"] == "over" and not snap["windows"]:
            del LIMITS[key]


def limits_of(keys):
    with LIMITS_LOCK:
        return {key: LIMITS[key] for key in keys if key in LIMITS}


# Each bridge route home's detected model ids, keyed by (provider, harness home):
# {"models": [...], "facts": [...], "tried": unix seconds}. Sent with every poll so WebAgent's Models page lists the
# models the harness offers without a hand-edited provider file. Every lister asks the CLI itself and
# makes no model call. Copilot (CLI 1.0.120) has no listing (its ACP session offers only "auto") and
# freebuff-acp cannot list or pick one, so both keep their provider file's list.
ROUTE_MODELS, ROUTE_MODELS_LOCK = {}, threading.Lock()
MODELS_REFRESH_SECS = 300
MODELS_TIMEOUT_SECS = 30
MAX_ROUTE_MODELS = 512


def model_home(route):
    return Path(route["home"]).expanduser() if route.get("home") else Path.home()


def route_model_key(route):
    return route.get("provider", ""), str(model_home(route))


def parse_opencode_models(text):
    """Valid, unique model ids from `opencode models` output, in order (bounded like the server)."""
    return valid_models(text.splitlines())


def valid_models(ids):
    """Valid, unique model ids in order, bounded like the server."""
    models = []
    for model in ids:
        model = str(model).strip()
        if MODEL_ID_RE.fullmatch(model) and model not in models:
            models.append(model)
            if len(models) >= MAX_ROUTE_MODELS:
                break
    return models


def parse_claude_models(text):
    """Resolved model ids from the `initialize` reply of `claude -p --input-format stream-json`."""
    for line in text.splitlines():
        try:
            reply = json.loads(line).get("response", {}).get("response", {})
        except (ValueError, AttributeError):
            continue
        if isinstance(reply, dict) and isinstance(reply.get("models"), list):
            return valid_models(m.get("resolvedModel") or m.get("value", "")
                                for m in reply["models"] if isinstance(m, dict))
    return []


def parse_codex_models(text):
    """Slugs from `codex debug models` JSON."""
    try:
        rows = json.loads(text).get("models", [])
    except (ValueError, AttributeError):
        return []
    return valid_models(row.get("slug", "") for row in rows if isinstance(row, dict))


def parse_gemini_models(text):
    """Ids from `gemini --list-models`: each model starts an unindented line "id (name)"."""
    return valid_models(m.group(1) for m in re.finditer(r"(?m)^([A-Za-z0-9._/:-]+) \(", text))


def parse_grok_models(text):
    """Ids from `grok models`: indented "* id (default)" or "- id" lines."""
    return valid_models(m.group(1) for m in re.finditer(r"(?m)^\s+[*-] ([A-Za-z0-9._/:-]+)", text))


def parse_agy_models(text):
    """Ids from `agy models`: one "id<TAB>name" line per model."""
    return valid_models(line.split("\t", 1)[0] for line in text.splitlines() if "\t" in line)


def known(row):
    """The fields of a model-facts row the harness really gave."""
    return {key: value for key, value in row.items() if value not in (None, "", [])}


def claude_facts(text):
    """Effort levels from Claude's `initialize` reply; it gives no context limit."""
    for line in text.splitlines():
        try:
            reply = json.loads(line)["response"]["response"]
            return [known({"id": m.get("resolvedModel") or m.get("value"), "efforts": m.get("supportedEffortLevels")})
                    for m in reply["models"]]
        except (ValueError, KeyError, TypeError, AttributeError):
            continue
    return []


def codex_facts(text):
    """Limits, effort levels and input kinds from `codex debug models` JSON."""
    try:
        return [known({"id": m.get("slug"), "name": m.get("display_name"), "context": m.get("context_window"),
                       "input": m.get("input_modalities"), "default_effort": m.get("default_reasoning_level"),
                       "efforts": [level.get("effort") for level in m.get("supported_reasoning_levels") or []]})
                for m in json.loads(text)["models"]]
    except (ValueError, KeyError, TypeError, AttributeError):
        return []


def gemini_facts(text):
    """The "Context limit: N input tokens / M output tokens" line under each `gemini --list-models` id."""
    rows = re.findall(r"(?m)^([A-Za-z0-9._/:-]+) \(.*\n(?:[ \t]+.*\n)*?[ \t]+Context limit: ([\d,]+) input tokens"
                      r" / ([\d,]+) output", text)
    return [{"id": model, "context": int(context.replace(",", "")), "max_output": int(output.replace(",", ""))}
            for model, context, output in rows]


def opencode_facts(rows):
    """Limits and input kinds from OpenCode's own `/api/model` rows; free means every price is zero."""
    facts = []
    for m in rows:
        limit, cost = m.get("limit") or {}, m.get("cost") or []
        facts.append(known({"id": f"{m.get('providerID')}/{m.get('modelID')}", "name": m.get("name"),
                            "context": limit.get("context"), "max_output": limit.get("output"),
                            "input": (m.get("capabilities") or {}).get("input"),
                            "free": bool(cost) and all(not c.get("input") and not c.get("output") for c in cost)
                            or None}))
    return facts


def kilo_rows(text):
    """The model objects in `kilo models --verbose`: each follows a line holding its id."""
    rows, decoder = [], json.JSONDecoder()
    for match in re.finditer(r"(?m)^\S+/\S+\n(?=\{)", text):
        with contextlib.suppress(ValueError):
            rows.append(decoder.raw_decode(text, match.end())[0])
    return rows


def parse_kilo_models(text):
    return valid_models(f"{m.get('providerID')}/{m.get('id')}" for m in kilo_rows(text))


def kilo_facts(text):
    """Limits, input kinds, effort levels and free models from `kilo models --verbose`."""
    facts = []
    for m in kilo_rows(text):
        limit, kinds = m.get("limit") or {}, (m.get("capabilities") or {}).get("input") or {}
        facts.append(known({"id": f"{m.get('providerID')}/{m.get('id')}", "name": m.get("name"),
                            "context": limit.get("context"), "max_output": limit.get("output"),
                            "input": [kind for kind in ("text", "image") if kinds.get(kind)],
                            "efforts": list(m.get("variants") or {}), "free": m.get("isFree") or None}))
    return facts


def kilo_signed_in(home):
    try:
        return bool(json.loads((Path(home) / ".local/share/kilo/auth.json").read_text()))
    except (OSError, ValueError):
        return False


def opencode_model_rows(env):
    """OpenCode's `/api/model` rows from a short-lived private server: only the server lists limits, and it
    answers with an empty list until its providers have loaded."""
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    password = secrets.token_hex(16)
    server = subprocess.Popen([OPENCODE, "serve", "--port", str(port)], cwd=tempfile.gettempdir(),
                              env={**env, "OPENCODE_SERVER_PASSWORD": password}, stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    token = base64.b64encode(f"opencode:{password}".encode()).decode()
    request = urllib.request.Request(f"http://127.0.0.1:{port}/api/model", headers={"Authorization": f"Basic {token}"})
    try:
        deadline = time.time() + MODELS_TIMEOUT_SECS
        while time.time() < deadline and server.poll() is None:
            time.sleep(1)
            try:
                with urllib.request.urlopen(request, timeout=5) as response:
                    rows = json.load(response).get("data") or []
            except (OSError, ValueError):
                continue
            if rows:
                return rows
        return []
    finally:
        with contextlib.suppress(OSError):
            os.killpg(server.pid, signal.SIGKILL)
        server.wait()


# What each harness says about its models beyond their ids, from the same output as the listing.
MODEL_FACTS = {"claude_bridge": claude_facts, "codex_bridge": codex_facts, "gemini_bridge": gemini_facts,
               "kilo_bridge": kilo_facts}
CLAUDE_INIT = '{"type":"control_request","request_id":"models","request":{"subtype":"initialize"}}\n'
MODEL_LISTERS = {
    "opencode_bridge": (lambda: [OPENCODE, "models", "--standalone"], None, parse_opencode_models),
    "kilo_bridge": (lambda: [KILO, "models", "--verbose"], None, parse_kilo_models),
    "claude_bridge": (lambda: ["claude", "-p", "--input-format", "stream-json", "--output-format",
                               "stream-json", "--verbose"], CLAUDE_INIT, parse_claude_models),
    "codex_bridge": (lambda: [CODEX, "debug", "models"], None, parse_codex_models),
    "gemini_bridge": (lambda: [GEMINI, "--list-models"], None, parse_gemini_models),
    "grok_bridge": (lambda: [GROK, "models"], None, parse_grok_models),
    "antigravity_bridge": (lambda: [AGY, "models"], None, parse_agy_models),
}


def harness_models(route):
    """Ask the route's harness CLI, in its sign-in home, which models it offers and what it says about
    them: (ids, facts), both empty when unavailable."""
    lister = MODEL_LISTERS.get(route.get("provider"))
    if not lister:
        return [], []
    command, stdin, parse = lister
    env = {**os.environ, "HOME": str(model_home(route))}
    try:
        done = subprocess.run(command(), input=stdin or "", env=env, capture_output=True, text=True,
                              timeout=MODELS_TIMEOUT_SECS, cwd=tempfile.gettempdir())
    except (OSError, subprocess.TimeoutExpired):
        return [], []
    if done.returncode != 0 and not stdin:
        return [], []
    models = parse(done.stdout)
    if route["provider"] == "opencode_bridge":
        facts = opencode_facts(opencode_model_rows(env)) if models else []
    else:
        facts = MODEL_FACTS.get(route["provider"], lambda text: [])(done.stdout)
    if route["provider"] == "kilo_bridge" and not kilo_signed_in(model_home(route)):
        # Without a sign-in Kilo refuses every paid model of its gateway.
        paid = {fact["id"] for fact in facts if fact["id"].startswith("kilo/") and not fact.get("free")}
        models = [model for model in models if model not in paid]
    return models, [fact for fact in facts if fact.get("id") in models]


def refresh_route_models(routes=None):
    """Refresh each route home's cached model list (at most every MODELS_REFRESH_SECS).
    A failed run keeps the last good list, so a transient CLI error does not empty the picker."""
    routes = load_routes() if routes is None else routes
    seen = set()
    for route in routes:
        if route.get("provider") not in MODEL_LISTERS:
            continue
        key = route_model_key(route)
        if key in seen:
            continue
        seen.add(key)
        with ROUTE_MODELS_LOCK:
            entry = ROUTE_MODELS.get(key)
        if entry and time.time() - entry.get("tried", 0) < MODELS_REFRESH_SECS:
            continue
        models, facts = harness_models(route)
        with ROUTE_MODELS_LOCK:
            previous = ROUTE_MODELS.get(key, {})
            ROUTE_MODELS[key] = {"models": models or previous.get("models", []),
                                 "facts": facts or previous.get("facts", []), "tried": time.time()}


def models_for_route(route, field="models"):
    with ROUTE_MODELS_LOCK:
        entry = ROUTE_MODELS.get(route_model_key(route))
        return list(entry.get(field, [])) if entry else []


def route_report(route):
    row = {"id": route["id"], "provider": route["provider"], "sandbox": route["sandbox"],
           "agents": route["agents"]}
    models = models_for_route(route)
    if models:
        row["models"] = models
        row["model_facts"] = models_for_route(route, "facts")
    return row


def models_scheduler():
    while True:
        try:
            refresh_route_models()
        except Exception as error:  # model detection never stops the client
            print(f"model detection failed ({type(error).__name__})", file=sys.stderr)
        time.sleep(60)


def route_root():
    route = current_route()
    return RUNTIME / "routes" / route["id"] if route else None


def sessions_dir():
    root = route_root()
    return root / "sessions" if root else SESSIONS


def harness_dir(name):
    """The folder with a harness's per-chat work folders, beside the chat folders."""
    return (route_root() or RUNTIME) / name


def opencode_dir():
    return harness_dir("opencode")


def harness_home():
    """The harness's sign-in home: the route's `home` when given, else this user's home."""
    route = current_route()
    return Path(route["home"]).expanduser() if route and route.get("home") else Path.home()


def opencode_auth_count(home):
    """OpenCode credentials stored for `home` (0 if none or unreadable)."""
    db = Path(home) / ".local" / "share" / "opencode" / "opencode.db"
    if not db.exists():
        return 0
    try:
        import sqlite3
        connection = sqlite3.connect(str(db))
        count = connection.execute("select count(*) from credential").fetchone()[0]
        connection.close()
        return count
    except Exception:
        return 0


def opencode_homes_with_routes(routes):
    """The harness homes that need their own OpenCode sign-in: every route with an explicit home."""
    homes = {Path(r["home"]).expanduser() for r in routes if r.get("home")}
    if not homes:
        homes = {REAL_HOME / "webagent-bridge-home" / "opencode"}
    return homes


def maybe_import_opencode_auth(routes=None):
    """OpenCode Go (and other subscription models) are signed in under the user's own OpenCode
    home, but each route with an explicit home runs its harness in an isolated one. Copy the
    credentials once so subscription models work through the bridge without a manual
    export/import. Credentials only: session state is never copied. Best effort; a failure
    leaves a marker and the next `import-auth` can retry."""
    routes = routes if routes is not None else load_routes()
    real_home = REAL_HOME
    if opencode_auth_count(real_home) == 0:
        return  # nothing to import from
    for home in opencode_homes_with_routes(routes):
        if opencode_auth_count(home) > 0:
            continue  # already signed in
        marker = ROOT / ("opencode-auth-imported-" + str(home).replace("/", "_"))
        if marker.exists():
            continue  # tried before; use `import-auth` to retry
        try:
            exported = subprocess.run([OPENCODE, "auth", "export", "--standalone"],
                                     env={**os.environ, "HOME": str(real_home)},
                                     capture_output=True, text=True, timeout=60)
            if exported.returncode != 0 or not exported.stdout.strip():
                marker.write_text("failed: export\n" + exported.stderr[:200])
                continue
            imported = subprocess.run([OPENCODE, "auth", "import", "--standalone"],
                                     env={**os.environ, "HOME": str(home)},
                                     input=exported.stdout, capture_output=True, text=True, timeout=60)
            marker.write_text(("ok\n" if imported.returncode == 0 else "failed: import\n")
                              + imported.stderr[:200])
        except Exception as error:
            try:
                marker.write_text(f"failed: {error}\n")
            except OSError:
                pass


def cmd_import_auth():
    """Copy OpenCode credentials from the user's own home into every route home that lacks them."""
    routes = load_routes()
    homes = opencode_homes_with_routes(routes)
    if opencode_auth_count(REAL_HOME) == 0:
        print("no OpenCode credentials in the user's own home; nothing to import")
        return
    for home in homes:
        before = opencode_auth_count(home)
        if before > 0:
            print(f"{home}: already has {before} credential(s); skipped")
            continue
        try:
            exported = subprocess.run([OPENCODE, "auth", "export", "--standalone"],
                                     env={**os.environ, "HOME": str(REAL_HOME)},
                                     capture_output=True, text=True, timeout=60)
            if exported.returncode != 0 or not exported.stdout.strip():
                print(f"{home}: export failed: {exported.stderr.strip()[:200]}")
                continue
            imported = subprocess.run([OPENCODE, "auth", "import", "--standalone"],
                                     env={**os.environ, "HOME": str(home)},
                                     input=exported.stdout, capture_output=True, text=True, timeout=60)
            if imported.returncode == 0:
                print(f"{home}: imported {opencode_auth_count(home)} credential(s)")
            else:
                print(f"{home}: import failed: {imported.stderr.strip()[:200]}")
        except Exception as error:
            print(f"{home}: {error}")


def sandbox_active(provider):
    route = current_route()
    if route:
        return route["sandbox"] == "on" and provider in confined([route])
    return provider in confined()


def may_answer(call):
    """Someone else's chat is answered only inside the sandbox, or through a route whose owner
    acknowledged it runs unsandboxed; the link owner's own chat anywhere."""
    if call.get("owner_chat") is True:
        return True
    route = current_route()
    if route and route["sandbox"] == "off-acknowledged" and not PERSONAL:
        return True
    return sandbox_active(call.get("provider"))


def real_cli(path):
    """The CLI's real file: a snap's own binary (the /snap/bin launcher needs setuid snap-confine,
    which the sandbox forbids), otherwise the resolved symlink."""
    path = Path(path)
    if str(path).startswith("/snap/bin/"):
        own = Path("/snap") / path.name / "current" / "bin" / path.name
        if own.exists():
            return str(own)
    return str(path.resolve())


def sandbox_args(rw=(), ro=(), home=None, cwd=None, bwrap=None):
    """bubblewrap arguments (ending in --) for one harness process. `rw` and `ro` are the only
    folders or files of the account it sees; later binds win, so a read-only file inside a writable
    folder stays read-only."""
    # --new-session: a harness cannot push keystrokes into a terminal this client was started from
    # (TIOCSTI). /etc stays whole (world-readable files only; see the residual risks in
    # docs/recovery-policy.md): a shorter list was not tested against every harness, so it is not used.
    args = [bwrap or SANDBOX or "bwrap", "--unshare-all", "--share-net", "--die-with-parent", "--new-session",
            "--ro-bind", "/usr", "/usr"]
    for name in ("bin", "lib", "lib32", "lib64", "sbin"):
        top = Path("/" + name)
        if top.is_symlink():
            args += ["--symlink", os.readlink(top), str(top)]
        elif top.is_dir():
            args += ["--ro-bind", str(top), str(top)]
    args += ["--ro-bind", "/etc", "/etc", "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
             "--ro-bind-try", "/snap", "/snap", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
             "--dir", "/var", "--tmpfs", "/var/tmp", "--tmpfs", "/home"]
    if not str(REAL_HOME).startswith("/home/"):
        args += ["--tmpfs", str(REAL_HOME)]
    for path in rw:
        Path(path).mkdir(parents=True, exist_ok=True)
        args += ["--bind", str(path), str(path)]
    for path in ro:
        if Path(path).exists():
            args += ["--ro-bind", str(path), str(path)]
    for name in SCRUB_ENV:
        args += ["--unsetenv", name]
    args += ["--setenv", "HOME", str(home or harness_home())]
    if cwd:
        args += ["--chdir", str(cwd)]
    return args + ["--"]


def sandboxed(command, provider, rw=(), ro=(), home=None, cwd=None):
    """`command` wrapped in the sandbox when this process sandboxes `provider`, else unchanged. Freebuff is
    wrapped whenever a sandbox exists, though it never counts as sandboxed: its own terminal tool cannot be
    switched off and could read the sign-in it runs with."""
    if not (sandbox_active(provider) or (provider == "freebuff_bridge" and SANDBOX)):
        return command
    script = Path(__file__).resolve()
    return sandbox_args(rw, [script, real_cli(command[0]), *ro], home, cwd) + [real_cli(command[0]), *command[1:]]


SANDBOX_PROBE = """import os, sys
home, root = sys.argv[1], sys.argv[2]
seen = [p for p in (root, "/run/docker.sock", "/var/run/docker.sock", "/var/lib", "/run/user/%d/bus" % os.getuid(),
                    home + "/.ssh", home + "/.config", "/root") if os.path.exists(p)]
if os.path.isdir(home) and os.listdir(home):
    seen.append(home + " (not empty)")
open(sys.argv[3] + "/probe", "w").write("ok")
print("visible: " + ", ".join(seen) if seen else "ok")
"""


def check_sandbox():
    """Refuse to serve unless the sandbox really hides the account (or --personal-own-tools); the
    message names what is missing. Also checks that each installed harness can switch its own tools
    off where it has a setting for it."""
    global SANDBOX
    if PERSONAL:
        print("personal-use mode: harnesses run unsandboxed with their own tools as before; the app sends this "
              "client only its owner's own chats", file=sys.stderr)
        return
    routes = load_routes()
    unsandboxed = bool(routes) and all(r["sandbox"] == "off-acknowledged" for r in routes)
    bwrap = shutil.which("bwrap") if LINUX else None
    if not bwrap and unsandboxed:
        codex_check()
        print("no sandbox: every route is acknowledged to run unsandboxed (" + NO_SANDBOX_WARNING + ")",
              file=sys.stderr)
        return
    if not LINUX:
        sys.exit("refusing to start: a route has \"sandbox\": \"on\" but the bubblewrap sandbox exists only on "
                 "Linux. Re-add it with --no-sandbox-acknowledged, or start with --personal-own-tools.")
    if not bwrap:
        sys.exit("refusing to start: bubblewrap (bwrap) is not installed, so the harnesses cannot be sandboxed. "
                 "Install it (Debian/Ubuntu: sudo apt install bubblewrap), or start with --personal-own-tools to "
                 "answer only your own chats unsandboxed.")
    probe = Path(tempfile.mkdtemp(prefix="sandbox-probe-", dir=ensure_runtime()))
    try:
        done = subprocess.run(sandbox_args([probe], home=REAL_HOME, bwrap=bwrap)
                              + [sys.executable, "-I", "-c", SANDBOX_PROBE, str(REAL_HOME), str(ROOT), str(probe)],
                              capture_output=True, text=True, timeout=30)
        result = done.stdout.strip() or done.stderr.strip()[:300] or f"exit {done.returncode}"
        written = (probe / "probe").exists()
    except (OSError, subprocess.TimeoutExpired) as error:
        result, written = str(error), False
    finally:
        shutil.rmtree(probe, ignore_errors=True)
    if result != "ok" or not written:
        sys.exit(f"refusing to start: the sandbox check failed ({result}). Fix bubblewrap (on Ubuntu the "
                 "bwrap-userns-restrict AppArmor profile must allow it), or start with --personal-own-tools.")
    codex_check()
    SANDBOX = bwrap
    for route in routes:
        if route["sandbox"] == "on" and route["provider"] not in SANDBOXED:
            print(f"route {route['id']}: {route['provider']} is not contained by the sandbox, so this route answers "
                  f"only the link owner's own chats; to serve others (Model Catalog models), run `remove-route "
                  f"{route['id']}` and add it again with --no-sandbox-acknowledged", file=sys.stderr)
    print(f"sandbox on for {', '.join(SANDBOXED)}; other bridge providers answer only their owner's chats",
          file=sys.stderr)


def codex_check():
    """Codex's own tools can be switched off only by names this codex lists; refuse without shell_tool."""
    global CODEX_FEATURES
    if Path(CODEX).exists() or shutil.which("codex"):
        features = subprocess.run([CODEX, "features", "list"], capture_output=True, text=True, timeout=60).stdout
        CODEX_FEATURES = [line.split()[0] for line in features.splitlines() if line.split()]
        if "shell_tool" not in CODEX_FEATURES:
            sys.exit("refusing to start: this codex has no shell_tool feature to switch its own shell off; update "
                     "codex, or start with --personal-own-tools.")


def ensure_runtime():
    RUNTIME.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.chmod(RUNTIME, 0o700)
    return RUNTIME


def no_core_dumps():
    """No core files from this client or the harnesses it starts (they inherit the limit), and this
    process cannot be read through ptrace by other processes of the same account."""
    if resource:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    if not LINUX:
        return
    try:
        ctypes.CDLL(None, use_errno=True).prctl(4, 0, 0, 0, 0)  # PR_SET_DUMPABLE = 4
    except (OSError, AttributeError, TypeError):
        pass


def tag(chat):
    """A chat named in logs and timing records: a short digest, never the WebAgent session id."""
    return hashlib.sha256(str(chat).encode()).hexdigest()[:10] if chat else "-"


def opencode_config(work, model, stub=None):
    """Free OpenCode models answer only while the harness lists its own tools, so for them they stay listed
    but "ask" makes the headless run reject every use (never pass --auto). Paid models get "deny", which
    hides them, so the model cannot pick bash over webagent_shell. WebAgent's tools come from this script's
    MCP stub, which records each call for the reply instead of running it; WebAgent's own policy and
    approvals are their only gate. Code Mode is off so the model gets every WebAgent schema as a native
    tool; the skill tool is denied so this computer's skills stay out of the prompt. OpenCode 2.x
    converts the older config layout and drops `codemode`, so this uses the 2.x layout."""
    own = own_tools(work, model)
    command = [sys.executable, "-B", str(Path(__file__).resolve()), "mcp", str(stub or work)]
    if flavour_of(work) is KILO_FLAVOUR:
        # Kilo keeps OpenCode 1.x's layout. "deny" hides its own tools, and its free models accept that.
        return json.dumps({"mcp": {"webagent": {"type": "local", "command": command, "enabled": True}},
                           "agent": {"webagent-bridge": {"mode": "primary", "prompt": OPENCODE_PROMPT,
                                                         "permission": {"*": own, MCP_PREFIX + "*": "allow"}},
                                     "title": {"disable": True}},
                           "share": "disabled", "autoupdate": False, "snapshot": False})
    return json.dumps({
        "mcp": {"servers": {"webagent": {"type": "local", "codemode": False,
                                         "command": command}}},
        "agents": {"webagent-bridge": {"mode": "primary", "system": OPENCODE_PROMPT,
                                       "permissions": [{"action": "*", "resource": "*", "effect": own},
                                                       {"action": "skill", "resource": "*", "effect": "deny"},
                                                       {"action": MCP_PREFIX + "*", "resource": "*", "effect": "allow"}]}}})


def opencode_binds(work, stub=None):
    """What one OpenCode or Kilo process sees: the chat's work (and fork stub) folder, the chat's folder for
    images, and the bridge home's OpenCode store (its sign-in lives in the same database, so it is one
    store per bridge, not per chat)."""
    home, name = harness_home(), flavour_of(work).name
    store = [home / ".local/share" / name, home / ".local/state" / name, home / ".config" / name,
             home / ".cache" / name]
    return [work, *([stub] if stub else []), *store], [sessions_dir() / Path(work).name]


FORK_SUPPORT = None


def fork_support():
    """Bridge providers whose CLI on this computer can fork a session (Claude Code's --fork-session,
    `run --fork` of OpenCode 2.0.32+ and Kilo), checked once per process. Only these get fork calls and
    checkpoint sessions; WebAgent summarizes with its System model for the rest."""
    global FORK_SUPPORT
    if FORK_SUPPORT is None:
        def output(command):
            try:
                done = subprocess.run(command, capture_output=True, text=True, timeout=30)
                return done.stdout + done.stderr
            except (OSError, subprocess.TimeoutExpired):
                return ""
        found = []
        if "--fork-session" in output(["claude", "--help"]):
            found.append("claude_bridge")
        version = re.search(r"(\d+)\.(\d+)\.(\d+)", output([OPENCODE, "--version"]))
        if version and tuple(map(int, version.groups())) >= (2, 0, 32) and "--fork" in output([OPENCODE, "run", "--help"]):
            found.append("opencode_bridge")
        if "--fork" in output([KILO, "run", "--help"]):
            found.append("kilo_bridge")
        if "fork" in output([CODEX, "exec", "--help"]).split("Options:")[0]:
            found.append("codex_bridge")
        FORK_SUPPORT = found
    return FORK_SUPPORT


# Main calls running per WebAgent chat. A fork waits for them, so it copies a settled session.
BUSY, BUSY_LOCK = {}, threading.Condition()


def busy(chat, change):
    with BUSY_LOCK:
        BUSY[chat] = BUSY.get(chat, 0) + change
        if not BUSY[chat]:
            del BUSY[chat]
            BUSY_LOCK.notify_all()


def wait_idle(chat):
    with BUSY_LOCK:
        if not BUSY_LOCK.wait_for(lambda: chat not in BUSY, timeout=HARNESS_SECS):
            raise RuntimeError("the chat's own call did not finish in time to fork its session")


# Client tunables. The server sends the live values (`models-runtime.json`, harness_bridge.client)
# with every poll; these defaults apply until then and with an older server.
HEARTBEAT_SECS = 20
# A call's first beats can reach WebAgent before its acknowledgement lands; the call is still
# merely offered until then, so beating continues for this long instead of writing it off.
ACK_GRACE_SECS = 10
SERVER_IDLE_SECS = 15 * 60
STOP_GRACE_SECS = 5
SETTINGS = {"heartbeat_seconds": "HEARTBEAT_SECS", "stall_seconds": "STALL_SECS", "probe_seconds": "PROBE_SECS",
            "server_idle_seconds": "SERVER_IDLE_SECS", "stop_grace_seconds": "STOP_GRACE_SECS",
            "harness_seconds": "HARNESS_SECS"}


def apply_settings(settings):
    for key, name in SETTINGS.items():
        value = (settings or {}).get(key)
        if isinstance(value, int) and value > 0:
            globals()[name] = value


# One `opencode serve` per chat folder and permission mode, kept warm between calls. A fresh
# `opencode run --standalone` starts the model before its MCP stub connects, so every call's first
# step failed with "Unknown tool" and was repeated (35-80 s each on a long context). Each server is
# its own systemd user unit where available, so it outlives a restart of this client, which then
# reattaches to it through REGISTRY; its password is kept beside it for the same reason.
SERVERS, SERVERS_LOCK = {}, threading.Lock()
REGISTRY = ROOT / "servers.json"
PASSWORD_FILE = ROOT / "server-password"


def password_for(work):
    """Each chat's server has its own password, derived from the client's secret one, so a process in
    one chat's sandbox cannot use another chat's server."""
    return hmac.new(server_password().encode(), str(work).encode(), hashlib.sha256).hexdigest()


def server_password():
    """The warm servers' master password, created on first use (never on import, so tests and source
    checkouts get no file)."""
    global SERVER_PASSWORD
    if SERVER_PASSWORD:
        return SERVER_PASSWORD
    try:
        SERVER_PASSWORD = PASSWORD_FILE.read_text().strip()
        return SERVER_PASSWORD
    except OSError:
        password = secrets.token_hex(24)
        try:
            ROOT.mkdir(parents=True, exist_ok=True)
            fd = os.open(PASSWORD_FILE, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "w") as file:
                file.write(password)
        except OSError:
            pass  # this process still works; servers simply cannot be reattached later
        SERVER_PASSWORD = password
        return password


SERVER_PASSWORD = None


class Unit:
    """A server running as its own systemd user unit."""

    def __init__(self, name):
        self.name = name

    def alive(self):
        try:
            return subprocess.run(["systemctl", "--user", "is-active", "--quiet", self.name],
                                  timeout=10).returncode == 0
        except subprocess.TimeoutExpired:
            return False

    def stop(self):
        try:
            subprocess.run(["systemctl", "--user", "stop", self.name], capture_output=True, timeout=30)
        except subprocess.TimeoutExpired:
            print(f"systemctl stop {self.name} timed out", file=sys.stderr)


class Child:
    """A server running as a child process (no systemd user session)."""

    def __init__(self, process):
        self.process, self.name = process, None

    def alive(self):
        return self.process.poll() is None

    def stop(self):
        stop_server(self.process)


def server_auth(work):
    login = f"{flavour_of(work).name}:{password_for(work)}"
    return {"Authorization": "Basic " + base64.b64encode(login.encode()).decode()}


def server_request(url, path, work, timeout=5, method="GET"):
    flavour = flavour_of(work)
    query = urllib.parse.urlencode({flavour.directory: str(work)})
    request = urllib.request.Request(f"{url}{flavour.api}{path}?{query}", headers=server_auth(work), method=method)
    with urllib.request.urlopen(request, timeout=timeout) as response:
        return json.load(response)


def stub_connected(url, work):
    """True once the chat folder's WebAgent MCP stub is connected on this server."""
    try:
        servers = server_request(url, "/mcp", work)
        if flavour_of(work) is KILO_FLAVOUR:
            return servers["webagent"]["status"] == "connected"
        servers = servers["data"]
    except (OSError, ValueError, KeyError, TypeError):
        return False
    return any(s.get("name") == "webagent" and (s.get("status") or {}).get("status") == "connected" for s in servers)


UNIT_PREFIX = "webagent-opencode-" + hashlib.sha256(str(ROOT).encode()).hexdigest()[:6] + "-"


def start_server(work, model, port, stub=None):
    rw, ro = opencode_binds(work, stub)
    flavour = flavour_of(work)
    pure = ["--pure"] if flavour is KILO_FLAVOUR else []  # none of the user's own Kilo plugins
    command = sandboxed([flavour.cli, "serve", *pure, "--hostname", "127.0.0.1", "--port", str(port)],
                        flavour.provider, rw, ro, cwd=work)
    password = password_for(work)
    config = opencode_config(work, model, stub)
    if shutil.which("systemd-run"):
        name = UNIT_PREFIX + hashlib.sha256(str(stub or work).encode()).hexdigest()[:12] + f"-{port}"
        # The password goes in a 0600 file, not in a command line other processes can list.
        env_file = ensure_runtime() / f"{name}.env"
        fd = os.open(env_file, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w") as out:
            out.write(f"{flavour.password_env}={password}\n")
        try:
            started = subprocess.run(["systemd-run", "--user", "--quiet", "--collect", f"--unit={name}",
                                      f"--working-directory={work}", "--property=KillMode=control-group",
                                      "--property=LimitCORE=0", f"--property=EnvironmentFile={env_file}",
                                      f"--setenv=HOME={harness_home()}", f"--setenv={flavour.config_env}={config}",
                                      *command], capture_output=True, text=True, timeout=30)
        except subprocess.TimeoutExpired:
            started = None
        if started and started.returncode == 0:
            return Unit(name)
    return Child(subprocess.Popen(command, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL, start_new_session=True,
                                  env={**os.environ, "HOME": str(harness_home()), flavour.config_env: config,
                                       flavour.password_env: password}))


def save_registry():
    """Record the unit servers so a restarted client can reattach to them. Caller holds SERVERS_LOCK."""
    rows = {"\0".join(key): {"unit": s["handle"].name, "url": s["url"], "tools": s["tools"], "used": s["used"],
                             "sandboxed": "opencode_bridge" in confined()}
            for key, s in SERVERS.items() if s["handle"].name}
    try:
        temp = REGISTRY.with_suffix(".tmp")
        temp.write_text(json.dumps(rows))
        temp.replace(REGISTRY)
    except OSError:
        pass


def reattach_servers():
    """Adopt servers a previous run of this client left running, only when healthy, started in the
    same sandbox mode and with a chat folder that still exists; stop the rest, and stop this client's
    server units that no registry row names (left by a crash or an older registry)."""
    try:
        rows = json.loads(REGISTRY.read_text())
    except (OSError, ValueError):
        rows = {}
    adopted = set()
    with SERVERS_LOCK:
        for key, row in rows.items():
            work, own = key.split("\0")
            unit = Unit(row["unit"])
            if (row.get("sandboxed", False) == ("opencode_bridge" in confined()) and Path(work).is_dir()
                    and unit.alive() and stub_connected(row["url"], work)):
                SERVERS[(work, own)] = {"handle": unit, "url": row["url"], "tools": row["tools"], "used": time.time()}
                adopted.add(row["unit"])
            else:
                unit.stop()
        save_registry()
    for name in own_units():
        if name not in adopted:
            Unit(name).stop()


def own_units():
    """This client's OpenCode server units that systemd knows about."""
    try:
        listed = subprocess.run(["systemctl", "--user", "list-units", "--all", "--plain", "--no-legend",
                                 UNIT_PREFIX + "*"], capture_output=True, text=True, timeout=15).stdout
    except (OSError, subprocess.TimeoutExpired):
        return []
    return [line.split()[0] for line in listed.splitlines() if line.split() and line.split()[0].startswith(UNIT_PREFIX)]


def opencode_server(work, model, stub=None):
    """URL of a ready server for this chat folder, started on first use and returned only once its
    MCP stub is connected, so the first step already has WebAgent's tools. The stub lists tools.json as
    it was at start, so a changed tool set restarts the server. A fork server (`stub`, its own folder for
    tools.json and calls.jsonl) still runs in the chat folder: OpenCode puts the working folder in its
    system prompt, so only then does a fork's request start like the chat's and reuse its cache."""
    own = own_tools(work, model)
    key = (str(work), own + (":fork" if stub else ""))
    tools = hashlib.sha256(((stub or work) / "tools.json").read_bytes()).hexdigest()
    with SERVERS_LOCK:
        server = SERVERS.get(key)
        if server and server["tools"] == tools and server["handle"].alive():
            server["used"] = time.time()
            return server["url"]
        if server:
            server["handle"].stop()
            del SERVERS[key]
        probe = socket.socket()
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
        probe.close()
        handle = start_server(work, model, port, stub)
        url = f"http://127.0.0.1:{port}"
        deadline = time.time() + 30
        while not stub_connected(url, work):
            if not handle.alive() or time.time() > deadline:
                handle.stop()
                raise RuntimeError(f"{flavour_of(work).name} server did not become ready")
            time.sleep(0.2)
        SERVERS[key] = {"handle": handle, "url": url, "used": time.time(), "tools": tools}
        save_registry()
    # opencode fetches the stub's tool list when its first session starts, too late for that
    # session's first step; one tiny warm-up prompt makes it fetch them before the real call.
    # The warm-up runs without the lock: its turn's dropped-connection retry takes the lock
    # again, and a held non-reentrant lock would turn that into a permanent self-deadlock (11-24).
    # Kilo already has the tools at a session's first step.
    if flavour_of(work) is OPENCODE_FLAVOUR:
        warm_up(url, work, model, stub)
    return url


def run_command(url, work, model):
    """The `run` command that sends one prompt through the chat's own server."""
    flavour = flavour_of(work)
    return [flavour.cli, "run", flavour.attach, url, *(["--dir", str(work)] if flavour is KILO_FLAVOUR else []),
            "--agent", "webagent-bridge", "-m", model, "--format", "json"]


def warm_up(url, work, model, stub=None):
    """One-word prompt on a new server; its result does not matter. It runs through opencode_turn, so
    a failing provider ends it at opencode's first retry instead of after PROBE_SECS of silent retries;
    the real call then reports that failure."""
    command = run_command(url, work, model)
    try:
        opencode_turn(command, "Reply with the single word OK. Do not use tools.", work, model, stub)
    except (HarnessFailure, RuntimeError, Stopped):
        pass


def stop_server(process):
    try:
        if not hasattr(os, "killpg"):
            process.terminate()
            return
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass


def reap_servers():
    """Stop servers idle past SERVER_IDLE_SECS; a call in progress keeps its server's `used` fresh."""
    while True:
        time.sleep(60)
        with SERVERS_LOCK:
            for key, server in list(SERVERS.items()):
                if time.time() - server["used"] > SERVER_IDLE_SECS or not server["handle"].alive():
                    server["handle"].stop()
                    del SERVERS[key]
            save_registry()
        reap_freebuff(SERVER_IDLE_SECS)


def default_pairing():
    """The pairing a request without one uses: the calling thread's, else the first one."""
    pairing = getattr(CURRENT, "pairing", None) or (PAIRINGS[0] if PAIRINGS else None)
    if not pairing:
        sys.exit("not paired: run `harness-bridge.py pair URL CODE` with the code from the Models page")
    return pairing


def pairing_of(call):
    """The pairing a call arrived through (saved as its client id, never its secret)."""
    found = next((p for p in PAIRINGS if p["client_id"] == call.get("_client_id")), None)
    return found or getattr(CURRENT, "pairing", None) or (PAIRINGS[0] if PAIRINGS else None)


class Transient(Exception):
    """A gateway or network failure worth retrying."""


class Gone(Exception):
    """The call is no longer this process's: offered elsewhere, finished or revoked."""


# One kept-alive connection per thread (the poll loop, each call's thread): a new TLS connection costs
# 0.1-0.15 s, and a call makes several requests (ack, heartbeats, reply).
CONNECTIONS = threading.local()


def connection(base, timeout):
    parts = urllib.parse.urlsplit(base)
    held = getattr(CONNECTIONS, "held", None)
    if held is None or held[0] != base:
        if held:
            held[1].close()
        kind = http.client.HTTPSConnection if parts.scheme == "https" else http.client.HTTPConnection
        held = CONNECTIONS.held = (base, kind(parts.netloc, timeout=timeout))
    held[1].timeout = timeout
    if held[1].sock:
        held[1].sock.settimeout(timeout)
    return held[1]


def drop_connection():
    held = getattr(CONNECTIONS, "held", None)
    if held:
        held[1].close()
    CONNECTIONS.held = None


def post(path, body, timeout=60, url=None, pairing=None):
    """POST as `pairing` (its server and secret); `url` alone posts unauthenticated (pairing)."""
    headers = {"Content-Type": "application/json", "User-Agent": "harness-bridge/" + VERSION}
    if url is None:
        pairing = pairing or default_pairing()
        headers["Authorization"] = "Bearer " + pairing["secret"]
        url = pairing["url"]
    # A reply carries the route's latest limits in its usage (shown beside the call's cache share).
    if path == "/api/v3/harness-bridge/reply" and "message" in body:
        route = current_route()
        clear_failed_limit(route["id"] if route else None)
        snapshot = limits_of([route["id"] if route else None]).get(route["id"] if route else None)
        if snapshot:
            body = {**body, "usage": {**(body.get("usage") or {}), "limits": snapshot}}
    # A manual `reply` answers as the process that fetched the call (saved with it).
    data = json.dumps({"instance": INSTANCE, **body}).encode()
    base = url.rstrip("/")
    prefix = urllib.parse.urlsplit(base).path
    for attempt in (1, 2):
        conn = connection(base, timeout)
        reused = conn.sock is not None
        try:
            conn.request("POST", prefix + path, data, headers)
            response = conn.getresponse()
            raw = response.read()
        except (http.client.RemoteDisconnected, BrokenPipeError, ConnectionResetError) as error:
            drop_connection()
            # A kept-alive connection the server already closed: send again on a new one.
            if reused and attempt == 1:
                continue
            raise Transient(str(error))
        except (OSError, http.client.HTTPException) as error:
            drop_connection()
            raise Transient(str(error))
        break
    if response.getheader("Connection", "").lower() == "close":
        drop_connection()
    status = response.status
    if status < 300:
        return json.loads(raw)
    # Any server error is the server's: it restarts during a deploy, so the poll is retried.
    if status >= 500:
        raise Transient(f"HTTP {status}")
    detail = raw[:300].decode(errors="replace")
    if status in (404, 409):
        raise Gone(f"HTTP {status} {detail}")
    sys.exit(f"{path}: HTTP {status} {detail}")


# Harness processes by call id, so a Stop from WebAgent can interrupt the one running that call.
RUNNING, STOPPED, CURRENT = {}, set(), threading.local()
# What each running call's harness is doing, sent with its heartbeat: stage, how long it has
# produced nothing and when it last did. The client owns this knowledge (it watches the harness);
# WebAgent keeps the heartbeat and answer windows as the enforcement, so this is display data.
HEALTH = {}


def note_health(stage=None, **fields):
    """Record the running call's harness state for its next heartbeat; a no-op without a call."""
    call = getattr(CURRENT, "call", None)
    if not call:
        return
    state = HEALTH.setdefault(call, {"stage": "starting", "silent_seconds": 0,
                                     "last_activity_at": int(time.time()), "probed": 0})
    if stage:
        state["stage"] = stage
    for key, value in fields.items():
        if value is not None:
            state[key] = value


def progress_body(call):
    """The heartbeat body: the call id plus whatever the harness watcher last reported."""
    return {"id": call, **HEALTH.get(call, {})}


# Calls WebAgent no longer holds (a heartbeat answered 404 past the acknowledgement grace): the
# failure report is still attempted once, in case the call was merely awaiting its ack.
GONE = set()


class HarnessFailure(RuntimeError):
    """A failure WebAgent should file by where it happened: "upstream" is the harness's own provider
    (overloaded, quota, auth, not responding); "harness" is this client or the harness process."""

    def __init__(self, detail, source="harness", category=None, retry_after=None):
        super().__init__(detail)
        self.source, self.category, self.retry_after = source, category, retry_after


UPSTREAM = re.compile(r"Upstream request failed: (?:\[(?P<code>[\w.-]+)\] )?(?P<text>.*)|\[(?P<bare>[\w.-]+)\] ", re.S)


def classify(error):
    """(category, retry_after) when an error came from the harness's provider, else None. Takes
    opencode's error object ({"type": "provider.…", "status": 503, "message": …}) or its message."""
    structured = isinstance(error, dict)
    message = str(error.get("message", "")) if structured else str(error)
    match = UPSTREAM.search(message)
    lowered = message.lower()
    provider = structured and (str(error.get("type", "")).startswith("provider") or "status" in error)
    if not (match or provider) and not any(k in lowered for k in LIMIT_WORDS):
        return None
    words = " ".join(filter(None, [str(error.get("type", "")) if structured else "", lowered]))
    wait = re.search(r"after (\d+) ?s", words)
    status = error.get("status") if structured else None
    if status in (429, 503, 529) or any(
            k in words for k in ("overload", "capacity", "cap_refused", "rate limit", "rate_limit", "retry shortly")):
        category = "overloaded"
    elif any(k in words for k in ("fund", "usage limit", "limit reached", "limit exceeded", "quota", "billing",
                                  "credits")):
        category = "quota"
    elif any(k in words for k in ("auth", "api key", "unauthorized", "forbidden")):
        category = "auth"
    else:
        category = "upstream"
    return category, int(wait[1]) if wait else None


# Wording a harness uses when its account hit a usage or rate limit (with the reset time, when given).
LIMIT_WORDS = ("usage limit", "rate limit", "limit reached", "limit exceeded", "exceeded your", "quota",
               "out of credits", "insufficient account funds", "try again at", "resets at")


def limit_notice(*outputs):
    """The first message in a harness's whole output (plain lines, or any string field of a JSON
    error or result event; the model's own text is not read) that reports a usage limit, whitespace
    collapsed; None when there is none. WebAgent keeps 300 characters of a failure, so this message
    goes first instead of the output's tail."""
    def strings(value):
        if isinstance(value, dict):
            for item in value.values():
                yield from strings(item)
        elif isinstance(value, list):
            for item in value:
                yield from strings(item)
        elif isinstance(value, str):
            yield value
    for output in outputs:
        for line in (output if isinstance(output, list) else str(output or "").splitlines()):
            try:
                event = json.loads(line) if isinstance(line, str) else line
            except ValueError:
                event = line
            if isinstance(event, dict):
                kind = str(event.get("type") or event.get("event") or "").lower()
                found = list(strings(event)) if any(k in kind for k in ("error", "fail", "result")) else []
            else:
                found = list(strings(event))
            for text in found:
                if any(k in text.lower() for k in LIMIT_WORDS):
                    return " ".join(text.split())[:260]
    return None


def limit_failure(name, code, error, *outputs):
    """A harness's failure, led by its usage-limit message when its output has one."""
    error = limit_notice(error, *outputs) or error
    detail = f"{name} failed ({code}): {error}"
    upstream = classify(error if isinstance(error, (str, dict)) else str(error))
    return HarnessFailure(detail, "upstream", *upstream) if upstream else HarnessFailure(detail)


def error_of(event):
    """An error event's error in OpenCode's form ({"type", "status", "message"}); Kilo nests it under "data"."""
    error = event.get("error") or {"message": str(event)[:300]}
    data = error.get("data") if isinstance(error, dict) else None
    if not isinstance(data, dict):
        return error
    return known({"type": error.get("name"), "message": data.get("message") or str(error)[:300],
                  "status": data.get("statusCode")})


def harness_failure(errors, returncode, stderr, name="opencode"):
    messages = [str(e.get("message", e)) if isinstance(e, dict) else str(e) for e in errors]
    notice = limit_notice(messages, stderr)
    detail = f"{name} failed ({returncode}): {notice or messages or stderr[-300:]}"
    upstream = classify(notice) if notice else next(filter(None, map(classify, errors)), None)
    return HarnessFailure(detail, "upstream", *upstream) if upstream else HarnessFailure(detail)


class Stopped(Exception):
    """WebAgent stopped the call; it wants no ordinary reply. `text` is what the harness had written
    before it was interrupted, sent as a `late` reply that WebAgent shows the user, never the model."""

    def __init__(self, text=""):
        super().__init__("stopped")
        self.text = text


LATE_TEXT_CHARS = 16000


# doc: message-policy#after-stop
def stopped_text(stdout, kind):
    """The reply text an interrupted harness had printed (`kind` "claude" stream-json or "codex"
    exec --json), plus the tool calls it asked for, which WebAgent never ran."""
    texts, tools, partial = [], [], []
    for line in (stdout or "").splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if not isinstance(event, dict):
            continue
        if kind == "claude" and event.get("type") == "stream_event":
            # Text still being written when the harness was interrupted (--include-partial-messages).
            inner = event.get("event") or {}
            delta = inner.get("delta") or {}
            if inner.get("type") == "content_block_delta" and delta.get("type") == "text_delta":
                partial.append(delta.get("text") or "")
        elif kind == "claude" and event.get("type") == "assistant":
            # The finished message, whole: its streamed copy is already counted here. (An
            # interrupted message ends with message_stop but never arrives whole.)
            partial.clear()
            for block in (event.get("message") or {}).get("content") or []:
                if isinstance(block, dict) and block.get("type") == "text" and block.get("text"):
                    texts.append(block["text"])
                elif isinstance(block, dict) and block.get("type") == "tool_use":
                    tools.append(str(block.get("name") or "tool"))
        elif kind == "codex" and event.get("type") == "item.completed":
            item = event.get("item") or {}
            if item.get("type") == "agent_message" and item.get("text"):
                texts.append(item["text"])
    # Only the deltas of a message that never arrived whole are added.
    if "".join(partial).strip():
        texts.append("".join(partial))
    text = "\n\n".join(texts)
    if tools:
        text += ("\n\n" if text else "") + "Tool calls it asked for (not run): " + ", ".join(tools)
    return text[:LATE_TEXT_CHARS]


def interrupt(process, grace=None):
    """Ctrl-C the harness, as its own stop key would; kill it if it is still running after the grace period."""
    def signal_group(sig):
        try:
            if not hasattr(os, "killpg"):  # Windows: no process groups by signal
                process.kill()
                return
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            pass
    if process.poll() is None:
        signal_group(signal.SIGINT)
        threading.Timer(grace or STOP_GRACE_SECS, lambda: process.poll() is None and signal_group(signal.SIGKILL)).start()


def start_harness(command, **options):
    """Start a harness process in its own process group, registered under the call this thread answers.
    A route with its own `home` gives the harness that HOME (the sandbox sets it itself)."""
    route = current_route()
    if route and route.get("home") and "env" not in options:
        options["env"] = {**os.environ, "HOME": str(harness_home())}
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               text=True, start_new_session=True, **options)
    call = getattr(CURRENT, "call", None)
    if call:
        RUNNING[call] = process
        if call in STOPPED:
            interrupt(process)
    return process


def stop_calls(ids):
    for call in ids:
        STOPPED.add(call)
        if call in RUNNING:
            print(f"{call}: stopped by the app; interrupting its harness", file=sys.stderr)
            interrupt(RUNNING[call])


def fetch(session=None, forks=(), pairing=None, routes=None):
    """Long-poll until a call arrives and this process takes it; ride out gateway restarts and network blips.
    An unacknowledged call returns to WebAgent's queue after a minute, so a lost response or ack only delays it.
    `forks` names the providers this process can fork sessions for; only those get fork calls."""
    request = {"session": session} if session else {}
    if forks:
        request["fork"] = list(forks)
    # The providers this process sandboxes: WebAgent sends other people's chats only for these.
    # With routes.json, the routes attached to this pairing (an older server ignores the field).
    attached = None
    if routes:
        attached = routes_of(pairing or {}, routes)
        request["routes"] = [route_report(r) for r in attached]
    request["confined"] = confined(attached)
    while True:
        try:
            if attached:
                # Rebuilt each poll: detected models arrive after the first poll and refresh every 5 minutes.
                request["routes"] = [route_report(r) for r in attached]
                request["limits"] = limits_of([r["id"] for r in attached])
            response = post("/api/v3/harness-bridge/next", request, timeout=POLL_TIMEOUT, pairing=pairing)
            stop_calls(response.get("cancelled") or [])
            apply_settings(response.get("settings"))
            call = response["call"]
        except (Transient, Gone) as error:
            print(f"poll failed ({error}); retrying in 2 s", file=sys.stderr)
            time.sleep(2)
            continue
        if call:
            route, refusal = route_for(call, attached or [])
            if refusal:
                # Not acknowledged and not answered: WebAgent offers it elsewhere after a minute.
                print(f"{call.get('id')}: refused ({refusal}); not answered", file=sys.stderr)
                continue
            call["fetched_at"] = time.time()
            call["instance"] = INSTANCE
            call["_route"] = route
            call["_client_id"] = (pairing or {}).get("client_id")
            # The ack goes out while the harness starts. A call WebAgent no longer offers to this process
            # (taken back, or the ack lost) is stopped here and never replied to; WebAgent offers it again.
            threading.Thread(target=acknowledge, args=(call["id"], pairing), daemon=True).start()
            return call


def acknowledge(call_id, pairing=None):
    try:
        post("/api/v3/harness-bridge/ack", {"id": call_id}, pairing=pairing)
    except (Transient, Gone) as error:
        print(f"{call_id}: not acknowledged ({error}); stopping it", file=sys.stderr)
        GONE.add(call_id)
        stop_calls([call_id])


def cmd_pair(url, code, name, label=""):
    """Add a pairing; a second code for the same server adds a second one (for example the Model
    Catalog's and a personal one)."""
    reply = post("/api/v3/harness-bridge/pair", {"code": code, "name": name}, url=url.rstrip("/"))
    pairings = parse_pairings(json.loads(CLIENT.read_text()) if CLIENT.exists() else {})
    pairings = [p for p in pairings if p["client_id"] != reply["client_id"]]
    pairings.append({"url": url.rstrip("/"), "client_id": reply["client_id"], "secret": reply["secret"],
                     "name": name, "label": label})
    write_private(CLIENT, {"pairings": pairings})
    print(f"paired as client {reply['client_id']} ({len(pairings)} pairing(s)); next: `add-route`, then "
          "restart the service or run `auto`")


def cmd_unpair(client_id):
    pairings = parse_pairings(json.loads(CLIENT.read_text()) if CLIENT.exists() else {})
    kept = [p for p in pairings if p["client_id"] != client_id]
    if len(kept) == len(pairings):
        sys.exit(f"no pairing {client_id}")
    write_private(CLIENT, {"pairings": kept})
    routes = load_routes()
    for route in routes:
        if route["pairings"] != "all":
            route["pairings"] = [p for p in route["pairings"] if p != client_id]
    if routes:
        write_private(ROUTES_FILE, routes)
    print(f"forgot pairing {client_id}; revoke it on the app's Models page too")


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def text_of(content, folder):
    """Render message content; images become saved files."""
    if isinstance(content, str) or content is None:
        return content or ""
    parts = []
    for part in content:
        if part.get("type") == "text":
            parts.append(part.get("text", ""))
        elif part.get("type") == "image_url":
            url = part["image_url"]["url"] if isinstance(part.get("image_url"), dict) else part.get("image_url", "")
            if url.startswith("data:") and ";base64," in url:
                kind, data = url[5:].split(";base64,", 1)
                raw = base64.b64decode(data)
                path = folder / f"image-{hashlib.sha256(raw).hexdigest()[:12]}.{kind.split('/')[-1]}"
                path.write_bytes(raw)
                parts.append(f"[image: {path}]")
            else:
                parts.append(f"[image: {url[:200]}]")
        else:
            parts.append(json.dumps(part)[:PREVIEW])
    return "\n".join(parts)


# Claude serves WebAgent's tools over MCP as mcp__harness__<name>; history written with the bare name
# leads the model to call that name, which Claude refuses with "No such tool available".
CLAUDE_TOOL_PREFIX = "mcp__harness__"


# Write one message as prompt text; past tool calls are named with `prefix` so they match the callable name.
def render(message, folder, full=False, prefix=""):
    role = message.get("role")
    body = text_of(message.get("content"), folder)
    if not full and len(body) > PREVIEW:
        body = body[:PREVIEW] + f"\n… [{len(body) - PREVIEW} more characters in the saved request]"
    calls = "".join(f"\n  → {prefix}{c['function']['name']}({c['function']['arguments']})" for c in message.get("tool_calls") or [])
    label = f"tool result {message.get('tool_call_id', '')}" if role == "tool" else role
    return f"[{label}]\n{body}{calls}"


def tools_of(body):
    return {t["function"]["name"]: t for t in body.get("tools") or [] if t.get("type") == "function"}


def split(body):
    """Leading system/developer messages are the instructions; the rest is the conversation."""
    messages = body.get("messages") or []
    count = next((i for i, m in enumerate(messages) if m.get("role") not in ("system", "developer")), len(messages))
    return messages[:count], messages[count:]


def step_notes(conversation):
    """WebAgent ends a call with its call-scoped notes (mode, publish guidance) as system/developer
    messages after the history; they are new each call and never part of it. Returns the history
    and those notes, so the notes never make the next call look like a rewrite."""
    count = len(conversation)
    while count and conversation[count - 1].get("role") in ("system", "developer"):
        count -= 1
    return conversation[:count], conversation[count:]


def remember(call, keep_copy=False):
    """Work out what is new for this chat. The full request is saved only when something reads it
    (the manual `next`), newest copies only; otherwise no copy of a chat is kept."""
    if not call.get("session"):
        raise RuntimeError("call without a chat id; refused")
    ensure_runtime()
    folder = sessions_dir() / call["session"]
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    state = load_state(folder)
    if not state.get("calls"):
        seed_fork(call, folder, state)
    count = state.get("calls", 0) + 1
    state["calls"] = count
    if keep_copy:
        (folder / "requests").mkdir(exist_ok=True)
        (folder / "requests" / f"{count:04d}-{call['id']}.json").write_text(json.dumps(call, indent=1))
        keep = max(1, int(cleanup_settings()["keep_requests_per_chat"]))
        for old in sorted((folder / "requests").glob("*.json"), key=lambda p: p.stat().st_mtime)[:-keep]:
            old.unlink(missing_ok=True)
    return folder, state, changes(folder, state, call["body"], count)


# The harness session key of each provider whose session a WebAgent fork can continue. OpenCode keeps
# sessions per work folder, so its forks start fresh.
FORK_SEEDS = {"claude_bridge": "claude_session", "codex_bridge": "codex_session"}


def seed_fork(call, folder, state):
    """A WebAgent fork's first call (`webagent_history.fork_of` names the original chat) continues a copy
    of the original's harness session when its conversation extends what that session holds (a fork
    from the newest reply): Claude's session file is copied into this chat's project, and Codex forks
    the thread at the first turn. Otherwise the chat starts fresh with the whole conversation."""
    origin = str(((call.get("body") or {}).get("webagent_history") or {}).get("fork_of") or "")
    key = FORK_SEEDS.get(call.get("provider"))
    if not key or call.get("provider") not in fork_support() or not re.fullmatch(r"[A-Za-z0-9-]{1,128}", origin):
        return
    parent_folder = sessions_dir() / origin
    parent = load_state(parent_folder)
    base = parent.get(key)
    if not base or changes(folder, dict(parent), call["body"], 0)["rewritten"]:
        return
    if key == "claude_session":
        source, target = claude_project(parent_folder), claude_project(folder)
        if not (source / f"{base}.jsonl").exists():
            return
        target.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source / f"{base}.jsonl", target / f"{base}.jsonl")
        if (source / base).is_dir():
            shutil.copytree(source / base, target / base, dirs_exist_ok=True)
    else:
        state["codex_fork_base"] = base
    for name in ("instructions", "tools", "tools_digest", "instructions_text", "tool_schemas", "conversation",
                 "notes_digest"):
        if name in parent:
            state[name] = parent[name]
    state[key] = base
    state["forked_from"] = origin
    print(f"chat {tag(call.get('session'))}: continues a fork of chat {tag(origin)}'s session {base}")


def load_state(folder):
    state_path = folder / "state.json"
    return json.loads(state_path.read_text()) if state_path.exists() else {}


def fork_delta(call):
    """What a fork appends to the chat's session, once the chat's own calls are done. The chat's saved
    state is read, never written: the session it describes stays the chat's."""
    wait_idle(call.get("session"))
    check_stopped()
    folder = sessions_dir() / str(call.get("session"))
    state = load_state(folder)
    return folder, state, changes(folder, dict(state), call["body"], 0)


def fork_plan(state, delta, body, session):
    """Whether a fork call can be answered from a fork of the chat's harness session, and with what delta.
    A background summary is planned at one step, but the chat's own calls go on while it waits: by the
    time the fork runs, the session may already hold later steps. When the fork's history (everything
    but its final summary request) is the start of what the session holds, the fork still works; the
    prompt then names where the planned summary ends, so later steps stay out of it. Refusals name
    their reason so they can be told apart."""
    if not session:
        raise RuntimeError("the chat's session cannot be forked: no harness session yet")
    if delta["instructions"] is not None:
        raise RuntimeError("the chat's session cannot be forked: the instructions changed")
    if delta["tools_changed"]:
        raise RuntimeError("the chat's session cannot be forked: the tools changed")
    if not delta["rewritten"]:
        return delta
    _, conversation = split(body)
    conversation, _ = step_notes(conversation)
    seen, digests = delta["previous"], delta["digests"]
    history = len(digests) - 1
    if history < 1 or len(seen) <= history or digests[:history] != seen[:history]:
        raise RuntimeError("the chat's session cannot be forked: its history differs from this request")
    behind = len(seen) - history
    item = conversation[history - 1]
    content = item.get("content")
    last = content if isinstance(content, str) else json.dumps(content or item.get("tool_calls") or "")
    marker = {"role": "user", "content": (
        f"(Your session continued for {behind} more item(s) after the point this summary covers. Summarize "
        "only the conversation up to and including the item that reads: \"" + " ".join(str(last).split())[:200]
        + "\". Leave everything after it out of the summary.)")}
    return {**delta, "rewritten": False, "new": [marker, conversation[-1]]}


def changes(folder, state, body, count):
    """What is new in `body` since the call `state` records; `state` is updated to this call."""
    instructions, conversation = split(body)
    conversation, notes = step_notes(conversation)
    tools = tools_of(body)
    seen = state.get("conversation", [])
    old_schemas = state.get("tool_schemas", {})
    digests = [digest(m) for m in conversation]
    # WebAgent's history revision moves at every Undo: the session holds undone turns even when the
    # resent conversation still reads as an append (an undone turn that got no reply, resent as is).
    history = body.get("webagent_history") or {}
    revision = history.get("revision")
    undone = revision is not None and state.get("history_revision", revision) != revision
    append = not undone and len(seen) <= len(conversation) and all(d == old for d, old in zip(digests, seen))
    # WebAgent names its latest fold (compaction segment): only a rewrite that brings a new one is a fold,
    # which keeps the harness's checkpoint sessions. A WebAgent that names none counts every rewrite as one.
    folded = bool(seen) and not append and ("fold" not in history or history["fold"] != state.get("fold"))
    delta = {
        "folder": folder, "count": count,
        "instructions": None if digest(instructions) == state.get("instructions") else instructions,
        "tools_added": sorted(set(tools) - set(state.get("tools", []))),
        "tools_removed": sorted(set(state.get("tools", [])) - set(tools)),
        "tools_changed": digest(body.get("tools")) != state.get("tools_digest"),
        # Schemas new or different since the last call, and the previous instructions: a resumed session
        # gets only these as an update instead of restarting (a restart resends everything uncached).
        "tool_updates": [t["function"] for n, t in tools.items() if old_schemas.get(n) != digest(t)],
        "previous_instructions": state.get("instructions_text"),
        "rewritten": bool(seen) and not append, "folded": folded,
        "new": conversation[len(seen):] if append else conversation,
        # The previous call's conversation, for a checkpoint after a rewrite.
        "previous": seen, "digests": digests, "notes": notes,
        # The harness session keeps every prompt it is given, so WebAgent's step guidance goes in only
        # with each new user message and when its text differs from the last copy this session
        # received; other steps of the same turn skip it. A rewrite or a fresh session gets it again.
        "notes_repeated": bool(notes) and bool(seen) and append and digest(notes) == state.get("notes_digest")
                          and not any(m.get("role") == "user" for m in conversation[len(seen):]),
    }
    # A run's closing call ends with a private closer message that WebAgent keeps out of history: the
    # session holds it, but the next call (or a fork) must still read as an append, not a rewrite.
    recorded = digests[:-1] if body.get("webagent_closing") and digests else digests
    state.update(instructions=digest(instructions), tools=sorted(tools), tools_digest=digest(body.get("tools")),
                 instructions_text=[text_of(m.get("content"), folder) for m in instructions],
                 tool_schemas={n: digest(t) for n, t in tools.items()},
                 conversation=recorded)
    # A call without guidance (a run's closing call) leaves the last copy the session has as current.
    if notes:
        state["notes_digest"] = digest(notes)
    if revision is not None:
        state["history_revision"] = revision
    if "fold" in history:
        state["fold"] = history["fold"]
    return delta


def save_state(folder, state):
    (folder / "state.json").write_text(json.dumps(state, indent=1))


def record(call, state, delta, started, ended, output=None):
    """Append one answered call's timing. gap_s runs from this chat's previous reply to this fetch: WebAgent's
    own work between turns plus both 1 s polls (WebAgent noticing the reply, this client picking up the call)."""
    now = time.time()
    last = state.get("replied_at")
    entry = {"at": round(now, 3), "call": call["id"], "chat": tag(call.get("session")), "model": call["body"].get("model"),
             # A new user message starts a turn after idle time, not a between-turns gap.
             "user_turn": any(m.get("role") == "user" for m in delta["new"]),
             "gap_s": round(call["fetched_at"] - last, 3) if last else None,
             "prep_s": round(started - call["fetched_at"], 3), "cli_s": round(ended - started, 3),
             "reply_s": round(now - ended, 3)}
    if output:
        # duration_api_ms accumulates over a resumed CLI session, so only duration_ms is per call.
        entry["cli_inner_s"] = output.get("duration_ms", 0) / 1000
    with open(TIMING, "a") as out:
        out.write(json.dumps(entry) + "\n")
    state["replied_at"] = now


def cmd_stats(hours):
    cutoff = time.time() - hours * 3600
    rows = [json.loads(line) for line in TIMING.read_text().splitlines()] if TIMING.exists() else []
    rows = [r for r in rows if r["at"] >= cutoff]
    turns = [r for r in rows if not r["user_turn"] and r["gap_s"] is not None]
    print(f"{len(rows)} calls in the last {hours:g} h, {len(turns)} between turns of a run")
    metrics = [("gap_s", turns, "reply -> next call fetched (the app's work + both polls)"),
               ("prep_s", rows, "fetched -> CLI started (saving the request)"),
               ("startup_s", [dict(r, startup_s=r["cli_s"] - r["cli_inner_s"]) for r in rows if "cli_inner_s" in r],
                "CLI process start/resume outside its own timer"),
               ("cli_s", rows, "whole CLI run"),
               ("reply_s", rows, "CLI done -> reply accepted")]
    for key, subset, label in metrics:
        values = sorted(r[key] for r in subset if r.get(key) is not None)
        if values:
            pick = lambda q: values[min(len(values) - 1, int(q * len(values)))]
            print(f"{key:10} p50 {pick(.5):7.2f}s  p90 {pick(.9):7.2f}s  total {sum(values):8.1f}s  {label}")


def cmd_next(session):
    call = fetch(session)
    folder, state, delta = remember(call, keep_copy=True)
    save_state(folder, state)
    body = call["body"]
    print(f"CALL {call['id']}  chat {tag(call.get('session'))}  model {body.get('model')}  "
          f"effort {body.get('reasoning_effort', 'default')}  request #{delta['count']}")
    print(f"full request: {folder}/requests/")
    if delta["instructions"] is not None:
        print("\n=== instructions" + (" (changed)" if delta["count"] > 1 else ""))
        for message in delta["instructions"]:
            print(render(message, folder, full=True))
    if delta["tools_added"] or delta["tools_removed"]:
        print(f"\n=== tools  +{delta['tools_added']}  -{delta['tools_removed']}")
    elif delta["tools_changed"]:
        print("\n=== tool schemas changed (same names)")
    print("\n=== context rewritten: full conversation" if delta["rewritten"] else "\n=== new messages")
    for message in delta["new"]:
        print(render(message, folder))


IMITATED = re.compile(r"^\[(?:tool result[^\]\n]*|user|assistant)\][ \t]*$", re.M)


def parse_reply(raw, body):
    """Validate a reply against the call's tools and build the chat-completions message."""
    reply = json.loads(raw)
    tools = tools_of(body)
    calls = []
    for item in reply.get("tool_calls") or []:
        name, arguments = item["name"], item["arguments"]
        if name not in tools:
            sys.exit(f"unknown tool {name!r}; offered: {sorted(tools)}")
        if isinstance(arguments, str):
            arguments = json.loads(arguments)
        calls.append({"id": "call_" + uuid.uuid4().hex[:24], "type": "function",
                      "function": {"name": name, "arguments": json.dumps(arguments)}})
    message = {"role": "assistant", "content": reply.get("content") or ""}
    if calls:
        # Text beside tool calls that copies the transcript's own labels is invented: no result has arrived yet.
        message["content"] = IMITATED.split(message["content"], maxsplit=1)[0].rstrip()
        message["tool_calls"] = calls
    return message


def find_call(call_id):
    for path in SESSIONS.glob(f"*/requests/*-{call_id}.json"):
        return json.loads(path.read_text())
    sys.exit(f"call {call_id} was not fetched by this client")


def cmd_reply(call_id, source):
    raw = sys.stdin.read() if source == "-" else Path(source).read_text()
    call = find_call(call_id)
    print(post("/api/v3/harness-bridge/reply", {"id": call_id, "instance": call.get("instance"),
                                                "message": parse_reply(raw, call["body"])}, pairing=pairing_of(call)))


def prompt_for(call, delta, fresh, listed=True, prefix=""):
    """The text the headless session sees: everything on a fresh session, otherwise only what is new.
    A harness that serves WebAgent's tools over MCP already holds every schema; `listed=False` keeps
    them out of the text (the manual `next` reads them from the prompt)."""
    folder, body = delta["folder"], call["body"]
    lines = []
    if fresh:
        instructions, conversation = split(body)
        conversation = step_notes(conversation)[0]
        lines.append("## Agent instructions\n" + "\n\n".join(text_of(m.get("content"), folder) for m in instructions))
        if listed:
            lines.append("## Tools you may call\n" + json.dumps([t["function"] for t in tools_of(body).values()], indent=1))
        messages = conversation
    else:
        lines += updates(delta, folder, listed)
        messages = delta["new"]
    lines.append("## Conversation" if fresh else "## New since your last turn")
    lines += [render(m, folder, full=True, prefix=prefix) for m in messages]
    if delta.get("notes") and (fresh or not delta.get("notes_repeated")):
        # The text starts with the mode's per-turn label (for example "Harness guidance:").
        lines.append("\n\n".join(text_of(m.get("content"), folder) for m in delta["notes"]))
    return "\n\n".join(lines)


def updates(delta, folder, listed=True):
    """On a resumed session: what changed in the instructions and tools, appended rather than restarting."""
    lines = []
    if delta["instructions"] is not None:
        new = "\n\n".join(text_of(m.get("content"), folder) for m in delta["instructions"]).splitlines()
        old = delta["previous_instructions"]
        if old is None:
            lines.append("## Agent instructions (replace the earlier ones)\n" + "\n".join(new))
        else:
            diff = [l for l in difflib.unified_diff("\n\n".join(old).splitlines(), new, lineterm="", n=1)
                    if not l.startswith(("---", "+++"))]
            lines.append("## Agent instructions updated (diff against the earlier ones; + added, - removed)\n"
                         + "\n".join(diff))
    if delta["tools_removed"]:
        lines.append("## Tools no longer available\n" + ", ".join(delta["tools_removed"]))
    if delta["tool_updates"] and listed:
        lines.append("## Tools added or changed\n" + json.dumps(delta["tool_updates"], indent=1))
    return lines


def resumable(state, key, delta):
    """Restart only when the transcript was rewritten (compaction or edits); other changes are appended."""
    return bool(state.get(key)) and not delta["rewritten"]


# Leading messages worth a checkpoint session (about 1000 tokens); shorter ones are simply resent.
CHECKPOINT_MIN_CHARS = 4000
CHECKPOINT_NOTE = ("(Context checkpoint: the conversation continues in the next message. Reply with only OK "
                   "and call no tools.)")


def checkpoint_setup(state, body):
    """What a checkpoint's cached prefix depends on besides its messages."""
    return digest([state.get("instructions"), state.get("tools_digest"), body.get("model"),
                   body.get("reasoning_effort")])


def checkpoint_plan(state, key, delta, body):
    """A rewritten transcript (after a fold) restarts the chat's session. The leading messages it shares
    with the previous call (after a fold, the earlier summary blocks, which later folds keep) go into a
    checkpoint session, and the turn runs in a fork of it, so the next fold forks the checkpoint instead
    of resending them. None starts fresh as before; otherwise fork `base` (None: start one) after adding
    the messages up to `keep` when `extend`. Other rewrites (an Undo, a changed earlier message) start a
    plain fresh session: a checkpoint pays off only across folds, and a fork tells the model it is a copy."""
    if not delta["folded"]:
        return None
    digests, previous = delta["digests"], delta["previous"]
    keep = 0
    while keep < min(len(previous), len(digests) - 1) and previous[keep] == digests[keep]:
        keep += 1
    base = state.get(key)
    held = len(base["messages"]) if base else 0
    if not (base and base.get("setup") == checkpoint_setup(state, body) and held < len(digests)
            and base["messages"] == digests[:held]):
        base, held = None, 0
    if base and held >= keep:
        return {"base": base, "keep": held, "extend": False}
    if len(json.dumps(split(body)[1][held:keep])) < CHECKPOINT_MIN_CHARS:
        return {"base": base, "keep": held, "extend": False} if base else None
    return {"base": base, "keep": keep, "extend": True}


def checkpoint_prompt(call, plan, folder, prefix=""):
    """The text that turns `plan`'s base (or a new session) into the new checkpoint."""
    body, held = call["body"], len(plan["base"]["messages"]) if plan["base"] else 0
    messages = step_notes(split(body)[1])[0][held:plan["keep"]]
    lines = []
    if not plan["base"]:
        instructions = split(body)[0]
        # Checkpoints are claude and opencode sessions, which hold the tools over MCP.
        lines.append("## Agent instructions\n" + "\n\n".join(text_of(m.get("content"), folder) for m in instructions))
        lines.append("## Conversation")
    else:
        lines.append("## Conversation, continued")
    lines += [render(m, folder, full=True, prefix=prefix) for m in messages]
    lines.append(CHECKPOINT_NOTE)
    return "\n\n".join(lines)


def checkpoint_record(plan, state, delta, body, session):
    return {"session": session, "messages": delta["digests"][:plan["keep"]], "setup": checkpoint_setup(state, body)}


# The harness marks a forked session as a copy whose original may still be running (OpenCode 2.3's
# fork notice); a checkpoint fork is the chat itself, so its first turn says so.
CHECKPOINT_CONTINUED = ("(This is the same chat, continued from a checkpoint after its history was "
                        "compacted. Ignore any notice that this conversation is a fork: no other copy of it is "
                        "running, and the work it started, broker tasks included, is yours to continue.)")


def continued_prompt(call, keep, folder, prefix=""):
    """The turn in a fork of a checkpoint holding the first `keep` messages."""
    messages = split(call["body"])[1][keep:]
    return "\n\n".join([CHECKPOINT_CONTINUED, "## Conversation, continued"]
                       + [render(m, folder, full=True, prefix=prefix) for m in messages])


def mcp_stub(work):
    """Minimal MCP stdio server: lists the call's WebAgent tools and records each call in calls.jsonl."""
    work = Path(work)
    tools = json.loads((work / "tools.json").read_text())
    for line in sys.stdin:
        request = json.loads(line)
        method, rid = request.get("method"), request.get("id")
        if rid is None:
            continue  # notifications need no answer
        if method == "initialize":
            result = {"protocolVersion": request["params"].get("protocolVersion", "2025-06-18"),
                      "capabilities": {"tools": {}}, "serverInfo": {"name": "webagent", "version": "1"}}
        elif method == "tools/list":
            result = {"tools": [{"name": t["name"], "description": t.get("description", ""),
                                 "inputSchema": t.get("parameters") or {"type": "object"}} for t in tools]}
        elif method == "tools/call":
            entry = json.dumps({"name": request["params"]["name"], "arguments": request["params"].get("arguments") or {}})
            log = work / "calls.jsonl"
            # Models sometimes repeat a call while "waiting" for its result; record it once.
            repeat = log.exists() and entry in log.read_text().splitlines()
            if not repeat:
                with open(log, "a") as out:
                    out.write(entry + "\n")
            result = {"content": [{"type": "text", "text": "Already sent. End your turn now." if repeat else
                                   "Sent to the app; its result arrives in your next message. "
                                   "End your turn now unless you have other tool calls to make."}]}
        elif method == "ping":
            result = {}
        else:
            print(json.dumps({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": method}}), flush=True)
            continue
        print(json.dumps({"jsonrpc": "2.0", "id": rid, "result": result}), flush=True)


# A step that streams nothing (no reasoning, text or tool events) for this long is checked with a probe.
STALL_SECS = 120
PROBE_SECS = 30
# Healthy probes in a row with the call itself still silent before the call counts as stuck: the
# provider is up but this call is not progressing, so it fails as "stalled" and WebAgent retries it.
SLOW_PROBES = 2


class StallWatch:
    """Stop at opencode's first provider error (`session.retry.scheduled`), and tell a slow model from
    a dead provider. Any session event on the chat's server is progress;
    after STALL_SECS of silence a one-word probe goes to the same model on the same server. A probe
    that answers means the provider is up and the call is just slow, so waiting continues; one that
    fails or times out ends the call now as an upstream failure instead of after minutes."""

    def __init__(self, server, work, model, process):
        self.server, self.work, self.model, self.process = server, work, model, process
        self.last, self.failure, self.closed, self.response = time.time(), None, False, None
        self.probing, self.slow = False, 0
        threading.Thread(target=self.listen, daemon=True).start()
        threading.Thread(target=self.check, daemon=True).start()

    def listen(self):
        flavour = flavour_of(self.work)
        url = f"{self.server}{flavour.api}/event?directory=" + urllib.parse.quote(str(self.work))
        try:
            self.response = urllib.request.urlopen(urllib.request.Request(url, headers=server_auth(self.work)),
                                                   timeout=HARNESS_SECS)
            for line in self.response:
                if self.closed:
                    break
                if not (line.startswith(b"data:") and (b'"type":"session.' in line or b'"type":"message.' in line)):
                    continue
                if flavour is KILO_FLAVOUR and b'"type":"retry"' in line:
                    status = (json.loads(line[5:]).get("properties") or {}).get("status") or {}
                    # Attempt 0 only says that a dropped connection is back.
                    if status.get("type") == "retry" and status.get("attempt"):
                        self.provider_failed({"error": {"message": str(status.get("message"))}})
                        return
                if b'"type":"session.retry.scheduled"' in line:
                    self.provider_failed(json.loads(line[5:]).get("data") or {})
                    return
                # The probe's own session reports on this server too; only the call's events are progress.
                if not self.probing:
                    self.last, self.slow = time.time(), 0
                    note_health("running", silent_seconds=0, last_activity_at=int(time.time()))
        except Exception:  # closed on purpose, or no stream: the call then runs unwatched
            pass

    def provider_failed(self, data):
        """opencode got an error from its provider and would retry silently with growing gaps (2 s,
        4 s, 8 s, … for minutes). Stop at the first one so WebAgent's own retry policy decides."""
        error = data.get("error") or {}
        upstream = classify(error) or ("upstream", None)
        self.failure = HarnessFailure(f"provider error: {error.get('message', 'unknown')}"[:300], "upstream", *upstream)
        interrupt(self.process)

    def check(self):
        while not self.closed and self.process.poll() is None:
            time.sleep(5)
            if time.time() - self.last < STALL_SECS or self.closed:
                continue
            silent = round(time.time() - self.last)
            note_health("waiting", silent_seconds=silent)
            self.probing = True
            note_health("probing", probed=self.slow + 1)
            try:
                error = self.probe()
            finally:
                self.probing = False
            if error is None:
                self.slow += 1
                if self.slow < SLOW_PROBES:
                    self.last = time.time()
                    continue
                error = (f"the model answers probes but this call produced nothing for {silent} s "
                         f"over {self.slow} probes")
            upstream = classify(error) or ("stalled", None)
            self.failure = HarnessFailure(f"no response for {silent} s and a probe failed: {error}"[:300],
                                          "upstream", *upstream)
            interrupt(self.process)
            return

    def probe(self):
        """None when the model answers a one-word prompt in time, else the error."""
        flavour = flavour_of(self.work)
        command = run_command(self.server, self.work, self.model)
        try:
            rw, ro = opencode_binds(self.work)
            result = subprocess.run(sandboxed(command, flavour.provider, rw, ro, cwd=self.work),
                                    input="Reply with the single word OK. Do not use tools.", cwd=self.work,
                                    capture_output=True, text=True, timeout=PROBE_SECS,
                                    env={**os.environ, "PWD": str(self.work),
                                         flavour.password_env: password_for(self.work)})
        except subprocess.TimeoutExpired:
            return f"probe got no answer within {PROBE_SECS} s"
        events = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
        errors = [str(error_of(e).get("message", e))[:200] for e in events if e.get("type") == "error"]
        if errors or not any(e.get("type") == "text" for e in events):
            return " ".join(errors) or f"probe failed ({result.returncode})"
        return None

    def close(self):
        """Stop watching at once. Closing the response directly waits for the reader thread, which sits
        in a read until the server's next keep-alive (about 15 s later), so the socket is shut down first."""
        self.closed = True
        if self.response:
            sock = getattr(getattr(getattr(self.response, "fp", None), "raw", None), "_sock", None)
            try:
                if sock:
                    sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            threading.Thread(target=self.response.close, daemon=True).start()


# OpenCode's own server sometimes drops a connection ("socket connection was closed unexpectedly"); the
# next `opencode run` on it then fails writing its prompt (broken pipe). One retry gets a fresh connection.
DROPPED = ("socket connection was closed unexpectedly", "Broken pipe")


def opencode_turn(command, prompt, work, model, stub=None):
    """`opencode_turn_once`, run again once when OpenCode dropped its connection before any tool call was
    recorded (the stub only records calls; WebAgent runs them, so a retry repeats no effect)."""
    try:
        return opencode_turn_once(command, prompt, work, model, stub)
    except (BrokenPipeError, RuntimeError) as error:
        calls = (stub or work) / "calls.jsonl"
        recorded = calls.exists() and calls.stat().st_size
        if recorded or not any(text in str(error) or isinstance(error, BrokenPipeError) and text == "Broken pipe"
                               for text in DROPPED):
            raise
        print(f"opencode dropped its connection ({str(error)[:120]}); restarting its server and retrying once",
              file=sys.stderr)
        # The server process can stay alive with its connection gone, so it is replaced, not reused.
        attach = flavour_of(work).attach
        if attach in command:
            at = command.index(attach) + 1
            with SERVERS_LOCK:
                for key, server in list(SERVERS.items()):
                    if server["url"] == command[at]:
                        server["handle"].stop()
                        del SERVERS[key]
            command = command[:at] + [opencode_server(work, model, stub)] + command[at + 1:]
        return opencode_turn_once(command, prompt, work, model, stub)


def opencode_turn_once(command, prompt, work, model, stub=None):
    """Run one `opencode run`; return its session id, the final text and token usage.

    The run stops at the end of the first step that called a WebAgent tool: the stub only records the call,
    so any further step is the model winding down (30-45 s each on a long context). The next call resumes
    the session with the tool's real result."""
    # The prompt goes on stdin: a fresh session's full history can exceed the 128 KiB argument cap.
    # `opencode run` takes its directory from PWD, not the process cwd; without it every chat is /home/ar.
    started_ms = time.time() * 1000
    note_health("starting", silent_seconds=0, last_activity_at=int(time.time()), probed=0)
    rw, ro = opencode_binds(work, stub)
    flavour = flavour_of(work)
    process = start_harness(sandboxed(command, flavour.provider, rw, ro, cwd=work), cwd=work,
                            env={**os.environ, "PWD": str(work), flavour.password_env: password_for(work)})
    stop = lambda: interrupt(process)
    timer = threading.Timer(HARNESS_SECS, stop)
    timer.start()
    stderr = []
    threading.Thread(target=lambda: stderr.append(process.stderr.read()), daemon=True).start()
    process.stdin.write(prompt)
    process.stdin.close()
    server = command[command.index(flavour.attach) + 1] if flavour.attach in command else None
    watch = StallWatch(server, work, model, process) if server else None
    session, texts, usage, errors, stopped = None, {}, {"input": 0, "output": 0, "cached": 0}, [], False
    try:
        for line in process.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            session = event.get("sessionID") or session
            part = event.get("part") or {}
            if event.get("type") in ("text", "step_finish"):
                note_health("running", silent_seconds=0, last_activity_at=int(time.time()))
            if event.get("type") == "text":
                texts.setdefault(part.get("messageID"), []).append(part.get("text", ""))
            elif event.get("type") == "step_finish":
                tokens = part.get("tokens") or {}
                cache = tokens.get("cache") or {}
                # Each step is one request; the last one's prompt is the size WebAgent's request
                # reached (earlier steps repeat it), so prompt counts are kept, not summed.
                usage["input"] = tokens.get("input", 0) + cache.get("read", 0) + cache.get("write", 0)
                usage["output"] += tokens.get("output", 0)
                usage["cached"] = cache.get("read", 0)
                usage["cache_write"] = cache.get("write", 0)
                if ((stub or work) / "calls.jsonl").exists() and ((stub or work) / "calls.jsonl").stat().st_size:
                    stopped = True
                    stop()
                    break
            elif event.get("type") == "error":
                errors.append(error_of(event))
        process.wait()
    finally:
        timer.cancel()
        stop()
        if watch:
            watch.close()
        HEALTH.pop(getattr(CURRENT, "call", None), None)
    check_stopped()
    if watch and watch.failure:
        raise watch.failure
    if errors or not session or (process.returncode and not stopped):
        raise harness_failure(errors, process.returncode, "".join(stderr), flavour.name)
    if server and not (usage["input"] or usage["output"]):
        usage = session_usage(server, session, work, started_ms) or usage
    # Every assistant message of the turn reaches WebAgent: a sentence written before the tool
    # calls is the agent's progress note.
    return session, "\n\n".join("".join(parts) for parts in texts.values() if "".join(parts).strip()), usage


def session_usage(server, session, work, since_ms):
    """Token usage of the session's model replies since `since_ms`, read from its server. `opencode run
    --format json` often prints no step_finish event (2.0.32 printed only text), which lost most calls'
    usage. The newest reply gives the prompt and cache counts (earlier steps repeat it); outputs are summed."""
    try:
        messages = server_request(server, "/session/" + urllib.parse.quote(session) + "/message", work)
        messages = messages["data"] if isinstance(messages, dict) else [m["info"] for m in reversed(messages)]
    except (OSError, ValueError, KeyError, TypeError):
        return None
    return steps_usage(messages, since_ms)


def steps_usage(messages, since_ms):
    """Usage in `session_usage`'s shape from server messages listed newest first; None when none qualify."""
    steps = [m["tokens"] for m in messages
             if isinstance(m.get("tokens"), dict) and (m.get("time") or {}).get("created", 0) >= since_ms]
    if not steps:
        return None
    cache = steps[0].get("cache") or {}
    return {"input": steps[0].get("input", 0) + cache.get("read", 0) + cache.get("write", 0),
            "output": sum(step.get("output", 0) for step in steps),
            "cached": cache.get("read", 0), "cache_write": cache.get("write", 0)}


def opencode_usage(usage):
    """Chat-completions usage for the `opencode run` that answered the call (its last step's prompt; checkpoint
    runs are not the call's request); None when it reported none (some models report no step usage). Cache
    reads are reported apart so WebAgent records them."""
    total = usage
    if not (total["input"] or total["output"]):
        return None
    return {"prompt_tokens": total["input"], "completion_tokens": total["output"],
            "total_tokens": total["input"] + total["output"],
            "prompt_tokens_details": {"cached_tokens": total["cached"], "cache_write_tokens": total.get("cache_write", 0)}}


def opencode_calls(work):
    calls = [json.loads(line) for line in (work / "calls.jsonl").read_text().splitlines()] \
        if (work / "calls.jsonl").exists() else []
    return [{"name": c["name"].removeprefix(MCP_PREFIX), "arguments": c["arguments"]} for c in calls]


def with_images(command, prompt):
    for image in re.findall(r"\[image: (/[^\]]+)\]", prompt):
        command = command + ["-f", image]
    return command


def answer_opencode(call, folder, state, delta):
    """Answer an OpenCode or Kilo call through the chat's own warm server."""
    work = harness_dir(call["provider"].removesuffix("_bridge")) / folder.name
    flavour = flavour_of(work)
    body = call["body"]
    model = body.get("model", "")
    fresh = not resumable(state, flavour.session, delta)
    work.mkdir(parents=True, exist_ok=True)
    (work / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    server = opencode_server(work, model)
    # A session the store no longer has (cleaned up, or a store moved by the sandbox) would resume as
    # an empty session of that id: start fresh with the whole conversation instead.
    if not fresh and not opencode_session_exists(server, work, state[flavour.session]):
        fresh = True
    prompt = prompt_for(call, delta, fresh, listed=False)
    run = run_command(server, work, model)
    if flavour is KILO_FLAVOUR and body.get("reasoning_effort"):
        run += ["--variant", body["reasoning_effort"]]
    command = run + ([] if fresh else ["-s", state[flavour.session]])
    plan = checkpoint_plan(state, flavour.checkpoint, delta, body) \
        if fresh and flavour.provider in fork_support() else None
    # The work folder is outside this repository: OpenCode would otherwise load the enclosing git project.
    (work / "calls.jsonl").unlink(missing_ok=True)
    started = time.time()
    if plan:
        try:
            base = plan["base"]
            if plan["extend"]:
                text = checkpoint_prompt(call, plan, folder)
                made, _, _ = opencode_turn(
                    with_images(run + (["-s", base["session"], "--fork"] if base else []), text), text, work, model)
                base = state[flavour.checkpoint] = checkpoint_record(plan, state, delta, body, made)
                (work / "calls.jsonl").unlink(missing_ok=True)
            command = run + ["-s", base["session"], "--fork"]
            prompt = continued_prompt(call, len(base["messages"]), folder)
        except (HarnessFailure, RuntimeError) as error:
            # A checkpoint is an optimization: without one the turn starts fresh as before.
            print(f"{call['id']}: checkpoint skipped ({str(error)[:200]})", file=sys.stderr)
            state.pop(flavour.checkpoint, None)
            (work / "calls.jsonl").unlink(missing_ok=True)
            plan = None
    try:
        session, text, usage = opencode_turn(with_images(command, prompt), prompt, work, model)
    except (HarnessFailure, RuntimeError) as error:
        if not plan or getattr(error, "source", None) == "upstream":
            raise
        # The checkpoint could not be forked (for example its session is gone): start fresh once.
        print(f"{call['id']}: checkpoint fork failed ({str(error)[:200]}); starting fresh", file=sys.stderr)
        state.pop(flavour.checkpoint, None)
        (work / "calls.jsonl").unlink(missing_ok=True)
        prompt = prompt_for(call, delta, True, listed=False)
        session, text, usage = opencode_turn(with_images(run, prompt), prompt, work, model)
    ended = time.time()
    calls = opencode_calls(work)
    message = parse_reply(json.dumps({"content": text, "tool_calls": calls}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": opencode_usage(usage)}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    replaced = state.get(flavour.session)
    state[flavour.session] = session
    save_state(folder, state)
    # A rewrite or checkpoint gave the chat a new main session; the old one is no longer used.
    keep = {session, (state.get(flavour.checkpoint) or {}).get("session")}
    if replaced and replaced not in keep:
        delete_opencode_session(replaced, work, run[run.index(flavour.attach) + 1])
    print(f"{call['id']}: answered chat {tag(call.get('session'))} with {body.get('model')} "
          f"({'fresh' if fresh else 'resumed'} session {session}, {len(calls)} tool call(s))")


def opencode_session_exists(server, work, session):
    """Whether `session` is visible on `server`; `run -s` would otherwise start an empty session of that id."""
    try:
        return session in json.dumps(server_request(server, "/session/" + urllib.parse.quote(session), work))
    except (OSError, ValueError):
        return False


def fork_opencode(call):
    """Answer a fork call from a fork of the chat's OpenCode or Kilo session, on the chat's own fork server: it runs
    in the chat folder, so the fork's request starts like the chat's and reads its cache, but keeps its
    tool files in its own stub folder, so the chat's server, session, state and tool files are left as
    they are."""
    folder, state, delta = fork_delta(call)
    body = call["body"]
    model = body.get("model", "")
    root = harness_dir(call["provider"].removesuffix("_bridge"))
    work = root / folder.name
    session = state.get(flavour_of(work).session)
    delta = fork_plan(state, delta, body, session)
    stub = root / (folder.name + ".fork")
    work.mkdir(parents=True, exist_ok=True)
    stub.mkdir(parents=True, exist_ok=True)
    (stub / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (stub / "calls.jsonl").unlink(missing_ok=True)
    server = opencode_server(work, model, stub)
    if not opencode_session_exists(server, work, session):
        raise RuntimeError(f"the chat's {flavour_of(work).name} session is not visible to its fork server")
    prompt = prompt_for(call, delta, False, listed=False)
    command = run_command(server, work, model) + ["-s", session, "--fork"]
    forked, text, usage = opencode_turn(with_images(command, prompt), prompt, work, model, stub)
    calls = opencode_calls(stub)
    message = parse_reply(json.dumps({"content": text, "tool_calls": calls}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": opencode_usage(usage)}, pairing=pairing_of(call))
    print(f"{call['id']}: answered a fork of chat {tag(call.get('session'))} (session {session} -> {forked})")
    # WebAgent accepted the summary; the fork is spent.
    if forked and forked != session:
        delete_opencode_session(forked, work, server)


def check_stopped(text=lambda: ""):
    """Raise Stopped when WebAgent stopped this call; `text` gives what the harness had written."""
    if getattr(CURRENT, "call", None) in STOPPED:
        raise Stopped(text())


def heartbeat(call, done, pairing=None):
    """Tell WebAgent this call is still running, now and every HEARTBEAT_SECS. A server that no
    longer holds the call answers 404 and ends the beating, once its acknowledgement had time to
    land: the ack is sent in parallel, so the first beats can arrive while the call is merely
    offered (and a beat that gave up there would also swallow the harness's failure report)."""
    started = time.time()
    while not done.is_set():
        try:
            post("/api/v3/harness-bridge/progress", progress_body(call), pairing=pairing)
        except Gone:
            if time.time() - started < ACK_GRACE_SECS:
                done.wait(1)
                continue
            GONE.add(call)
            return
        except Transient:
            pass
        done.wait(HEARTBEAT_SECS)


def answer(call):
    """Run the call's harness; on any failure tell WebAgent at once, so the run retries instead of waiting."""
    track(1)
    CURRENT.call = call["id"]
    CURRENT.route = call.get("_route")
    CURRENT.pairing = pairing_of(call)
    done = threading.Event()
    threading.Thread(target=heartbeat, args=(call["id"], done, CURRENT.pairing), daemon=True).start()
    try:
        if call.get("fork"):
            forker = FORKERS.get(call.get("provider"))
            if not forker or call.get("provider") not in fork_support():
                raise RuntimeError(f"no session fork for {call.get('provider')} on this client")
            forker(call)
            return
        harness = HARNESSES.get(call.get("provider"))
        if not harness:
            raise RuntimeError(f"no harness for {call.get('provider')} on this client")
        # Someone else's chat is answered only inside the sandbox (WebAgent never sends one otherwise;
        # this is the client's own check of the same rule).
        if not may_answer(call):
            raise RuntimeError(f"refused: this client runs {call.get('provider')} outside the bridge sandbox, "
                               "so it answers only the link owner's own chats")
        folder, state, delta = remember(call)
        busy(call.get("session"), 1)
        try:
            harness(call, folder, state, delta)
        finally:
            busy(call.get("session"), -1)
    except Stopped as stop:
        if stop.text and call["id"] not in GONE:
            # WebAgent shows this to the user under "Completed after the stop request"; an older
            # server refuses it, which changes nothing.
            try:
                post("/api/v3/harness-bridge/reply", {"id": call["id"], "late": True,
                                                       "message": {"role": "assistant", "content": stop.text}},
                     pairing=pairing_of(call))
                print(f"{call['id']}: stopped; sent the {len(stop.text)} characters it had written", file=sys.stderr)
            except (Gone, Transient):
                print(f"{call['id']}: stopped; its written text was not taken", file=sys.stderr)
        else:
            print(f"{call['id']}: stopped; no reply sent", file=sys.stderr)
    except (Exception, SystemExit) as error:
        detail = str(error)[:300] or type(error).__name__
        # The journal gets the kind of failure only; its text (which may quote a chat) goes to WebAgent.
        print(f"{call['id']}: failed ({type(error).__name__}, {len(detail)} characters reported to the app)",
              file=sys.stderr)
        source = {"source": error.source, "category": error.category, "retry_after": error.retry_after} \
            if isinstance(error, HarnessFailure) else {"source": "harness"}
        if isinstance(error, HarnessFailure) and error.category == "quota":
            note_limits(call.get("provider"), status="over", detail=detail)
        # Always try: a call marked gone by an early heartbeat may still be waiting (its ack had
        # not landed), and a real failure must never be swallowed by that race.
        try:
            post("/api/v3/harness-bridge/reply", {"id": call["id"], "error": detail, **source}, pairing=pairing_of(call))
        except Gone:
            print(f"{call['id']}: the app no longer waits for this call; failure not reported", file=sys.stderr)
        except Transient as failure:
            print(f"{call['id']}: could not report the failure ({failure})", file=sys.stderr)
    finally:
        track(-1)
        done.set()
        RUNNING.pop(call["id"], None)
        STOPPED.discard(call["id"])
        GONE.discard(call["id"])


def claude_settings(folder):
    """The per-call `--settings`: no auto memory, and Read only inside the chat folder (where the call's images are
    saved). dontAsk refuses every other tool use instead of asking, so a file outside the folder cannot be read."""
    return json.dumps({"autoMemoryEnabled": False,
                       "permissions": {"defaultMode": "dontAsk",
                                       "allow": [f"Read(/{Path(folder).resolve()}/**)"]}})


def claude_command(body, stub, folder=None):
    """`claude -p` for one call. The MCP stub serves the tools in stub/tools.json and records calls in
    stub/calls.jsonl; checkpoints and forks pass the same arguments, so the cached prefix matches. folder is
    the chat folder the call runs in (the stub's by default); Read reaches only that folder."""
    # The CLI reserves the server name "webagent" and silently skips it.
    mcp = {"mcpServers": {"harness": {"command": sys.executable,
                                      "args": ["-B", str(Path(__file__).resolve()), "mcp", str(stub)]}}}
    # Partial messages stream the reply as it is written, so a stopped call can hand it back.
    command = ["claude", "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
               "--system-prompt", AUTO_PROMPT,
               "--tools", "Read", "--max-turns", "1",
               "--mcp-config", json.dumps(mcp), "--allowedTools", "mcp__harness", "--model", body.get("model", ""),
               *BARE, "--permission-mode", "dontAsk"]
    # BARE holds one --settings value; this call's, with the folder's Read rule, replaces it in place.
    command[command.index("--settings") + 1] = claude_settings(folder or stub)
    if body.get("reasoning_effort"):
        command += ["--effort", body["reasoning_effort"]]
    return command


# Runs one model message may take when it opens images or calls tools Claude refuses (see run_claude).
CLAUDE_RUNS = 20


def run_claude(command, prompt, folder, stub=None):
    """One model message from `claude -p`, as its JSON output. The run ends with the message that calls tools
    (--max-turns 1): WebAgent's results only come with the next prompt, and a model asked to go on before that
    wrote invented "[tool result …]" text and judged on it (12-23, issue 536). When no call reached WebAgent
    (the model opened an image itself, or used a name Claude refuses) the same session goes on, because that
    answer is already there. stub is the folder this run records its calls in, the chat folder by default."""
    started = time.time()
    for _ in range(CLAUDE_RUNS):
        output = run_claude_once(command, prompt, folder)
        if output.get("subtype") != "error_max_turns" or stub_calls(stub or folder):
            break
        kept, skip = [], False
        for part in command:
            if skip:
                skip = False
            elif part in ("--session-id", "--resume"):
                skip = True
            elif part != "--fork-session":
                kept.append(part)
        command, prompt = kept + ["--resume", output["session_id"]], "Continue."
    else:
        raise RuntimeError(f"claude ran {CLAUDE_RUNS} times without a reply or a call of the app's tools")
    output["_started"] = started
    return output


def run_claude_once(command, prompt, folder):
    """Run one `claude -p` in the chat folder (its sessions live under that project); return its JSON output."""
    # Prompt on stdin: a fresh chat's full history exceeds Linux's 128 KiB single-argument limit.
    process = start_harness(command, cwd=folder, env={**os.environ, **CLAUDE_ENV})
    try:
        stdout, stderr = process.communicate(prompt, timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped(lambda: stopped_text(stdout, "claude"))
    output, texts = None, []
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if not isinstance(event, dict):
            continue
        if event.get("type") == "result":
            output = event
        elif event.get("type") == "assistant":
            texts += [block.get("text") or "" for block in (event.get("message") or {}).get("content") or []
                      if block.get("type") == "text"]
        elif event.get("type") == "rate_limit_event":
            claude_limits(event.get("rate_limit_info") or {})
    if output is None:
        if limit_notice(stderr, stdout):
            raise limit_failure("claude", process.returncode, stderr[:300], stdout)
        raise RuntimeError(f"claude failed ({process.returncode}): {stderr[:300]}")
    if output.get("subtype") == "error_max_turns":
        # The normal end of a message that calls tools; it carries no result text of its own.
        output.update(is_error=False, result="\n\n".join(texts))
    if output.get("is_error"):
        if limit_notice(str(output.get("result")), stderr):
            raise limit_failure("claude", process.returncode, str(output.get("result"))[:300], stderr)
        raise RuntimeError(f"claude error: {str(output.get('result'))[:300]}")
    return output


CLAUDE_WINDOWS = {"five_hour": "5h", "seven_day": "week", "seven_day_opus": "week (Opus)",
                  "seven_day_sonnet": "week (Sonnet)"}


def claude_limits(info):
    """Claude Code's rate_limit_event: each window's utilization (0-1) and reset time."""
    windows = [{"name": CLAUDE_WINDOWS.get(name, name), "used_percent": round(100 * w["utilization"], 1),
                "resets_at": w.get("resetsAt")}
               for name, w in (info.get("unifiedWindows") or {}).items()
               if isinstance(w, dict) and isinstance(w.get("utilization"), (int, float))]
    over = info.get("status") == "rejected" or any(
        isinstance(w, dict) and w.get("status") == "rejected" for w in (info.get("unifiedWindows") or {}).values())
    note_limits("claude_bridge", windows, "over" if over else None)


def claude_session_usage(folder, session, since, project=None):
    """Exact usage of the requests a `claude -p` run made since `since`, from Claude Code's session log:
    the newest request's prompt and cache counts (earlier ones repeat its prefix), outputs summed. The log
    repeats a request once per content block, so requests are told apart by message id; None when the log
    is missing or holds no counted request."""
    try:
        lines = ((project or claude_project(folder)) / f"{session}.jsonl").read_text().splitlines()
    except OSError:
        return None
    requests = {}
    for line in lines:
        try:
            entry = json.loads(line)
            at = calendar.timegm(time.strptime(entry["timestamp"][:19], "%Y-%m-%dT%H:%M:%S"))
        except (ValueError, KeyError, TypeError):
            continue
        message = entry.get("message") or {}
        usage = message.get("usage") or {}
        counted = any(usage.get(key) for key in ("input_tokens", "cache_read_input_tokens",
                                                 "cache_creation_input_tokens", "output_tokens"))
        if entry.get("type") == "assistant" and message.get("id") and counted and at >= since - 1:
            requests[message["id"]] = usage
    if not requests:
        return None
    newest = list(requests.values())[-1]
    read, written = newest.get("cache_read_input_tokens", 0), newest.get("cache_creation_input_tokens", 0)
    prompt = newest.get("input_tokens", 0) + read + written
    completion = sum(usage.get("output_tokens", 0) for usage in requests.values())
    return {"prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion,
            "prompt_tokens_details": {"cached_tokens": read, "cache_write_tokens": written}}


def claude_usage(output, folder=None):
    """Chat-completions usage for the `claude -p` run that answered the call; cache reads are reported apart.
    Read exactly from the session log when it is there (`claude_session_usage`). Otherwise the prompt is
    estimated as one request's: the CLI sums every request of a run (a tool call and the reply after it
    are two), so its total is divided by the run's request count. Checkpoint runs are not the call's
    request and are left out."""
    # The estimate below sees only the last run of a reply that opened images first; the log covers them all.
    if folder and output.get("session_id") and "_started" in output:
        exact = claude_session_usage(folder, output["session_id"], output["_started"])
        if exact:
            return exact
    u = output.get("usage") or {}
    requests = max(1, int(output.get("num_turns") or 1))
    prompt = sum(u.get(k, 0) for k in ("input_tokens", "cache_read_input_tokens",
                                       "cache_creation_input_tokens")) // requests
    completion = u.get("output_tokens", 0)
    return {"prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion,
            "prompt_tokens_details": {"cached_tokens": u.get("cache_read_input_tokens", 0) // requests,
                                      "cache_write_tokens": u.get("cache_creation_input_tokens", 0) // requests}}


def stub_calls(stub):
    return [json.loads(line) for line in (stub / "calls.jsonl").read_text().splitlines()] \
        if (stub / "calls.jsonl").exists() else []


def answer_claude(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "claude_session", delta)
    session = str(uuid.uuid4()) if fresh else state["claude_session"]
    # WebAgent's tools come from the MCP stub, which records each call for the reply (as for OpenCode).
    (folder / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    command = claude_command(body, folder)
    prompt = prompt_for(call, delta, fresh, listed=False, prefix=CLAUDE_TOOL_PREFIX)
    plan = checkpoint_plan(state, "claude_checkpoint", delta, body) \
        if fresh and "claude_bridge" in fork_support() else None
    started = time.time()
    if plan:
        try:
            base = plan["base"]
            if plan["extend"]:
                start = ["--resume", base["session"], "--fork-session"] if base else ["--session-id", str(uuid.uuid4())]
                made = run_claude(command + start, checkpoint_prompt(call, plan, folder, CLAUDE_TOOL_PREFIX), folder)
                base = state["claude_checkpoint"] = checkpoint_record(plan, state, delta, body,
                                                                      made.get("session_id"))
                (folder / "calls.jsonl").unlink(missing_ok=True)
            if not base["session"]:
                raise RuntimeError("claude reported no checkpoint session")
            command += ["--resume", base["session"], "--fork-session"]
            prompt = continued_prompt(call, len(base["messages"]), folder, CLAUDE_TOOL_PREFIX)
            session = None
        except RuntimeError as error:
            # A checkpoint is an optimization: without one the turn starts fresh as before.
            print(f"{call['id']}: checkpoint skipped ({str(error)[:200]})", file=sys.stderr)
            state.pop("claude_checkpoint", None)
            (folder / "calls.jsonl").unlink(missing_ok=True)
            plan = None
    if not plan:
        command += ["--session-id", session] if fresh else ["--resume", session]
    try:
        output = run_claude(command, prompt, folder)
    except RuntimeError as error:
        if not plan:
            raise
        # The checkpoint could not be forked (for example its session is gone): start fresh once.
        print(f"{call['id']}: checkpoint fork failed ({str(error)[:200]}); starting fresh", file=sys.stderr)
        state.pop("claude_checkpoint", None)
        (folder / "calls.jsonl").unlink(missing_ok=True)
        session = str(uuid.uuid4())
        output = run_claude(claude_command(body, folder) + ["--session-id", session],
                            prompt_for(call, delta, True, listed=False, prefix=CLAUDE_TOOL_PREFIX), folder)
    ended = time.time()
    message = parse_reply(json.dumps({"content": output.get("result") or "", "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": claude_usage(output, folder)}, pairing=pairing_of(call))
    record(call, state, delta, started, ended, output)
    state["claude_session"] = output.get("session_id") or session
    save_state(folder, state)
    prune_claude_sessions(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} session {state['claude_session']})")


# The CLI keeps every session it writes, so each fork and checkpoint leaves one behind.
CLI_SESSION_KEEP_SECS = 24 * 3600


def home_of(work):
    """The sign-in home of the route a work folder belongs to; the clean-up runs outside any route."""
    parts = Path(work).parts
    name = parts[parts.index("routes") + 1] if "routes" in parts else None
    return next((model_home(route) for route in load_routes() if route["id"] == name), harness_home())


def delete_opencode_session(session, work, server=None):
    """Delete one OpenCode or Kilo session (with its child sessions) the app no longer needs; best effort.
    Without a running server for the chat, a private one opens the same store."""
    if not session:
        return False
    flavour = flavour_of(work)
    command = [flavour.cli, "session", "delete", session]
    if flavour is OPENCODE_FLAVOUR:
        command += ["--server", server] if server else ["--standalone"]
    elif server:
        # Kilo's own command only opens the store itself, which this server holds.
        with contextlib.suppress(OSError, ValueError):
            return bool(server_request(server, "/session/" + urllib.parse.quote(session), work, 60, "DELETE"))
        return False
    try:
        done = subprocess.run(command, cwd=work if Path(work).is_dir() else None, capture_output=True, text=True,
                              timeout=60, env={**os.environ, "HOME": str(home_of(work)), flavour.password_env: password_for(work)})
    except (OSError, subprocess.TimeoutExpired):
        return False
    if done.returncode:
        print(f"could not delete {flavour.name} session {session}: {(done.stderr or done.stdout)[:160]}", file=sys.stderr)
    return not done.returncode


def delete_claude_session(session, folder):
    """Delete one Claude session file (and its large-result folder) of the chat folder."""
    project = claude_project(folder)
    (project / f"{session}.jsonl").unlink(missing_ok=True)
    shutil.rmtree(project / session, ignore_errors=True)


def claude_project(folder):
    """Where `claude` stores the sessions of runs started in `folder` (it names the folder after the path)."""
    return harness_home() / ".claude" / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(folder))


def prune_claude_sessions(folder, state, project=None, now=None):
    """Delete this chat's Claude sessions older than CLI_SESSION_KEEP_SECS: spent forks, superseded
    checkpoints and sessions dropped after a rewrite. The live session and current checkpoint always stay."""
    keep = {state.get("claude_session"), (state.get("claude_checkpoint") or {}).get("session")}
    project = project or claude_project(folder)
    cutoff = (now or time.time()) - CLI_SESSION_KEEP_SECS
    for path in project.glob("*.jsonl"):
        try:
            if path.stem in keep or path.stat().st_mtime > cutoff:
                continue
            path.unlink()
        except OSError:
            continue
        # A session's large tool results sit beside it in a folder of the same name.
        shutil.rmtree(project / path.stem, ignore_errors=True)


def fork_claude(call):
    """Answer a fork call from a fork of the chat's Claude session (`--resume S --fork-session`). It runs in
    the chat folder, where the session lives, with its own stub folder: the chat's session, state and
    tool files are left as they are."""
    folder, state, delta = fork_delta(call)
    body = call["body"]
    session = state.get("claude_session")
    delta = fork_plan(state, delta, body, session)
    stub = folder / "forks" / call["id"]
    stub.mkdir(parents=True, exist_ok=True)
    try:
        (stub / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
        output = run_claude(claude_command(body, stub, folder) + ["--resume", session, "--fork-session"],
                            prompt_for(call, delta, False, listed=False, prefix=CLAUDE_TOOL_PREFIX), folder, stub)
        calls = stub_calls(stub)
    finally:
        shutil.rmtree(stub, ignore_errors=True)
    message = parse_reply(json.dumps({"content": output.get("result") or "", "tool_calls": calls}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": claude_usage(output, folder)}, pairing=pairing_of(call))
    print(f"{call['id']}: answered a fork of chat {tag(call.get('session'))} (session {session} -> {output.get('session_id')})")
    # WebAgent accepted the summary; the fork is spent.
    forked = output.get("session_id")
    if forked and forked != session:
        delete_claude_session(forked, folder)


# Freebuff Bridge harness. Freebuff has no headless mode; the freebuff-acp adapter runs its terminal
# program and speaks the Agent Client Protocol (JSON-RPC, one message per line). Each chat keeps one adapter
# process, because a Freebuff session cannot be reopened: after a restart, a stop or a changed tool set
# the next call starts a new one with the whole conversation. The app's tools come from this script's MCP
# stub, named in the chat folder's .agents/mcp.json. Freebuff's own tools have no switch and it asks
# nobody before using them, so the sandbox is what limits them. No forks, no token counts.
FREEBUFF = str(Path.home() / ".config" / "manicode" / "freebuff")  # the program the npm launcher downloads
FREEBUFF_ACP = Path.home() / ".local" / "opt" / "freebuff-acp" / "src" / "cli.mjs"
FREEBUFF_PROMPT = ("You are the language model behind an agent of an app. Act exactly as that model: follow the "
    "agent instructions and conversation you are given and decide the next assistant turn. The app's tools are "
    "your webagent__* tools (webagent__<name> for the app's tool <name>). Calling one hands it to the app, which "
    "runs it and sends the result in your next message, so after your tool calls end your turn without waiting. "
    "Never use your own tools (run_terminal_command, read_files, write_file, str_replace, code_search, web_search, "
    "ask_user and the others): this computer is not the agent's workspace. Your final text is the agent's reply.")
# A prompt typed before Freebuff has joined its session is held and never answered, and nothing it
# writes says when it has joined: wait this long after a start, and longer after a lost prompt.
FREEBUFF_SETTLE_SECS = (6, 18)
FREEBUFF_TAKEN_SECS = 20
FREEBUFF_SILENT_SECS = 300
FREEBUFF_CHATS, FREEBUFF_LOCK = {}, threading.Lock()


def freebuff_missing():
    """What the Freebuff route still needs on this computer, or "" when it has everything."""
    needs = [("the freebuff CLI (run `freebuff` once)", Path(FREEBUFF).exists()),
             (f"the freebuff-acp adapter ({FREEBUFF_ACP})", FREEBUFF_ACP.exists()),
             ("node", shutil.which("node")), ("script (util-linux)", shutil.which("script"))]
    return ", ".join(name for name, found in needs if not found)


def freebuff_command():
    return [shutil.which("node") or "node", str(FREEBUFF_ACP)]


class PromptLost(RuntimeError):
    """Freebuff never took the prompt that was typed into it."""


class FreebuffChat:
    """One chat's running adapter and its ACP session."""

    def __init__(self, folder, tools, settle):
        self.tools, self.used, self.next_id, self.inbox = tools, time.time(), 0, queue.Queue()
        self.config = harness_dir("freebuff") / folder.name
        self.left = harness_dir("freebuff") / ".left"
        self.prepare()
        (folder / ".agents").mkdir(exist_ok=True)
        (folder / ".agents" / "mcp.json").write_text(json.dumps({"mcpServers": {"webagent": {
            "type": "stdio", "command": sys.executable,
            "args": ["-B", str(Path(__file__).resolve()), "mcp", str(folder)]}}}))
        env = {**os.environ, "HOME": str(harness_home()), "FREEBUFF_CONFIG_DIR": str(self.config),
               "FREEBUFF_ACP_CONFIG_DIR": str(self.config), "FREEBUFF_ACP_BIN": FREEBUFF,
               # The adapter reports silence as a finished turn; this client decides that itself.
               "FREEBUFF_ACP_IDLE_MS": str(HARNESS_SECS * 1000)}
        shared = [Path(FREEBUFF).with_name(name) for name in ("freebuff", "rg", "tree-sitter.wasm")]
        command = sandboxed(freebuff_command(), "freebuff_bridge",
                            [folder, self.config], [FREEBUFF_ACP.parent, *shared], cwd=folder)
        # The sandbox ends with the thread that started it, and a call's thread ends with its reply: the reader
        # thread starts the adapter and lives as long as it does. That thread answers no call, so a stop does not
        # kill the adapter at once but cancels the turn over ACP first (see `ask`).
        started = queue.Queue()
        threading.Thread(target=self.run, args=(started, command, folder, env), daemon=True).start()
        self.process = started.get()
        if isinstance(self.process, OSError):
            raise self.process
        threading.Thread(target=self.process.stderr.read, daemon=True).start()
        try:
            self.ask("initialize", {"protocolVersion": 1, "clientCapabilities": {}}, 30)
            self.session = self.ask("session/new", {"cwd": str(folder), "mcpServers": []}, 60)["sessionId"]
            deadline = time.time() + settle
            while time.time() < deadline:
                check_stopped()
                time.sleep(0.5)
        except BaseException:
            self.close()
            raise

    def prepare(self):
        """A private settings folder with only the sign-in and settings: the user's own Freebuff chats and
        typed history, and other bridge chats, stay out of the sandbox."""
        shutil.rmtree(self.config, ignore_errors=True)
        self.config.mkdir(mode=0o700, parents=True)
        source = harness_home() / ".config" / "manicode"
        for name in ("credentials.json", "device-key.json", "analytics-id.json", "freebuff-metadata.json", "settings.json"):
            if (source / name).exists():
                shutil.copy2(source / name, self.config / name)
        for name in ("rg", "tree-sitter.wasm"):
            if Path(FREEBUFF).with_name(name).exists():
                (self.config / name).symlink_to(Path(FREEBUFF).with_name(name))
        # Freebuff counts sessions by the hour and continues one a closed program left behind.
        with FREEBUFF_LOCK:
            for path in sorted(self.left.glob("*.json"))[:1]:
                path.replace(self.config / path.name)

    def run(self, started, command, folder, env):
        try:
            process = start_harness(command, cwd=folder, env=env)
        except OSError as error:
            started.put(error)
            return
        started.put(process)
        for line in process.stdout:
            with contextlib.suppress(ValueError):
                self.inbox.put(json.loads(line))
        self.inbox.put(None)

    def send(self, message):
        try:
            self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
            self.process.stdin.flush()
        except (OSError, ValueError):
            raise RuntimeError("freebuff-acp stopped") from None

    def ask(self, method, params, timeout, on_update=lambda update: None, waiting=lambda: None):
        """Send one ACP request and return its result. `waiting` runs about once a second meanwhile. Every
        permission the adapter asks for is refused: this client approves nothing."""
        self.next_id += 1
        self.send({"id": self.next_id, "method": method, "params": params})
        deadline = time.time() + timeout
        while time.time() < deadline:
            self.used = time.time()
            check_stopped()
            waiting()
            try:
                message = self.inbox.get(timeout=1)
            except queue.Empty:
                continue
            if message is None:
                raise RuntimeError("freebuff-acp stopped (is freebuff signed in?)")
            if message.get("method") == "session/update":
                on_update((message.get("params") or {}).get("update") or {})
            elif message.get("method") and message.get("id") is not None:
                refused = {"result": {"outcome": acp_refusal(message.get("params"))}} \
                    if message["method"] == "session/request_permission" \
                    else {"error": {"code": -32601, "message": "not supported"}}
                self.send({"id": message["id"], **refused})
            elif message.get("id") == self.next_id:
                if message.get("error"):
                    raise RuntimeError(f"freebuff-acp: {message['error'].get('message')}"[:300])
                return message.get("result") or {}
        raise RuntimeError(f"freebuff-acp did not answer {method} within {timeout} s")

    def taken(self):
        """Whether Freebuff's own log shows it sent a prompt to its model."""
        return any("[send-message]" in path.read_text(errors="replace")
                   for path in self.config.glob("projects/*/chats/*/log.jsonl"))

    def prompt(self, text, first):
        """Run one turn; returns its text. Raises PromptLost when a new session's first prompt was not taken."""
        parts, seen = [], {"at": time.time(), "tool": False}
        started = time.time()

        def update(event):
            seen["at"] = time.time()
            note_health("running", silent_seconds=0, last_activity_at=int(seen["at"]))
            if event.get("sessionUpdate") == "agent_message_chunk":
                parts.append(("\n\n" if seen["tool"] and parts else "") + ((event.get("content") or {}).get("text") or ""))
                seen["tool"] = False
            elif event.get("sessionUpdate") == "tool_call":
                seen["tool"] = True

        def waiting():
            silent = time.time() - seen["at"]
            if first and seen["at"] == started_at and silent > FREEBUFF_TAKEN_SECS and not self.taken():
                raise PromptLost("Freebuff did not take the prompt")
            if silent > FREEBUFF_SILENT_SECS:
                raise HarnessFailure(f"Freebuff produced nothing for {round(silent)} s", "upstream", "stalled")

        started_at, turns = seen["at"], self.written()[0]
        note_health("starting", silent_seconds=0, last_activity_at=int(started))
        try:
            result = self.ask("session/prompt", {"sessionId": self.session, "prompt": [{"type": "text", "text": text}]},
                              HARNESS_SECS, update, waiting)
        except Stopped:
            with contextlib.suppress(RuntimeError):
                self.send({"method": "session/cancel", "params": {"sessionId": self.session}})
            raise Stopped("".join(parts)[:LATE_TEXT_CHARS]) from None
        finally:
            HEALTH.pop(getattr(CURRENT, "call", None), None)
        if result.get("stopReason") != "end_turn":
            detail = "".join(parts)[-300:] or str(result.get("stopReason"))
            raise HarnessFailure(f"freebuff failed: {detail}", "upstream", *(classify(detail) or ("upstream", None)))
        return self.finished("".join(parts), turns)

    def finished(self, streamed, turns):
        """The turn's whole text. Freebuff logs a turn's end before it writes the last text to its chat file, and
        the adapter stops reading at that log line, so what it streamed can lack the end or everything.
        Until the file holds more than the `turns` from before this prompt, its text is the previous answer."""
        def current():
            count, text = self.written()
            return text if count > turns else ""

        text, changed, started = current(), time.time(), time.time()
        while time.time() - changed < 0.4 or (not text and time.time() - started < 2):
            time.sleep(0.1)
            now = current()
            if now != text:
                text, changed = now, time.time()
        return text if len(text) >= len(streamed.strip()) else streamed

    def written(self):
        """How many prompts Freebuff's own chat file holds and the newest one's answer; (0, "") while the file
        is being written."""
        turns, text = 0, []
        for path in self.config.glob("projects/*/chats/*/chat-messages.json"):
            try:
                messages = json.loads(path.read_text())
            except (OSError, ValueError):
                continue
            for message in messages if isinstance(messages, list) else []:
                if message.get("variant") == "user":
                    turns, text = turns + 1, []
                elif message.get("variant") == "ai":
                    blocks = message.get("blocks") or [{"type": "text", "content": message.get("content")}]
                    text += [b["content"].strip() for b in blocks if b.get("type") == "text"
                             and b.get("textType") != "reasoning" and isinstance(b.get("content"), str)]
        return turns, "\n\n".join(filter(None, text))

    def close(self):
        interrupt(self.process)
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.process.wait(STOP_GRACE_SECS + 2)
        with FREEBUFF_LOCK:
            self.left.mkdir(mode=0o700, parents=True, exist_ok=True)
            for path in self.config.glob("freebuff-live-*.json"):
                with contextlib.suppress(OSError, ValueError):
                    # Freebuff takes over only a session whose program is gone; inside the sandbox the old
                    # process number would look alive, so it becomes one no Linux process can have.
                    write_private(self.left / f"freebuff-live-{uuid.uuid4().hex}.json",
                                  {**json.loads(path.read_text()), "ownerPid": 2 ** 22 + 1})
        shutil.rmtree(self.config, ignore_errors=True)


def acp_refusal(params):
    """The ACP outcome that refuses a permission request: its reject option, else "cancelled"."""
    for option in (params or {}).get("options") or []:
        if str(option.get("kind", "")).startswith("reject"):
            return {"outcome": "selected", "optionId": option.get("optionId")}
    return {"outcome": "cancelled"}


def drop_freebuff(folder):
    with FREEBUFF_LOCK:
        chat = FREEBUFF_CHATS.pop(str(folder), None)
    if chat:
        chat.close()


def reap_freebuff(idle_secs):
    """Close adapters unused for `idle_secs`; a running turn keeps its own fresh."""
    with FREEBUFF_LOCK:
        idle = [folder for folder, chat in FREEBUFF_CHATS.items()
                if time.time() - chat.used > idle_secs or chat.process.poll() is not None]
    for folder in idle:
        drop_freebuff(folder)


def answer_freebuff(call, folder, state, delta):
    body = call["body"]
    tools = json.dumps([t["function"] for t in tools_of(body).values()])
    chat = FREEBUFF_CHATS.get(str(folder))
    fresh = not (chat and chat.process.poll() is None and chat.tools == tools
                 and resumable(state, "freebuff_session", delta) and chat.session == state["freebuff_session"])
    prompt = prompt_for(call, delta, fresh, listed=False)
    if fresh:
        prompt = FREEBUFF_PROMPT + "\n\n" + prompt
        (folder / "tools.json").write_text(tools)
    started = time.time()
    try:
        for settle in FREEBUFF_SETTLE_SECS:
            (folder / "calls.jsonl").unlink(missing_ok=True)
            if fresh:
                drop_freebuff(folder)
                chat = FreebuffChat(folder, tools, settle)
                with FREEBUFF_LOCK:
                    FREEBUFF_CHATS[str(folder)] = chat
            try:
                text = chat.prompt(prompt, fresh)
                break
            except PromptLost:
                if settle == FREEBUFF_SETTLE_SECS[-1]:
                    raise
                print(f"{call['id']}: Freebuff did not take the prompt; starting it again", file=sys.stderr)
        calls = stub_calls(folder)
        if not text.strip() and not calls:
            raise HarnessFailure("Freebuff ended its turn without a reply", "upstream", "upstream")
    except BaseException:
        # Its session holds a half-finished turn: the next call starts a new one.
        drop_freebuff(folder)
        raise
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": calls}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": None}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    state["freebuff_session"] = chat.session
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} with Freebuff "
          f"({'fresh' if fresh else 'resumed'} session {chat.session}, {len(calls)} tool call(s))")


# ChatGPT Codex Bridge (prototype). `codex exec` answers each call headlessly, resumed per chat with
# `codex exec resume <thread>`. WebAgent's tools come from this script's MCP stub, configured per run
# with -c (user config, rules and AGENTS.md files are ignored). Its own shell runs read-only.
CODEX = shutil.which("codex") or str(Path.home() / ".local" / "bin" / "codex")
CODEX_PROMPT = ("You are the language model behind an agent of an app. Act exactly as that model: follow the "
    "agent instructions and conversation you are given and decide the next assistant turn. The app's tools are "
    "the tools of the MCP server named webagent. Calling one hands it to the app, which runs it and sends the "
    "result in your next message, so after your tool calls end your turn without waiting. Never run shell "
    "commands or read files on this computer: it is not the agent's workspace. Your final message is the "
    "agent's reply.")


def toml_value(value):
    """A -c value for codex: JSON strings and arrays are valid TOML."""
    return json.dumps(value)


# Codex's own tools switched off by its feature switches (hard settings, not the prompt): the shell
# first, then the other tool families. Only names this codex lists are passed (check_sandbox).
CODEX_OFF = ["shell_tool", "apps", "plugins", "browser_use", "browser_use_external", "computer_use",
             "image_generation", "multi_agent", "goals", "skill_search", "tool_suggest", "hooks", "sleep_tool",
             "in_app_browser", "shell_snapshot"]
CODEX_FEATURES = None


def codex_off():
    """`--disable` flags and settings turning Codex's own tools off; none in personal-use mode."""
    if PERSONAL or (not current_route() and "codex_bridge" not in confined()):
        return []
    names = [f for f in CODEX_OFF if CODEX_FEATURES is None or f in CODEX_FEATURES]
    return [flag for name in names for flag in ("--disable", name)] + \
        ["-c", "web_search=" + toml_value("disabled"), "-c", "tools.view_image=false"]


CODEX_WINDOWS = {300: "5h", 10080: "week"}


def codex_limits(thread=None):
    """Codex writes its account's rate limits into its session log (sessions/YYYY/MM/DD/rollout-…-<thread>
    .jsonl): the newest `rate_limits` with a primary or secondary window is this account's state."""
    days = sorted((codex_home() / "sessions").glob("*/*/*"))[-2:]
    files = sorted((f for day in days for f in day.glob("rollout-*.jsonl") if not thread or thread in f.name),
                   key=lambda f: f.stat().st_mtime)
    for log in reversed(files[-3:]):
        try:
            lines = log.read_text(errors="replace").splitlines()
        except OSError:
            continue
        for line in reversed(lines):
            if '"rate_limits"' not in line:
                continue
            try:
                limits = json.loads(line)
                stack = [limits]
                while stack:
                    item = stack.pop()
                    if isinstance(item, dict):
                        if isinstance(item.get("rate_limits"), dict):
                            limits = item["rate_limits"]
                            break
                        stack.extend(item.values())
                else:
                    continue
            except ValueError:
                continue
            windows = []
            for slot in ("primary", "secondary"):
                w = limits.get(slot)
                if isinstance(w, dict) and isinstance(w.get("used_percent"), (int, float)):
                    minutes = w.get("window_minutes")
                    windows.append({"name": CODEX_WINDOWS.get(minutes, f"{minutes} min" if minutes else slot),
                                    "used_percent": w["used_percent"], "resets_at": w.get("resets_at")})
            if windows or limits.get("rate_limit_reached_type"):
                note_limits("codex_bridge", windows, "over" if limits.get("rate_limit_reached_type") else None)
                return
            break


AGY_USAGE_SECS = 600


def agy_limits():
    """`agy usage` lists each model family's weekly limit: "<family>\tWeekly Limit Remaining\t97%\t<ISO reset>"."""
    routes = [r for r in load_routes() if r["provider"] == "antigravity_bridge"]
    if not routes or cli_of("antigravity_bridge") is None:
        return
    done = run_quiet([AGY, "usage"], timeout=60)
    windows = []
    for line in done.stdout.splitlines():
        parts = [p.strip() for p in line.split("\t")]
        if len(parts) >= 4 and parts[2].endswith("%"):
            try:
                remaining = float(parts[2][:-1])
                reset = int(datetime.datetime.fromisoformat(parts[3].replace("Z", "+00:00")).timestamp())
            except ValueError:
                continue
            windows.append({"name": f"week ({parts[0]})", "used_percent": round(100 - remaining, 1),
                            "resets_at": reset})
    for route in routes:
        note_limits("antigravity_bridge", windows, key=route["id"])


def limits_scheduler():
    while True:
        try:
            agy_limits()
        except Exception as error:  # a usage read never stops the client
            print(f"agy usage failed ({type(error).__name__})", file=sys.stderr)
        time.sleep(AGY_USAGE_SECS)


def codex_home():
    route = current_route()
    if route and route.get("home"):
        return harness_home() / ".codex"
    return Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")


def remember_session(folder, kind, session):
    """Note a session this chat used: the state holds only the last one, and the clean-up deletes them all."""
    if session and session not in used_sessions(folder, kind):
        with (folder / "used-sessions.txt").open("a") as kept:
            kept.write(f"{kind} {session}\n")


def used_sessions(folder, kind, last=None):
    """Every session of `kind` the chat used, each once, with the state's `last` one."""
    found = {last: None} if last else {}
    with contextlib.suppress(OSError, ValueError):
        for line in (folder / "used-sessions.txt").read_text().splitlines():
            name, _, session = line.partition(" ")
            if name == kind and SESSION_ID_RE.fullmatch(session):
                found[session] = None
    return list(found)


def delete_codex_thread(thread):
    """Delete one Codex thread from the store of the current route's home; best effort."""
    if not thread or not (Path(CODEX).exists() or shutil.which("codex")):
        return False
    try:
        return not subprocess.run([CODEX, "delete", thread], capture_output=True, timeout=60,
                                  env={**os.environ, "HOME": str(harness_home()), "CODEX_HOME": str(codex_home())}).returncode
    except (OSError, subprocess.TimeoutExpired):
        return False


def codex_command(body, stub, then):
    """`codex exec` options for one call, then `then` (["-"], ["resume", T, "-"] or ["fork", T, "-"]);
    the prompt comes on stdin."""
    command = [CODEX, "exec", "--json", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules",
               *codex_off(), "-s", "read-only", "-m", body.get("model", ""),
               "-c", "developer_instructions=" + toml_value(CODEX_PROMPT),
               "-c", "mcp_servers.webagent.command=" + toml_value(sys.executable),
               "-c", "mcp_servers.webagent.args=" + toml_value(["-B", str(Path(__file__).resolve()), "mcp", str(stub)]),
               # Headless runs cannot ask anyone, so tools needing approval are refused; WebAgent's tools only
               # record the call (WebAgent applies its own policy and approvals), so they run unasked.
               "-c", "mcp_servers.webagent.default_tools_approval_mode=" + toml_value("approve")]
    if body.get("reasoning_effort"):
        command += ["-c", "model_reasoning_effort=" + toml_value(body["reasoning_effort"])]
    return command + then


def run_codex(command, prompt, folder):
    """Run one `codex exec --json`; return (thread id, final text, usage). Its events are JSON lines:
    thread.started, item.completed (agent_message), turn.completed (usage), turn.failed and error."""
    # Images go in as attachments (as --image=PATH: the bare flag takes several values and would eat the next).
    command = command[:2] + [f"--image={image}" for image in re.findall(r"\[image: (/[^\]]+)\]", prompt)] + command[2:]
    process = start_harness(sandboxed(command, "codex_bridge", [folder, codex_home()], cwd=folder), cwd=folder)
    try:
        stdout, stderr = process.communicate(prompt, timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped(lambda: stopped_text(stdout, "codex"))
    thread, texts, usage, errors = None, [], {}, []
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind = event.get("type")
        if kind == "thread.started":
            thread = event.get("thread_id") or thread
        elif kind == "item.completed" and (event.get("item") or {}).get("type") == "agent_message":
            texts.append(event["item"].get("text") or "")
        elif kind == "turn.completed":
            usage = event.get("usage") or {}
        elif kind in ("turn.failed", "error"):
            errors.append((event.get("error") or {}).get("message") or event.get("message") or str(event)[:300])
    if errors or process.returncode:
        raise limit_failure("codex", process.returncode, errors or stderr[-300:], stderr, stdout)
    prompt_tokens, cached = usage.get("input_tokens", 0), usage.get("cached_input_tokens", 0)
    completion = usage.get("output_tokens", 0)
    return thread, "\n\n".join(t for t in texts if t.strip()), {
        "prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion,
        "prompt_tokens_details": {"cached_tokens": min(cached, prompt_tokens)}}


def answer_codex(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "codex_session", delta)
    (folder / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    prompt = prompt_for(call, delta, fresh, listed=False)
    # A WebAgent fork's first turn forks the original chat's thread (see seed_fork).
    base = state.pop("codex_fork_base", None)
    then = ["-"] if fresh else ["fork", base, "-"] if base else ["resume", state["codex_session"], "-"]
    started = time.time()
    try:
        thread, text, usage = run_codex(codex_command(body, folder, then), prompt, folder)
        remember_session(folder, "codex", thread)
    finally:
        codex_limits(state.get("codex_session"))
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    state["codex_session"] = thread or state.get("codex_session")
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} thread {state['codex_session']})")


def fork_codex(call):
    """Answer a fork call from `codex exec fork <thread>`; the chat's thread and files stay as they are."""
    folder, state, delta = fork_delta(call)
    body = call["body"]
    session = state.get("codex_session")
    delta = fork_plan(state, delta, body, session)
    stub = folder / "forks" / call["id"]
    stub.mkdir(parents=True, exist_ok=True)
    try:
        (stub / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
        forked, text, usage = run_codex(codex_command(body, stub, ["fork", session, "-"]),
                                        prompt_for(call, delta, False, listed=False), folder)
        calls = stub_calls(stub)
    finally:
        shutil.rmtree(stub, ignore_errors=True)
    message = parse_reply(json.dumps({"content": text, "tool_calls": calls}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    print(f"{call['id']}: answered a fork of chat {tag(call.get('session'))} (thread {session} -> {forked})")
    if forked and forked != session:
        delete_codex_thread(forked)


# Antigravity Bridge (prototype). `agy --print` answers each call headlessly, resumed per chat with
# --conversation. It has no system-prompt flag, so a fresh conversation starts with ANTIGRAVITY_PROMPT.
# WebAgent's tools come from this script's MCP stub through the chat folder's .agents/mcp_config.json
# (the folder is the run's workspace). Its own tools need review, which nobody gives headlessly, so
# they are refused; --sandbox also restricts its terminal. Antigravity cannot fork a conversation.
AGY = shutil.which("agy") or str(Path.home() / ".local" / "bin" / "agy")
ANTIGRAVITY_PROMPT = CODEX_PROMPT
# Headless runs refuse any tool that needs review; WebAgent's tools only record the call, so they
# are allowed by name (the rule needs the server/tool form: "mcp(webagent)" alone matches nothing).
ANTIGRAVITY_SETTINGS = {"toolPermission": "request-review", "permissions": {"allow": ["mcp(webagent/*)"]}}


def run_antigravity(command, prompt, folder, read_before=0):
    """Run one `agy --print`; the prompt goes on stdin as one stream-json user message. Returns
    (conversation id, final text, usage, cache read total) from the closing result event. Its
    cache_read_tokens is a running total for the conversation (12-05: 36,265 then 72,818 on two
    resumed turns whose input was 40,651 and 42,949), so the turn's share is the total minus
    `read_before`, the total after the previous turn; input_tokens is the turn's own and includes it."""
    store = harness_home() / ".gemini" / "antigravity-cli"
    process = start_harness(sandboxed(command, "antigravity_bridge", [folder, store], cwd=folder), cwd=folder)
    message = json.dumps({"event": "user", "message": {"content": prompt}}) + "\n"
    try:
        stdout, stderr = process.communicate(message, timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped()
    result = {}
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("event") == "result":
            result = event.get("result") or {}
    if result.get("status") != "SUCCESS":
        error = result.get("error") or stderr[-300:] or f"exit {process.returncode}"
        raise limit_failure("antigravity", result.get("status") or process.returncode, error, stdout, stderr)
    u = result.get("usage") or {}
    prompt_tokens, total = u.get("input_tokens", 0), u.get("cache_read_tokens", 0)
    cached = total - read_before if total >= read_before else total
    completion = u.get("output_tokens", 0) + u.get("thinking_tokens", 0)
    return result.get("conversation_id"), result.get("response") or "", {
        "prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion,
        "prompt_tokens_details": {"cached_tokens": min(cached, prompt_tokens)}}, total


def answer_antigravity(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "antigravity_session", delta)
    (folder / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    (folder / ".agents").mkdir(exist_ok=True)
    (folder / ".agents" / "mcp_config.json").write_text(json.dumps({"mcpServers": {"webagent": {
        "command": sys.executable, "args": ["-B", str(Path(__file__).resolve()), "mcp", str(folder)]}}}))
    prompt = prompt_for(call, delta, fresh, listed=False)
    if fresh:
        prompt = ANTIGRAVITY_PROMPT + "\n\n" + prompt
    command = [AGY, "--print", "", "--input-format", "stream-json", "--output-format", "stream-json",
               "--disable-slash-commands", "--sandbox", "--model", body.get("model", ""),
               "--settings", json.dumps(ANTIGRAVITY_SETTINGS)]
    if body.get("reasoning_effort"):
        command += ["--effort", body["reasoning_effort"]]
    if not fresh:
        command += ["--conversation", state["antigravity_session"]]
    started = time.time()
    conversation, text, usage, read_total = run_antigravity(
        command, prompt, folder, 0 if fresh else state.get("antigravity_cache_read", 0))
    remember_session(folder, "antigravity", conversation)
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    state["antigravity_session"] = conversation or state.get("antigravity_session")
    state["antigravity_cache_read"] = read_total
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} conversation {state['antigravity_session']})")


# Gemini Bridge (prototype). `gemini -p` answers each call headlessly: a fresh chat starts a session
# with a chosen --session-id, later calls --resume it. GEMINI_SYSTEM_MD replaces its system prompt with
# GEMINI_PROMPT. The chat folder is the workspace: its .gemini/settings.json adds this script's MCP stub
# (trusted, so its calls need no confirmation) and excludes the CLI's own tools. Gemini cannot fork.
GEMINI = shutil.which("gemini") or str(Path.home() / ".local" / "bin" / "gemini")
GEMINI_PROMPT = CODEX_PROMPT
GEMINI_OWN_TOOLS = ["run_shell_command", "read_file", "read_many_files", "write_file", "replace", "glob",
                    "grep_search", "list_directory", "web_fetch", "google_web_search", "save_memory",
                    "write_todos", "activate_skill"]


def run_gemini(command, prompt, folder):
    """Run one `gemini -p -o stream-json` with the prompt on stdin; return (final text, usage). Events:
    init, message (assistant text arrives as deltas), tool_use, tool_result, error and a closing result."""
    process = start_harness(command, cwd=folder, env={**os.environ, "GEMINI_SYSTEM_MD": str(folder / "system.md")})
    try:
        stdout, stderr = process.communicate(prompt, timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped()
    texts, result, errors = [], {}, []
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind = event.get("type")
        if kind == "message" and event.get("role") == "assistant":
            texts.append(event.get("content") or "")
        elif kind == "error":
            errors.append(event.get("message") or str(event)[:300])
        elif kind == "result":
            result = event
    if result.get("status") != "success":
        error = (result.get("error") or {}).get("message") or "; ".join(errors) or stderr[-300:] \
            or f"exit {process.returncode}"
        raise limit_failure("gemini", process.returncode, error, stdout, stderr)
    stats = result.get("stats") or {}
    prompt_tokens, cached = stats.get("input_tokens", 0), stats.get("cached", 0)
    completion = stats.get("output_tokens", 0)
    return "".join(texts), {
        "prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion,
        "prompt_tokens_details": {"cached_tokens": min(cached, prompt_tokens)}}


def answer_gemini(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "gemini_session", delta)
    (folder / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    (folder / "system.md").write_text(GEMINI_PROMPT + "\n")
    (folder / ".gemini").mkdir(exist_ok=True)
    (folder / ".gemini" / "settings.json").write_text(json.dumps({
        "mcpServers": {"webagent": {"command": sys.executable, "trust": True,
                                    "args": ["-B", str(Path(__file__).resolve()), "mcp", str(folder)]}},
        "tools": {"exclude": GEMINI_OWN_TOOLS}}))
    session = str(uuid.uuid4()) if fresh else state["gemini_session"]
    command = [GEMINI, "-p", "", "-o", "stream-json", "--skip-trust", "-m", body.get("model", ""),
               "--allowed-mcp-server-names", "webagent", "-e", "none"]
    command += ["--session-id", session] if fresh else ["--resume", session]
    started = time.time()
    text, usage = run_gemini(command, prompt_for(call, delta, fresh, listed=False), folder)
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    state["gemini_session"] = session
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} session {session})")


# Grok Bridge (prototype; Grok Build, formerly Cursor). `grok -p` answers each call headlessly from a
# prompt file, resumed per chat with --resume. --system-prompt-override replaces its system prompt with
# GROK_PROMPT. The chat folder is the workspace: its .grok/config.toml adds this script's MCP stub (a
# project server, so --trust). `--tools mcp__webagent` leaves only the stub's tools (no built-in tool is
# listed), `--allow mcp__webagent` lets them run unasked; its web search, subagents, plan mode and
# memory are switched off. Grok lists MCP tools behind its own search_tool/use_tool pair. No forks.
GROK = shutil.which("grok") or str(Path.home() / ".local" / "bin" / "grok")
GROK_PROMPT = CODEX_PROMPT


def run_grok(command, folder):
    """Run one `grok -p --output-format stream-json`; return (session id, final text, usage) from
    the closing result event."""
    process = start_harness(sandboxed(command, "grok_bridge", [folder, harness_home() / ".grok"], cwd=folder), cwd=folder)
    try:
        stdout, stderr = process.communicate(timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped()
    result = {}
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("type") == "result":
            result = event
    if result.get("subtype") != "success" or result.get("is_error"):
        error = result.get("result") or result.get("error") or stderr[-300:] or f"exit {process.returncode}"
        raise limit_failure("grok", result.get("subtype") or process.returncode, str(error)[:300], stdout, stderr)
    u = result.get("usage") or {}
    cached = u.get("cacheReadTokens", 0)
    prompt_tokens = u.get("inputTokens", 0) + cached + u.get("cacheWriteTokens", 0)
    completion = u.get("outputTokens", 0)
    return result.get("session_id"), result.get("result") or "", {
        "prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion,
        "prompt_tokens_details": {"cached_tokens": min(cached, prompt_tokens)}}


def answer_grok(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "grok_session", delta)
    (folder / "tools.json").write_text(json.dumps([t["function"] for t in tools_of(body).values()]))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    (folder / ".grok").mkdir(exist_ok=True)
    (folder / ".grok" / "config.toml").write_text(
        "[mcp_servers.webagent]\ncommand = " + toml_value(sys.executable) + "\nargs = "
        + toml_value(["-B", str(Path(__file__).resolve()), "mcp", str(folder)]) + "\n")
    # Named after the call: one that is interrupted ends while the chat's next call already has its own.
    prompt_file = folder / f"prompt-{uuid.uuid4().hex}.txt"
    prompt_file.write_text(prompt_for(call, delta, fresh, listed=False))
    command = [GROK, "--trust", "--prompt-file", str(prompt_file), "--output-format", "stream-json",
               "--tools", "mcp__webagent", "--allow", "mcp__webagent", "--disable-web-search", "--no-subagents",
               "--no-plan", "--no-memory", "--system-prompt-override", GROK_PROMPT, "-m", body.get("model", "")]
    if body.get("reasoning_effort"):
        command += ["--reasoning-effort", body["reasoning_effort"]]
    if not fresh:
        command += ["--resume", state["grok_session"]]
    started = time.time()
    try:
        session, text, usage = run_grok(command, folder)
    finally:
        prompt_file.unlink(missing_ok=True)
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    state["grok_session"] = session or state.get("grok_session")
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} session {state['grok_session']})")


# Copilot Bridge (prototype). `copilot -p` answers each call headlessly, with a chosen --session-id
# for a fresh chat and --resume after. It has no system-prompt flag, so a fresh session starts with
# COPILOT_PROMPT. WebAgent's tools come from this script's MCP stub (--additional-mcp-config) and
# `--available-tools` lists only them (webagent-<name>), so the model sees none of its own tools;
# its built-in MCP servers, custom instructions, ask_user and telemetry are off. The npm package
# folder is shown read-only inside the sandbox (the CLI is a Node loader). No forks.
COPILOT = shutil.which("copilot") or str(Path.home() / ".local" / "bin" / "copilot")
COPILOT_PROMPT = CODEX_PROMPT
COPILOT_ARG_BYTES = 120_000


def copilot_home():
    route = current_route()
    if route and route.get("home"):
        return harness_home() / ".copilot"
    return Path(os.environ.get("COPILOT_HOME") or Path.home() / ".copilot")


def copilot_no_tool_search():
    """With many tools copilot defers them behind its own tool_search, which small models reject
    ("Tool 'tool_search' is not supported with gpt-5.4-nano"); it has no flag for this, only the
    `toolSearch` setting in its home's settings.json, so that is set to false (other settings kept).
    A route without its own --home shares the account's ~/.copilot, so this applies there too."""
    path = copilot_home() / "settings.json"
    try:
        settings = json.loads(path.read_text()) if path.exists() else {}
    except (OSError, ValueError):
        return
    if isinstance(settings, dict) and settings.get("toolSearch") is not False:
        settings["toolSearch"] = False
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(settings, indent=2) + "\n")


def run_copilot(command, folder):
    """Run one `copilot -p --output-format json` (JSON lines); return (final text, usage). The
    usage comes from the --usage-output-file the command names (folder/usage.json)."""
    copilot_no_tool_search()
    package = Path(real_cli(COPILOT)).parent
    process = start_harness(sandboxed(command, "copilot_bridge", [folder, copilot_home()], [package], cwd=folder),
                            cwd=folder)
    try:
        stdout, stderr = process.communicate(timeout=HARNESS_SECS)
    except subprocess.TimeoutExpired:
        interrupt(process)
        stdout, stderr = process.communicate()
    check_stopped()
    texts, final, result, errors = [], [], {}, []
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind, data = event.get("type"), event.get("data") or {}
        if kind == "session.error" and data.get("message"):
            errors.append(data["message"])
        if kind == "assistant.message" and data.get("content"):
            (final if data.get("phase") == "final_answer" else texts).append(data["content"])
        elif kind == "result":
            result = event
    if process.returncode or result.get("exitCode"):
        error = "; ".join(errors) or (stderr or stdout)[-300:] or f"exit {process.returncode}"
        raise limit_failure("copilot", process.returncode, error, stdout, stderr)
    try:
        u = json.loads((folder / "usage.json").read_text())
    except (OSError, ValueError):
        u = {}
    finally:
        (folder / "usage.json").unlink(missing_ok=True)
    tokens = u.get("tokenDetails") or {}
    cached = (tokens.get("cache_read") or {}).get("tokenCount", 0)
    # Copilot's input already counts the tokens read from cache (12-05: a repeated 19k prompt read
    # 18,176 from cache inside 35,774 input), unlike Claude's and Grok's.
    prompt_tokens = (tokens.get("input") or {}).get("tokenCount", 0)
    completion = (tokens.get("output") or {}).get("tokenCount", 0)
    return "\n\n".join(final or texts[-1:]), {
        "prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion,
        "prompt_tokens_details": {"cached_tokens": min(cached, prompt_tokens)}}


# Chat folder -> the Copilot call whose AGENTS.md it holds now.
INSTRUCTIONS_OF = {}


def answer_copilot(call, folder, state, delta):
    body = call["body"]
    fresh = not resumable(state, "copilot_session", delta)
    tools = [t["function"] for t in tools_of(body).values()]
    (folder / "tools.json").write_text(json.dumps(tools))
    (folder / "calls.jsonl").unlink(missing_ok=True)
    prompt = prompt_for(call, delta, fresh, listed=False)
    if fresh:
        prompt = COPILOT_PROMPT + "\n\n" + prompt
    images = re.findall(r"\[image: (/[^\]]+)\]", prompt)
    # copilot -p reads no stdin, one argument is capped at 128 KiB and --attachment takes no text files
    # (CLI 1.0.120), so a longer prompt goes in as the chat folder's AGENTS.md, which copilot loads as
    # custom instructions. Those are not kept in its session, so that call runs in a fresh session and
    # is not resumed: the next call starts fresh too, with the whole conversation again.
    long = len(prompt.encode()) > COPILOT_ARG_BYTES
    if long:
        if not fresh:
            prompt = COPILOT_PROMPT + "\n\n" + prompt_for(call, delta, True, listed=False)
            fresh = True
            images = re.findall(r"\[image: (/[^\]]+)\]", prompt)
        INSTRUCTIONS_OF[folder] = mine = object()
        (folder / "AGENTS.md").write_text(prompt)
        prompt = ("Your instructions and the conversation so far are in your custom instructions (AGENTS.md). "
                  "Follow them exactly and decide the next assistant turn.")
    session = str(uuid.uuid4()) if fresh else state["copilot_session"]
    mcp = {"mcpServers": {"webagent": {"type": "local", "command": sys.executable, "tools": ["*"],
                                       "args": ["-B", str(Path(__file__).resolve()), "mcp", str(folder)]}}}
    command = [COPILOT, "-p", prompt,
               "--output-format", "json", "--no-auto-update", *([] if long else ["--no-custom-instructions"]),
               "--no-ask-user",
               "--disable-builtin-mcps", "--disable-client-telemetry", "--additional-mcp-config", json.dumps(mcp),
               "--available-tools", *(["webagent-" + t["name"] for t in tools] or ["none"]),
               "--allow-tool", "webagent", "--usage-output-file", str(folder / "usage.json"),
               "--model", body.get("model") or "auto", "--session-id" if fresh else "--resume", session]
    command += [f"--attachment={path}" for path in images]
    if body.get("reasoning_effort"):
        command += ["--reasoning-effort", body["reasoning_effort"]]
    remember_session(folder, "copilot", session)
    started = time.time()
    try:
        text, usage = run_copilot(command, folder)
    finally:
        # Copilot reads only this name, so an interrupted call leaves the file of the next one alone.
        if long and INSTRUCTIONS_OF.get(folder) is mine:
            (folder / "AGENTS.md").unlink(missing_ok=True)
    ended = time.time()
    message = parse_reply(json.dumps({"content": text, "tool_calls": stub_calls(folder)}), body)
    post("/api/v3/harness-bridge/reply", {"id": call["id"], "message": message, "usage": usage}, pairing=pairing_of(call))
    record(call, state, delta, started, ended)
    if long:
        state.pop("copilot_session", None)
    else:
        state["copilot_session"] = session
    save_state(folder, state)
    print(f"{call['id']}: answered chat {tag(call.get('session'))} ({'fresh' if fresh else 'resumed'} session {session})")


# Bridge provider -> harness that answers its calls. Each takes (call, folder, state, delta).
HARNESSES = {"claude_bridge": answer_claude, "opencode_bridge": answer_opencode, "kilo_bridge": answer_opencode,
             "freebuff_bridge": answer_freebuff, "codex_bridge": answer_codex, "antigravity_bridge": answer_antigravity, "gemini_bridge": answer_gemini,
             "grok_bridge": answer_grok, "copilot_bridge": answer_copilot}
# Bridge provider -> fork harness. Each takes (call); Freebuff, Antigravity, Gemini, Grok and Copilot cannot fork.
FORKERS = {"claude_bridge": fork_claude, "opencode_bridge": fork_opencode, "kilo_bridge": fork_opencode,
           "codex_bridge": fork_codex}


# How long a refused pairing waits before it asks again.
REFUSED_POLL_SECS = 300


def cmd_auto(session):
    os.umask(0o077)
    if only_removed_routes():
        sys.exit("every route is for a removed bridge, so there is nothing to answer: `remove-route` it and "
                 "`add-route` another bridge")
    no_core_dumps()
    ensure_runtime()
    check_sandbox()
    reattach_servers()
    threading.Thread(target=reap_servers, daemon=True).start()
    threading.Thread(target=cleanup_scheduler, daemon=True).start()
    threading.Thread(target=limits_scheduler, daemon=True).start()
    threading.Thread(target=update_scheduler, daemon=True).start()
    forks = fork_support()
    if not PAIRINGS:
        sys.exit("not paired: run `harness-bridge.py pair URL CODE` with the code from the Models page")
    routes = load_routes()
    maybe_import_opencode_auth(routes)
    threading.Thread(target=models_scheduler, daemon=True).start()
    if routes and not LINUX and any(r["sandbox"] == "on" for r in routes) and not PERSONAL:
        sys.exit("refusing to start: a sandboxed route cannot run without bubblewrap")

    def serve(pairing):
        # One long-poll thread and connection per pairing; one thread per call, no cap: each call
        # already holds its own harness process.
        CURRENT.pairing = pairing
        refused = None
        while True:
            try:
                call = fetch(session, forks, pairing, routes)
            except SystemExit as error:
                # A refused poll would otherwise end this thread unseen while the program looks alive.
                if str(error) != refused:
                    refused = str(error)
                    print(f"pairing {pairing.get('client_id')}: the app refuses this connection, so it gets no "
                          f"calls; trying again every {REFUSED_POLL_SECS // 60} minutes. {refused}",
                          file=sys.stderr, flush=True)
                time.sleep(REFUSED_POLL_SECS)
                continue
            refused = None
            threading.Thread(target=answer, args=(call,), daemon=True).start()

    for pairing in PAIRINGS:
        if routes and not routes_of(pairing, routes):
            # Without a route the app would offer it calls for any bridge, which this computer was not set up for.
            print(f"pairing {pairing.get('client_id')} has no route, so it gets no calls: add one with "
                  "`add-route` and start again", file=sys.stderr, flush=True)
            continue
        threading.Thread(target=serve, args=(pairing,), daemon=True).start()
    while True:
        time.sleep(3600)


# The adapter `selftest` runs in place of freebuff-acp.
FAKE_ACP = """import json, os, pathlib, sys
turn = 0
def send(**message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)
def say(text):
    send(method="session/update", params={"update": {"sessionUpdate": "agent_message_chunk", "content": {"text": text}}})
for line in sys.stdin:
    message = json.loads(line)
    method, rid = message.get("method"), message.get("id")
    if method == "initialize":
        send(id=rid, result={})
    elif method == "session/new":
        send(id=rid, result={"sessionId": "fake"})
    elif method == "session/prompt":
        turn += 1
        say(f"turn {turn} ")
        if turn == 2:
            # What the real adapter misses: the end of the reply, only in Freebuff's own chat file.
            chat = pathlib.Path(os.environ["FREEBUFF_CONFIG_DIR"], "projects", "p", "chats", "c")
            chat.mkdir(parents=True)
            (chat / "chat-messages.json").write_text(json.dumps([{"variant": "ai", "content": "old"}, {"variant": "user"},
                {"variant": "ai", "blocks": [{"type": "text", "textType": "reasoning", "content": "hidden"},
                                             {"type": "text", "content": "turn 2 refused:no, whole reply"}]}]))
        if "WAIT" in message["params"]["prompt"][0]["text"]:
            continue
        send(id="p", method="session/request_permission", params={"options": [
            {"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]})
        say("refused:" + json.loads(sys.stdin.readline())["result"]["outcome"]["optionId"])
        if turn == 1:
            with open("calls.jsonl", "a") as log:
                log.write(json.dumps({"name": "file_list", "arguments": {}}) + "\\n")
        send(id=rid, result={"stopReason": "end_turn"})
"""


def selftest():
    assert 25 < POLL_TIMEOUT + 2 < 60
    # An interrupted harness's text, and the tool calls it asked for, go back as a late reply.
    printed = "\n".join(json.dumps(e) for e in [
        {"type": "assistant", "message": {"content": [{"type": "text", "text": "Half"},
                                                      {"type": "tool_use", "name": "file_write"}]}},
        {"type": "system"}]) + "\nnot json"
    assert stopped_text(printed, "claude") == "Half\n\nTool calls it asked for (not run): file_write"
    assert stopped_text(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": "Done"}}),
                        "codex") == "Done"
    assert stopped_text("", "claude") == ""
    streamed = "\n".join(json.dumps(e) for e in [
        {"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Done"}}},
        {"type": "stream_event", "event": {"type": "message_stop"}},
        {"type": "assistant", "message": {"content": [{"type": "text", "text": "Done"}]}},
        {"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "1. Al"}}},
        {"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "ps"}}},
        {"type": "stream_event", "event": {"type": "message_stop"}}, {"type": "result"}])
    assert stopped_text(streamed, "claude") == "Done\n\n1. Alps"
    folder = Path(tempfile.mkdtemp(prefix="harness-bridge-selftest-"))  # fresh: earlier runs leave state
    # Claude reads only inside the chat folder, also from a fork's stub; nothing else is allowed without asking.
    command = claude_command({"model": "m"}, folder / "forks" / "f", folder)
    settings = json.loads(command[command.index("--settings") + 1])
    assert command.count("--settings") == 1 and command[command.index("--permission-mode") + 1] == "dontAsk"
    assert settings["permissions"] == {"defaultMode": "dontAsk", "allow": [f"Read(/{folder.resolve()}/**)"]}
    assert settings["autoMemoryEnabled"] is False
    # A pre-allowed Read (--allowedTools) would bypass the folder rule: only WebAgent's own tools are listed there.
    assert command[command.index("--allowedTools") + 1] == "mcp__harness"
    global SESSIONS
    SESSIONS = folder
    body = {"model": "m", "messages": [{"role": "system", "content": "be brief"}, {"role": "user", "content": "hi"}],
            "tools": [{"type": "function", "function": {"name": "file_list", "parameters": {}}}]}
    _, state, delta = remember({"id": "a", "session": "s", "body": body})
    save_state(SESSIONS / "s", state)
    assert delta["new"] == body["messages"][1:] and delta["instructions"] and delta["tools_added"] == ["file_list"]
    body["messages"] += [{"role": "assistant", "content": "hello"}, {"role": "user", "content": "again"}]
    _, state, delta = remember({"id": "b", "session": "s", "body": body})
    save_state(SESSIONS / "s", state)
    assert len(delta["new"]) == 2 and delta["instructions"] is None and not delta["rewritten"]
    body["messages"][0]["content"] = "be brief\nuse tools"
    body["tools"].append({"type": "function", "function": {"name": "file_read", "parameters": {}}})
    _, state, delta = remember({"id": "b2", "session": "s", "body": body})
    save_state(SESSIONS / "s", state)
    assert resumable({"opencode_session": "x"}, "opencode_session", delta)
    update = "\n".join(updates(delta, SESSIONS / "s"))
    assert "+use tools" in update and '"file_read"' in update and '"file_list"' not in update
    # A fork reads the chat's state but never writes it, and gets only what is new.
    saved = (SESSIONS / "s" / "state.json").read_text()
    fork_body = json.loads(json.dumps(body))
    fork_body["messages"].append({"role": "user", "content": "summarize"})
    _, _, delta = fork_delta({"id": "f", "session": "s", "body": fork_body})
    assert delta["new"] == [{"role": "user", "content": "summarize"}] and not delta["rewritten"]
    assert (SESSIONS / "s" / "state.json").read_text() == saved
    # A closing call's private closer stays out of the recorded conversation, so the next turn and a
    # fork still append to the session instead of rewriting it.
    closing = {**body, "messages": body["messages"] + [{"role": "user", "content": "label this run"}],
               "webagent_closing": True}
    _, state, delta = remember({"id": "k", "session": "s", "body": closing})
    save_state(SESSIONS / "s", state)
    assert delta["new"] == [{"role": "user", "content": "label this run"}] and not delta["rewritten"]
    later = {**body, "messages": body["messages"] + [{"role": "user", "content": "next task"}]}
    _, _, delta = fork_delta({"id": "f2", "session": "s", "body": later})
    assert delta["new"] == [{"role": "user", "content": "next task"}] and not delta["rewritten"]
    body["messages"] = body["messages"][:1] + [{"role": "user", "content": "summary"}]
    _, _, delta = remember({"id": "c", "session": "s", "body": body})
    assert delta["rewritten"] and len(delta["new"]) == 1
    # After a fold the summary blocks it shares with the previous call go into a checkpoint session;
    # the next fold extends that checkpoint, a short addition reuses it, a new model starts over.
    system, tail = {"role": "system", "content": "i"}, {"role": "user", "content": "tail"}
    # A call-scoped note after the history is shown at the end and never counts as history.
    noted = {}
    note = lambda text: {"role": "system", "content": text}
    changes(folder, noted, {"model": "m", "messages": [system, tail, note("step one")]}, 1)
    nxt = changes(folder, noted, {"model": "m", "messages": [system, tail, {"role": "user", "content": "b"},
                                                             note("step two")]}, 2)
    assert not nxt["rewritten"] and [m["content"] for m in nxt["new"]] == ["b"]
    shown = prompt_for({"body": {"model": "m", "messages": []}}, nxt, False)
    assert shown.endswith("step two") and "step one" not in shown
    # The same guidance on a later step of the same turn is not given to the harness session again.
    again = changes(folder, noted, {"model": "m", "messages": [system, tail, {"role": "user", "content": "b"},
                                                               {"role": "assistant", "content": "c"}, note("step two")]}, 3)
    shown = prompt_for({"body": {"model": "m", "messages": []}}, again, False)
    assert again["notes_repeated"] and "step two" not in shown
    # A closing call carries no guidance and does not count as a change.
    changes(folder, noted, {"model": "m", "webagent_closing": True, "messages": [system, tail,
            {"role": "user", "content": "b"}, {"role": "assistant", "content": "c"}, {"role": "user", "content": "label"}]}, 4)
    # Unchanged guidance goes in again with the next user message.
    later = changes(folder, noted, {"model": "m", "messages": [system, tail, {"role": "user", "content": "b"},
                                   {"role": "assistant", "content": "c"}, {"role": "user", "content": "d"}, note("step two")]}, 5)
    shown = prompt_for({"body": {"model": "m", "messages": []}}, later, False)
    assert not later["notes_repeated"] and shown.endswith("step two")
    # Changed guidance goes in at the next step.
    changed = changes(folder, noted, {"model": "m", "messages": [system, tail, {"role": "user", "content": "b"},
                                     {"role": "assistant", "content": "c"}, {"role": "user", "content": "d"},
                                     {"role": "assistant", "content": "e"}, note("step three")]}, 6)
    shown = prompt_for({"body": {"model": "m", "messages": []}}, changed, False)
    assert shown.endswith("step three")
    # The clean-up schedule: a daily slot fires once after it passes, "every Nh" by elapsed time.
    noon = time.mktime(time.localtime()[:3] + (12, 0, 0, 0, 0, -1))
    assert cleanup_due(["daily 03:00"], noon - 12 * 3600, noon) and not cleanup_due(["daily 03:00"], noon - 3600, noon)
    assert cleanup_due(["daily 03:00, 11:30"], noon - 3600, noon)
    assert cleanup_due(["every 6h"], noon - 7 * 3600, noon) and not cleanup_due(["every 6h"], noon - 3600, noon)
    weekday = DAYS[time.localtime(noon).tm_wday]
    assert cleanup_due([f"weekly {weekday} 11:00"], noon - 3600 * 2, noon)
    assert not cleanup_due([f"weekly {DAYS[(DAYS.index(weekday) + 1) % 7]} 11:00"], noon - 3600 * 2, noon)
    # A fork planned before the chat's later steps still forks, and names where its summary ends.
    raced = {}
    history = [system, tail, {"role": "user", "content": "b"}]
    changes(folder, raced, {"model": "m", "messages": history + [{"role": "user", "content": "later"}]}, 1)
    fork = changes(folder, dict(raced), {"model": "m", "messages": history + [{"role": "user", "content": "summarize"}]}, 0)
    planned = fork_plan(raced, fork, {"model": "m", "messages": history + [{"role": "user", "content": "summarize"}]}, "s")
    assert not planned["rewritten"] and planned["new"][-1]["content"] == "summarize"
    assert "1 more item" in planned["new"][0]["content"] and "\"b\"" in planned["new"][0]["content"]
    try:
        fork_plan(raced, fork, {"model": "m", "messages": [system, {"role": "user", "content": "other"},
                                                          {"role": "user", "content": "summarize"}]}, None)
        raise AssertionError("a fork without a session must be refused")
    except RuntimeError as error:
        assert "no harness session" in str(error)
    blocks = [{"role": "user", "content": f"Summary block {n} " + "x" * CHECKPOINT_MIN_CHARS} for n in (1, 2)]
    chat = {}
    changes(folder, chat, {"model": "m", "messages": [system, blocks[0], {"role": "user", "content": "a"}]}, 1)
    second = {"model": "m", "messages": [system, blocks[0], blocks[1], tail]}
    folded = changes(folder, chat, second, 2)
    plan = checkpoint_plan(chat, "claude_checkpoint", folded, second)
    assert plan == {"base": None, "keep": 1, "extend": True}
    assert "Summary block 1" in checkpoint_prompt({"body": second}, plan, folder) and "Summary block 2" not in \
        checkpoint_prompt({"body": second}, plan, folder)
    assert "Summary block 2" in continued_prompt({"body": second}, 1, folder)
    chat["claude_checkpoint"] = checkpoint_record(plan, chat, folded, second, "cp1")
    third = {"model": "m", "messages": [system, blocks[0], blocks[1], {"role": "user", "content": "block 3"}, tail]}
    later = changes(folder, dict(chat), third, 3)
    assert checkpoint_plan(chat, "claude_checkpoint", later, third) == \
        {"base": chat["claude_checkpoint"], "keep": 2, "extend": True}
    short = {"model": "m", "messages": [system, blocks[0], {"role": "user", "content": "b2"}, tail]}
    assert checkpoint_plan(chat, "claude_checkpoint", changes(folder, dict(chat), short, 3), short) == \
        {"base": chat["claude_checkpoint"], "keep": 1, "extend": False}
    other = dict(third, model="n")
    assert checkpoint_plan(chat, "claude_checkpoint", changes(folder, dict(chat), other, 3), other)["base"] is None
    assert checkpoint_plan(chat, "claude_checkpoint", dict(later, folded=False), third) is None
    assert continued_prompt({"body": second}, 1, folder).startswith(CHECKPOINT_CONTINUED)
    # A WebAgent that names its folds: only a rewrite bringing a new fold keeps checkpoints; a changed
    # earlier message under the same fold starts a plain fresh session.
    named = {}
    changes(folder, named, dict(second, webagent_history={"revision": 0, "fold": "seg-1"}), 1)
    edited = dict(third, webagent_history={"revision": 0, "fold": "seg-1"})
    same = changes(folder, named, edited, 2)
    assert same["rewritten"] and not same["folded"] and checkpoint_plan(named, "claude_checkpoint", same, edited) is None
    refolded = dict(second, webagent_history={"revision": 0, "fold": "seg-2"})
    again = changes(folder, named, refolded, 3)
    assert again["rewritten"] and again["folded"] and named["fold"] == "seg-2"
    assert claude_usage({"usage": {"input_tokens": 1, "cache_read_input_tokens": 10, "output_tokens": 2}}) == \
        {"prompt_tokens": 11, "completion_tokens": 2, "total_tokens": 13, "prompt_tokens_details": {"cached_tokens": 10, "cache_write_tokens": 0}}
    assert opencode_usage({"input": 0, "output": 0, "cached": 0}) is None
    # Usage read back from the server: only this run's replies, newest one's prompt, outputs summed.
    listed = [{"time": {"created": 300}, "tokens": {"input": 10, "output": 4, "cache": {"read": 90, "write": 2}}},
              {"time": {"created": 250}, "type": "user"},
              {"time": {"created": 200}, "tokens": {"input": 12, "output": 5, "cache": {"read": 80}}},
              {"time": {"created": 100}, "tokens": {"input": 99, "output": 99}}]
    assert steps_usage(listed, 150) == {"input": 102, "output": 9, "cached": 90, "cache_write": 2}
    assert steps_usage(listed, 400) is None
    # Old fork and checkpoint sessions go; the live session, the checkpoint and recent ones stay.
    project = folder / "claude-project"
    project.mkdir()
    for name, age in (("live", 9e5), ("point", 9e5), ("spent", 9e5), ("recent", 60)):
        (project / f"{name}.jsonl").write_text("{}")
        os.utime(project / f"{name}.jsonl", (time.time() - age, time.time() - age))
    (project / "spent").mkdir()
    prune_claude_sessions(folder, {"claude_session": "live", "claude_checkpoint": {"session": "point"}}, project)
    assert sorted(p.name for p in project.iterdir()) == ["live.jsonl", "point.jsonl", "recent.jsonl"]
    assert claude_project(Path("/home/a/x.y/s-1")).name == "-home-a-x-y-s-1"
    # The session log gives exact figures: the newest counted request's prompt, outputs summed.
    log = project / "log-session.jsonl"
    stamp = lambda offset: time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() + offset))
    entry = lambda at, mid, usage: json.dumps({"type": "assistant", "timestamp": stamp(at),
                                               "message": {"id": mid, "usage": usage}})
    log.write_text("\n".join([
        entry(-600, "old", {"input_tokens": 9, "output_tokens": 9}),
        entry(-5, "a", {"input_tokens": 3, "cache_read_input_tokens": 100, "output_tokens": 7}),
        entry(-5, "a", {"input_tokens": 3, "cache_read_input_tokens": 100, "output_tokens": 7}),
        entry(-4, "z", {"input_tokens": 0, "output_tokens": 0}),
        entry(-3, "b", {"input_tokens": 2, "cache_read_input_tokens": 107, "cache_creation_input_tokens": 4,
                        "output_tokens": 5})]))
    assert claude_session_usage(folder, "log-session", time.time() - 60, project) == {
        "prompt_tokens": 113, "completion_tokens": 12, "total_tokens": 125,
        "prompt_tokens_details": {"cached_tokens": 107, "cache_write_tokens": 4}}
    assert claude_session_usage(folder, "missing", 0, project) is None
    # A run that called a tool made two requests: the prompt is one request's, not their sum.
    assert claude_usage({"num_turns": 2, "usage": {"input_tokens": 2, "cache_read_input_tokens": 198_000,
                                                   "output_tokens": 30}})["prompt_tokens"] == 99_001
    message = parse_reply('{"content":"","tool_calls":[{"name":"file_list","arguments":{}}]}', body)
    assert message["tool_calls"][0]["function"] == {"name": "file_list", "arguments": "{}"}
    assert classify("Upstream request failed: [prefill_cap_refused] the cell is at capacity; retry shortly (after 30 s)") \
        == ("overloaded", 30)
    assert classify("['Upstream request failed: Insufficient account funds']")[0] == "quota"
    assert classify("Free usage limit reached. Free models work in OpenCode")[0] == "quota"
    assert classify("ENOENT: no such file") is None
    failure = harness_failure(["Upstream request failed: [overloaded] the server is overloaded; retry shortly"], 1, "")
    assert (failure.source, failure.category, failure.retry_after) == ("upstream", "overloaded", None)
    assert harness_failure([], 1, "crash").source == "harness"
    assert classify({"type": "provider.internal", "status": 503,
                     "message": "[overloaded] the server is overloaded; retry shortly (after 20 s)"}) == ("overloaded", 20)
    assert classify({"type": "provider.internal", "status": 500, "message": "boom"}) == ("upstream", None)
    CURRENT.call = "stop-me"
    process = start_harness(["sleep", "30"])
    stop_calls(["stop-me"])
    assert process.wait(timeout=5) != 0
    try:
        check_stopped()
        raise AssertionError("a stopped call must not reply")
    except Stopped:
        pass
    RUNNING.clear(), STOPPED.clear()
    CURRENT.call = None
    global TIMING
    TIMING = folder / "timing.jsonl"
    fetched = time.time()
    state = {"replied_at": fetched - 3}
    record({"id": "d", "session": "s", "body": body, "fetched_at": fetched}, state, {"new": [{"role": "tool"}]},
           fetched, fetched + 1, {"duration_ms": 800})
    row = json.loads(TIMING.read_text())
    assert not row["user_turn"] and 2.9 < row["gap_s"] < 3.5 and state["replied_at"] >= fetched
    cmd_stats(1)
    # Freebuff: a stand-in adapter speaks ACP; it asks for a permission (refused) and calls one tool.
    global post, freebuff_command, FREEBUFF_SETTLE_SECS
    posted, real_post = [], post
    post = lambda path, payload, timeout=60, url=None, pairing=None: posted.append((path, payload))
    saved_command, saved_settle = freebuff_command, FREEBUFF_SETTLE_SECS
    fake = folder / "fake-acp.py"
    fake.write_text(FAKE_ACP)
    freebuff_command, FREEBUFF_SETTLE_SECS = (lambda: [sys.executable, str(fake)]), (0, 0)
    fb_call = {"session": "s", "provider": "freebuff_bridge", "body": body, "owner_chat": True}
    try:
        answer({**fb_call, "id": "m", "fetched_at": time.time()})
        # A harness failure is reported at once instead of leaving the call to time out.
        answer({"id": "x", "session": "s", "provider": "unknown_bridge", "body": body})
        # A fork this client cannot make fails at once, so WebAgent summarizes with its System model.
        global FORK_SUPPORT
        FORK_SUPPORT = []
        answer({"id": "y", "session": "s", "provider": "claude_bridge", "fork": True, "body": body})
        # Someone else's chat on an unsandboxed harness is refused before anything runs.
        answer({"id": "z", "session": "s2", "provider": "gemini_bridge", "owner_chat": False, "body": body})
        # The next turn goes to the same adapter; a stop cancels it, sends its text late and ends it.
        told = dict(body, messages=body["messages"] + [{"role": "assistant", "content": "hi"},
                                                       {"role": "user", "content": "second"}])
        answer({**fb_call, "id": "f", "body": told, "fetched_at": time.time()})
        slow = dict(told, messages=told["messages"] + [{"role": "user", "content": "WAIT"}])
        threading.Timer(1.5, stop_calls, [["w"]]).start()
        answer({**fb_call, "id": "w", "body": slow, "fetched_at": time.time()})
        assert not FREEBUFF_CHATS
    finally:
        post, freebuff_command, FREEBUFF_SETTLE_SECS = real_post, saved_command, saved_settle
        drop_freebuff(folder / "s")
    # Each call heartbeats as it starts; the replies follow.
    assert any(path.endswith("/progress") and body == {"id": "x"} for path, body in posted)
    posted = [entry for entry in posted if not entry[0].endswith("/progress")]
    assert posted and posted[0][0] == "/api/v3/harness-bridge/reply"
    assert posted[0][1]["message"]["tool_calls"][0]["function"]["name"] == "file_list"
    assert posted[1][1] == {"id": "x", "error": "no harness for unknown_bridge on this client", "source": "harness"}
    assert posted[2][1] == {"id": "y", "error": "no session fork for claude_bridge on this client", "source": "harness"}
    assert posted[3][1]["id"] == "z" and posted[3][1]["error"].startswith("refused: this client runs gemini_bridge")
    assert posted[0][1]["message"]["content"] == "turn 1 refused:no"
    assert posted[4][1]["id"] == "f" and posted[4][1]["message"]["content"] == "turn 2 refused:no, whole reply"
    assert posted[5][1] == {"id": "w", "late": True, "message": {"role": "assistant", "content": "turn 3 "}}
    assert acp_refusal({}) == {"outcome": "cancelled"}
    assert not (folder / "s2").exists()
    # A usage limit leads the failure (WebAgent keeps 300 characters), from an error event, never the model's text.
    tail = '{"type":"result","exitCode":1,"sessionId":"' + "0" * 280 + '"}'
    limited = ('{"type":"session.error","data":{"message":"You have hit your usage limit; try again at Dec 22nd, '
               '10:41 AM."}}')
    said = '{"type":"assistant.message","data":{"content":"I may hit a rate limit soon."}}'
    copilot_error = limit_failure("copilot", 1, tail, "\n".join([said, limited, tail]))
    assert str(copilot_error).startswith("copilot failed (1): You have hit your usage limit; try again at Dec 22nd")
    assert (copilot_error.source, copilot_error.category) == ("upstream", "quota")
    assert limit_notice("\n".join([said, tail])) is None
    assert limit_failure("claude", 1, "5-hour limit reached \u2219 resets 3pm").category == "quota"
    # Limit snapshots: Claude's rate_limit_event, keyed by the current route; "over" from a rejected window.
    CURRENT.route = {"id": "r1", "provider": "claude_bridge"}
    claude_limits({"status": "allowed", "unifiedWindows": {
        "five_hour": {"utilization": 0.11, "resetsAt": 100, "status": "allowed"},
        "seven_day": {"utilization": 0.61, "resetsAt": 200, "status": "allowed"}}})
    snap = limits_of(["r1"])["r1"]
    assert (snap["status"], snap["windows"]) == ("ok", [{"name": "5h", "used_percent": 11.0, "resets_at": 100},
                                                        {"name": "week", "used_percent": 61.0, "resets_at": 200}])
    claude_limits({"status": "rejected", "unifiedWindows": {"five_hour": {"utilization": 1.0, "status": "rejected"}}})
    assert limits_of(["r1"])["r1"]["status"] == "over"
    # A failed call's "over" note (no windows) is dropped once a call answers; reported windows stay.
    clear_failed_limit("r1")
    assert limits_of(["r1"])["r1"]["status"] == "over"
    note_limits("opencode_bridge", status="over", detail="Free usage limit reached", key="r2")
    clear_failed_limit("r2")
    assert "r2" not in limits_of(["r2"])
    CURRENT.route = None
    with LIMITS_LOCK:
        LIMITS.clear()
    apply_settings({"heartbeat_seconds": 7, "stall_seconds": "x", "probe_seconds": 0})
    assert (HEARTBEAT_SECS, STALL_SECS, PROBE_SECS) == (7, 120, 30)
    # Bridge sandbox (bridge hardening): the arguments hide /home and /var, bind only the folders
    # given (read-only ones last), scrub the session bus, and keep the network.
    global SANDBOX, PERSONAL, CODEX_FEATURES
    inside, readonly = folder / "chat", folder / "stub.py"
    readonly.write_text("")
    args = sandbox_args([inside], [readonly], home=Path("/home/someone"), cwd=inside, bwrap="bwrap")
    pairs = list(zip(args, args[1:]))
    assert args[0] == "bwrap" and args[-1] == "--" and "--unshare-all" in args and "--share-net" in args
    assert "--new-session" in args and "--die-with-parent" in args
    assert ("--tmpfs", "/home") in pairs and ("--tmpfs", "/tmp") in pairs and ("--unsetenv", "DBUS_SESSION_BUS_ADDRESS") in pairs
    assert args.index(str(readonly)) > args.index(str(inside)) > args.index("/home")
    assert not any(a in args for a in ("/var/lib", "/run/user", "/run/docker.sock", "/root"))
    assert ("--chdir", str(inside)) in pairs and ("--setenv", "HOME") in pairs
    # Without a proven sandbox nothing is reported sandboxed, so only owner chats are answered.
    saved = SANDBOX, PERSONAL, CODEX_FEATURES
    SANDBOX, PERSONAL = None, False
    assert confined() == [] and sandboxed(["x"], "codex_bridge") == ["x"]
    assert may_answer({"provider": "codex_bridge", "owner_chat": True})
    assert not may_answer({"provider": "codex_bridge", "owner_chat": False}) and not may_answer({"provider": "codex_bridge"})
    SANDBOX = "bwrap"
    assert may_answer({"provider": "codex_bridge"}) and not may_answer({"provider": "gemini_bridge"})
    assert not may_answer({"provider": "claude_bridge"})
    # Codex's own tools are off by its switches when sandboxed, as before in personal-use mode.
    CODEX_FEATURES = ["shell_tool", "apps", "web_search_request"]
    command = codex_command({"model": "m"}, folder, ["-"])
    assert ("--disable", "shell_tool") in list(zip(command, command[1:])) and "web_search=\"disabled\"" in command
    PERSONAL = True
    assert confined() == [] and "--disable" not in codex_command({"model": "m"}, folder, ["-"])
    # Missing bubblewrap refuses to start, naming it; personal-use mode starts without it.
    real_which, shutil.which = shutil.which, lambda name: None if name == "bwrap" else real_which(name)
    try:
        PERSONAL = False
        try:
            check_sandbox()
            raise AssertionError("started without bubblewrap")
        except SystemExit as stop:
            assert "bubblewrap" in str(stop)
        PERSONAL = True
        check_sandbox()
    finally:
        shutil.which = real_which
        SANDBOX, PERSONAL, CODEX_FEATURES = saved
    # Where bubblewrap exists, the real probe must see none of the account.
    if shutil.which("bwrap"):
        probe = Path(tempfile.mkdtemp(prefix="probe-", dir=folder))
        done = subprocess.run(sandbox_args([probe], home=REAL_HOME, bwrap=shutil.which("bwrap"))
                              + [sys.executable, "-I", "-c", SANDBOX_PROBE, str(REAL_HOME), str(ROOT), str(probe)],
                              capture_output=True, text=True, timeout=30)
        assert done.stdout.strip() == "ok", done.stdout + done.stderr
    # Chat ids never reach logs or timing records in the clear.
    assert tag("chat-1") != "chat-1" and len(tag("chat-1")) == 10 and tag(None) == "-"
    # Each chat's OpenCode server has its own password (a fixed master here: no file is written).
    global SERVER_PASSWORD
    SERVER_PASSWORD = SERVER_PASSWORD or "selftest-master"
    assert password_for("/a") != password_for("/b") and password_for("/a") == password_for("/a")
    # client.json: the older single pairing and the new list both parse; a pairing without a secret is refused.
    old = parse_pairings({"url": "https://a/", "client_id": "c1", "secret": "x"})
    assert old == [{"url": "https://a", "client_id": "c1", "secret": "x", "name": "", "label": ""}]
    new = parse_pairings({"pairings": [{"url": "https://a", "client_id": "c1", "secret": "x", "name": "n"},
                                       {"url": "https://a", "client_id": "c2", "secret": "y", "label": "personal"}]})
    assert [p["client_id"] for p in new] == ["c1", "c2"] and new[1]["label"] == "personal" and parse_pairings({}) == []
    for bad in ({"pairings": [{"url": "u", "client_id": "c"}]},):
        try:
            parse_pairings(bad)
            raise AssertionError("pairing without a secret accepted")
        except ValueError:
            pass
    written = folder / "client-test.json"
    write_private(written, {"pairings": new})
    assert parse_pairings(json.loads(written.read_text())) == new and (os.name == "nt" or written.stat().st_mode & 0o777 == 0o600)
    # routes.json validation.
    good = validate_routes([{"id": "oc-1", "provider": "opencode_bridge", "pairings": ["c1"], "agents": ["a_1"],
                             "sandbox": "on"},
                            {"id": "grok", "provider": "grok_bridge", "sandbox": "off-acknowledged", "home": "/h"}])
    assert good[1]["pairings"] == "all" and good[1]["agents"] == [] and good[1]["home"] == "/h"
    for bad in ({"id": "x y", "provider": "grok_bridge", "sandbox": "on"},
                {"id": "x", "provider": "nope", "sandbox": "on"},
                {"id": "x", "provider": "grok_bridge", "sandbox": "off"},
                {"id": "x", "provider": "grok_bridge", "sandbox": "on", "pairings": "some"},
                {"id": "x", "provider": "grok_bridge", "sandbox": "on", "agents": ["bad agent"]}):
        try:
            validate_routes([bad])
            raise AssertionError(f"invalid route accepted: {bad}")
        except ValueError:
            pass
    try:
        validate_routes([good[0], good[0]])
        raise AssertionError("duplicate route id accepted")
    except ValueError:
        pass
    assert [r["id"] for r in routes_of({"client_id": "c2"}, good)] == ["grok"]
    # Detected OpenCode models: valid, unique, bounded, and reported only for routes that have them.
    assert parse_opencode_models("opencode/a-free\n\nbad model\nopencode/a-free\nopencode/b:v1\r\n") == [
        "opencode/a-free", "opencode/b:v1"]
    assert len(parse_opencode_models("\n".join(f"p/m{i}" for i in range(MAX_ROUTE_MODELS + 20)))) == MAX_ROUTE_MODELS
    assert not parse_opencode_models(f"p/{'m' * 128}") and not parse_opencode_models("p/a b")
    # Other harnesses' listings parse to valid ids (captured CLI output shapes).
    assert parse_claude_models('{"type":"x"}\n{"response":{"response":{"models":[{"value":"default",'
                               '"resolvedModel":"claude-opus-5-5"},{"value":"fable","resolvedModel":'
                               '"claude-fable-5-2"},{"value":"opus","resolvedModel":"claude-opus-5-5"}]}}}') == [
        "claude-opus-5-5", "claude-fable-5-2"]
    assert parse_codex_models('{"models":[{"slug":"gpt-6-luna"},{"slug":"bad slug"}]}') == ["gpt-6-luna"]
    assert parse_codex_models("not json") == []
    assert codex_facts('{"models":[{"slug":"gpt-x","context_window":500000,"input_modalities":["text"],'
                       '"supported_reasoning_levels":[{"effort":"low"}]}]}') == [
        {"id": "gpt-x", "context": 500000, "input": ["text"], "efforts": ["low"]}]
    assert codex_facts("not json") == [] and claude_facts("not json") == []
    assert claude_facts('{"response":{"response":{"models":[{"resolvedModel":"claude-x",'
                        '"supportedEffortLevels":["low","max"]}]}}}') == [{"id": "claude-x", "efforts": ["low", "max"]}]
    assert gemini_facts("Models:\n\nauto (Auto)\n  Description: x\n  Context limit: 1,048,576 input tokens / 65,536 "
                        "output tokens\n\nplain (P)\n\ng-2 (g-2)\n  Context limit: 2,000 input tokens / 1,000 output "
                        "tokens\n") == [{"id": "auto", "context": 1048576, "max_output": 65536},
                                        {"id": "g-2", "context": 2000, "max_output": 1000}]
    assert opencode_facts([{"providerID": "opencode", "modelID": "a", "limit": {"context": 9000, "output": 0},
                            "capabilities": {"input": ["text"]}, "cost": [{"input": 0, "output": 0}]}]) == [
        {"id": "opencode/a", "context": 9000, "max_output": 0, "input": ["text"], "free": True}]
    listing = ("kilo/a/b:free\n" + json.dumps({"id": "a/b:free", "providerID": "kilo", "name": "B", "isFree": True,
        "limit": {"context": 9000, "output": 100}, "capabilities": {"input": {"text": True, "image": False}},
        "variants": {"low": {}, "high": {}}}, indent=2) + "\nkilo/c\n{\n \"id\": \"c\", \"providerID\": \"kilo\"\n}\n")
    # Freebuff runs in the sandbox but is never reported as sandboxed, so visitors need an acknowledged route.
    assert "freebuff_bridge" not in SANDBOXED and not may_answer({"provider": "freebuff_bridge"})
    assert parse_kilo_models(listing) == ["kilo/a/b:free", "kilo/c"] and parse_kilo_models("no models") == []
    assert kilo_facts(listing) == [{"id": "kilo/a/b:free", "name": "B", "context": 9000, "max_output": 100,
                                    "input": ["text"], "efforts": ["low", "high"], "free": True}, {"id": "kilo/c"}]
    # Kilo's error events, and its own layout, address and settings beside OpenCode's.
    kilo_error = error_of({"error": {"name": "APIError", "data": {"message": "Unauthorized: sign in", "statusCode": 401}}})
    assert kilo_error == {"type": "APIError", "message": "Unauthorized: sign in", "status": 401}
    assert harness_failure([kilo_error], 1, "", "kilo").category == "auth"
    kilo_work, open_work = folder / "kilo" / "chat", folder / "opencode" / "chat"
    assert json.loads(opencode_config(kilo_work, "kilo/a:free"))["agent"]["webagent-bridge"]["permission"] == {
        "*": "deny", "webagent_*": "allow"}
    assert (own_tools(open_work, "opencode/a"), own_tools(open_work, "x/a")) == ("ask", "deny")
    assert run_command("U", kilo_work, "m")[1:6] == ["run", "--attach", "U", "--dir", str(kilo_work)]
    assert run_command("U", open_work, "m")[1:4] == ["run", "--server", "U"]
    assert parse_gemini_models("Available Gemini Models:\n\nauto (Auto)\n  Description: x (y)\n"
                               "gemini-2.5-pro (gemini-2.5-pro)\n") == ["auto", "gemini-2.5-pro"]
    assert parse_grok_models("Default model: grok-4.6\n\nAvailable models:\n  * grok-4.6 (default)\n"
                             "  - grok-4.5\n") == ["grok-4.6", "grok-4.5"]
    assert parse_agy_models("Fetching available models...\ngemini-helium-high\tGemini Helium (High)\n") == [
        "gemini-helium-high"]
    saved_models = dict(ROUTE_MODELS)
    try:
        ROUTE_MODELS.clear()
        ROUTE_MODELS[route_model_key(good[0])] = {"models": ["opencode/a-free"], "tried": time.time()}
        assert route_report(good[0])["models"] == ["opencode/a-free"]
        assert "models" not in route_report(good[1])
    finally:
        ROUTE_MODELS.clear()
        ROUTE_MODELS.update(saved_models)
    # A call names a route this pairing has, for its provider and (when listed) its agent; else refused.
    call = {"provider": "opencode_bridge", "route": "oc-1", "agent_id": "a_1"}
    assert route_for(call, good) == (good[0], None)
    assert route_for({**call, "route": "missing"}, good)[1].startswith("unknown route")
    assert "does not serve agent" in route_for({**call, "agent_id": "other"}, good)[1]
    assert "serves opencode_bridge" in route_for({**call, "provider": "grok_bridge"}, good)[1]
    assert route_for({"provider": "grok_bridge"}, good) == (good[1], None)  # older server: first of its provider
    assert route_for({"provider": "codex_bridge"}, good) == (None, None)
    # Per-route folders and sandbox modes.
    saved = SANDBOX, PERSONAL
    try:
        SANDBOX, PERSONAL = "bwrap", False
        assert confined(good) == ["opencode_bridge"]
        CURRENT.route = good[1]
        assert sessions_dir() == RUNTIME / "routes" / "grok" / "sessions" and harness_home() == Path("/h")
        assert sandboxed(["x"], "grok_bridge") == ["x"] and may_answer({"provider": "grok_bridge"})
        CURRENT.route = good[0]
        assert opencode_dir() == RUNTIME / "routes" / "oc-1" / "opencode" and sandbox_active("opencode_bridge")
    finally:
        CURRENT.route = None
        SANDBOX, PERSONAL = saved
    assert sessions_dir() == SESSIONS
    # The fixed per-OS install folder.
    real_platform = sys.platform
    try:
        sys.platform = "linux"
        assert install_dir(env={}, home="/u") == Path("/u/.local/share/webagent-bridge")
        assert install_dir(env={"XDG_DATA_HOME": "/x"}, home="/u") == Path("/x/webagent-bridge")
        sys.platform = "darwin"
        assert install_dir(env={}, home="/u") == Path("/u/Library/Application Support/WebAgent Bridge")
        sys.platform = "win32"
        assert install_dir(env={"LOCALAPPDATA": "/L"}, home="/u") == Path("/L/WebAgent/Bridge")
        assert install_dir(env={}, home="/u") == Path("/u/AppData/Local/WebAgent/Bridge")
    finally:
        sys.platform = real_platform
    # An Undo moves WebAgent's history revision: the next call restarts even when it reads as an append.
    undo_body = {"model": "m", "messages": [{"role": "user", "content": "do it"}], "webagent_history": {"revision": 0}}
    _, state, delta = remember({"id": "u1", "session": "undo", "body": undo_body})
    save_state(SESSIONS / "undo", state)
    assert not delta["rewritten"] and state["history_revision"] == 0
    undo_body["webagent_history"] = {"revision": 1, "fold": None}
    _, state, delta = remember({"id": "u2", "session": "undo", "body": undo_body})
    assert delta["rewritten"] and delta["new"] == undo_body["messages"] and state["history_revision"] == 1
    assert not delta["folded"]
    # A WebAgent fork from the newest reply continues a copy of the original's session (Codex: a thread
    # fork at the first turn); a fork whose history differs starts fresh.
    saved_support, FORK_SUPPORT = FORK_SUPPORT, ["codex_bridge"]
    try:
        origin = {"model": "m", "messages": [{"role": "user", "content": "plan"}]}
        _, state, _ = remember({"id": "o1", "session": "origin", "provider": "codex_bridge", "body": origin})
        state["codex_session"] = "thread-1"
        save_state(SESSIONS / "origin", state)
        child = {"model": "m", "messages": origin["messages"] + [{"role": "assistant", "content": "ok"},
                                                                 {"role": "user", "content": "go"}],
                 "webagent_history": {"revision": 0, "fork_of": "origin"}}
        _, state, delta = remember({"id": "c1", "session": "child", "provider": "codex_bridge", "body": child})
        assert state["codex_session"] == "thread-1" and state["codex_fork_base"] == "thread-1"
        assert resumable(state, "codex_session", delta) and len(delta["new"]) == 2
        other = {**child, "messages": [{"role": "user", "content": "different"}]}
        _, state, _ = remember({"id": "c2", "session": "child2", "provider": "codex_bridge", "body": other})
        assert "codex_session" not in state and "codex_fork_base" not in state
    finally:
        FORK_SUPPORT = saved_support
    # A call's heartbeat carries the harness health its watcher reported; without a call it is bare.
    CURRENT.call = "h1"
    HEALTH["h1"] = {"stage": "waiting", "silent_seconds": 42, "last_activity_at": 100, "probed": 1}
    assert progress_body("h1") == {"id": "h1", "stage": "waiting", "silent_seconds": 42,
                                   "last_activity_at": 100, "probed": 1}
    HEALTH.clear()
    CURRENT.call = None
    assert progress_body("h1") == {"id": "h1"}
    note_health("waiting", silent_seconds=5)
    assert HEALTH == {}
    print("selftest ok")


# The daily clean-up (`cleanup.json` beside the chat folders, read at each check). A chat idle longer
# than max_idle_hours loses its harness sessions and its folder: WebAgent's history is the record, so
# its next call starts a fresh harness session (an idle session would get no cache hit anyway).
# Active chats keep only their newest request copies (a debugging record).
CLEANUP_FILE = ROOT / "cleanup.json"
CLEANUP_LOG = ROOT / "cleanup.jsonl"
CLEANUP_DEFAULTS = {"enabled": True, "max_idle_hours": 2, "keep_requests_per_chat": 1,
                    "schedule": ["every 1h"]}
DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]


def cleanup_settings():
    try:
        saved = json.loads(CLEANUP_FILE.read_text())
    except (OSError, ValueError):
        saved = {}
    return {**CLEANUP_DEFAULTS, **(saved if isinstance(saved, dict) else {})}


def cleanup_due(schedule, last, now):
    """Whether a slot of `schedule` fell after `last` and by `now` (local time). Slots: "daily HH:MM"
    (several times allowed: "daily 03:00, 15:00"), "weekly mon HH:MM", "every Nh"."""
    for entry in schedule:
        words = entry.replace(",", " ").split()
        if not words:
            continue
        if words[0] == "every" and len(words) == 2 and words[1].endswith("h"):
            if now - last >= float(words[1][:-1]) * 3600:
                return True
            continue
        days = DAYS if words[0] == "daily" else [w for w in words[1:] if w in DAYS] if words[0] == "weekly" else []
        times = [w for w in words[1:] if ":" in w]
        for back in range(8):  # each local day from today back a week
            day = time.localtime(now - back * 86400)
            if DAYS[day.tm_wday] not in days:
                continue
            for hhmm in times:
                hour, minute = (int(x) for x in hhmm.split(":"))
                slot = time.mktime((day.tm_year, day.tm_mon, day.tm_mday, hour, minute, 0, 0, 0, -1))
                if last < slot <= now:
                    return True
    return False


def chat_folders():
    """(chat folder, the folder holding the harnesses' work folders) for the default folders and every route's."""
    roots = [(SESSIONS, RUNTIME)]
    routes = RUNTIME / "routes"
    if routes.is_dir():
        roots += [(r / "sessions", r) for r in sorted(routes.iterdir()) if r.is_dir()]
    return [(chat, home) for sessions, home in roots if sessions.is_dir() for chat in sorted(sessions.iterdir())]


SESSION_ID_RE = re.compile(r"[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")


def both_homes():
    """The route's sign-in home and this user's: Claude and Gemini run with this user's home even on a route
    that has its own. What they keep is matched by the chat folder's full path, so looking in both is safe."""
    return list(dict.fromkeys((harness_home(), Path.home())))


def drop_cli_sessions(chat, state):
    """Delete what Gemini, Grok, Copilot and Antigravity keep of a chat in their own stores; returns how many
    sessions went. Grok and Gemini keep a folder per work folder, the other two name files after the session."""
    grok = harness_home() / ".grok" / "sessions" / urllib.parse.quote(str(chat), safe="")
    found = list(grok.glob("*-*-*-*-*"))
    gemini = harness_home() / ".gemini"
    own = [grok]
    for mark in [mark for home in both_homes() for kind in ("tmp", "history")
                 for mark in (home / ".gemini").glob(kind + "/*/.project_root")]:
        with contextlib.suppress(OSError, ValueError):
            if mark.read_text().strip() == str(chat):
                own.append(mark.parent)
                found += mark.parent.glob("chats/session-*")
    for session in used_sessions(chat, "copilot", state.get("copilot_session")):
        if not SESSION_ID_RE.fullmatch(str(session)):
            continue
        found += (copilot_home() / "session-state").glob(session)
        own.append(copilot_home() / "session-state" / session)
    for session in used_sessions(chat, "antigravity", state.get("antigravity_session")):
        if not SESSION_ID_RE.fullmatch(str(session)):
            continue
        store = gemini / "antigravity-cli"
        kept = [path for kind in ("brain", "conversations", "implicit", "annotations")
                for path in (store / kind).glob(session + "*")]
        found += kept[:1]
        own += kept
    count = len(found)
    for path in own:
        if path.is_dir():
            shutil.rmtree(path, ignore_errors=True)
        else:
            with contextlib.suppress(OSError):
                path.unlink(missing_ok=True)
    return count


def cleanup(dry_run=False):
    """Run the clean-up once; returns (and logs) what it removed and the sizes before and after."""
    settings = cleanup_settings()
    now = time.time()
    before = usage_report()["total_bytes"]
    removed, trimmed, sessions = [], 0, 0
    CURRENT.route = None
    routes = {route["id"]: route for route in load_routes()}
    for chat, root in chat_folders():
        if not chat.is_dir():
            continue
        with BUSY_LOCK:
            if chat.name in BUSY:
                continue
        newest = max([chat.stat().st_mtime] + [p.stat().st_mtime for p in chat.rglob("*") if p.is_file()])
        if now - newest >= settings["max_idle_hours"] * 3600:
            state = load_state(chat)
            # Every store below is looked up under the sign-in home of the chat's own route.
            CURRENT.route = routes.get(root.name) if root != RUNTIME else None
            ids = [(flavour, session) for flavour in (OPENCODE_FLAVOUR, KILO_FLAVOUR)
                   for session in (state.get(flavour.session), (state.get(flavour.checkpoint) or {}).get("session"))]
            removed.append(chat.name)
            if dry_run:
                continue
            for flavour, session in ids:
                sessions += delete_opencode_session(session, root / flavour.name / chat.name)
            # Codex keeps every thread in its own store; a removed chat's threads go with it. A fork
            # that never answered still names the original chat's thread, which stays.
            last = None if state.get("codex_fork_base") else state.get("codex_session")
            for thread in used_sessions(chat, "codex", last):
                sessions += delete_codex_thread(thread)
            for home in both_homes():
                project = home / ".claude" / "projects" / claude_project(chat).name
                if project.is_dir():
                    sessions += len(list(project.glob("*.jsonl")))
                    shutil.rmtree(project, ignore_errors=True)
            sessions += drop_cli_sessions(chat, state)
            drop_freebuff(chat)
            for harness in ("opencode", "kilo", "freebuff"):  # Freebuff's holds a sign-in copy
                for name in (chat.name, chat.name + ".fork"):
                    shutil.rmtree(root / harness / name, ignore_errors=True)
            shutil.rmtree(chat, ignore_errors=True)
            CURRENT.route = None
            continue
        copies = sorted((chat / "requests").glob("*.json")) if (chat / "requests").is_dir() else []
        for old in copies[:-settings["keep_requests_per_chat"]] if settings["keep_requests_per_chat"] else copies:
            trimmed += 1
            if not dry_run:
                old.unlink(missing_ok=True)
    after = before if dry_run else usage_report()["total_bytes"]
    entry = {"at": now, "dry_run": dry_run, "chats_removed": len(removed), "harness_sessions_deleted": sessions,
             "request_copies_trimmed": trimmed, "bytes_before": before, "bytes_after": after}
    if not dry_run:
        with CLEANUP_LOG.open("a") as log:
            log.write(json.dumps(entry) + "\n")
    return entry


def cleanup_scheduler():
    """Check the clean-up schedule once a minute while the client runs; the last run is kept in the log."""
    last = time.time()
    try:
        last = json.loads(CLEANUP_LOG.read_text().splitlines()[-1])["at"]
    except (OSError, ValueError, IndexError, KeyError):
        pass
    while True:
        time.sleep(60)
        settings = cleanup_settings()
        now = time.time()
        if settings["enabled"] and cleanup_due(settings["schedule"], last, now):
            try:
                print(f"cleanup: {json.dumps(cleanup())}")
            except Exception as error:
                print(f"cleanup failed: {error}", file=sys.stderr)
            last = now


def tree_bytes(path):
    """Bytes of the files under path (0 when it does not exist)."""
    if not path.exists():
        return 0
    if path.is_file():
        return path.stat().st_size
    return sum(p.stat().st_size for p in path.rglob("*") if p.is_file() and not p.is_symlink())


def usage_report():
    """What this bridge keeps on this computer: its per-chat folders (saved request copies,
    extracted images, state) and the harnesses' own session stores."""
    chats, requests, images, other, idle = 0, 0, 0, 0, []
    for chat, _ in chat_folders():
        if not chat.is_dir():
            continue
        chats += 1
        newest = chat.stat().st_mtime
        for path in chat.rglob("*"):
            if not path.is_file() or path.is_symlink():
                continue
            size = path.stat().st_size
            newest = max(newest, path.stat().st_mtime)
            if path.parent.name == "requests":
                requests += size
            elif path.name.startswith("image-"):
                images += size
            else:
                other += size
        idle.append((time.time() - newest) / 86400)
    report = {"bridge": str(ROOT), "chats": chats, "request_copies_bytes": requests,
              "image_bytes": images, "other_chat_bytes": other,
              "chats_idle_over_1_day": sum(1 for days in idle if days >= 1),
              "oldest_idle_days": round(max(idle), 1) if idle else 0}
    database = Path.home() / ".local/share/opencode/opencode.db"
    if database.exists():
        report["opencode_database_bytes"] = sum(
            tree_bytes(Path(str(database) + suffix)) for suffix in ("", "-wal", "-shm"))
        try:
            import sqlite3
            db = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
            report["opencode_sessions"] = db.execute("select count(*) from session_v2").fetchone()[0]
            report["opencode_messages"] = db.execute("select count(*) from session_message").fetchone()[0]
        except Exception:
            pass
        report["opencode_work_bytes"] = tree_bytes(OPENCODE_HOME)
    projects = Path.home() / ".claude/projects"
    prefix = str(SESSIONS).replace("/", "-")
    claude = [p for p in projects.iterdir() if p.name.startswith(prefix)] if projects.is_dir() else []
    if claude:
        report["claude_session_folders"] = len(claude)
        report["claude_session_bytes"] = sum(tree_bytes(p) for p in claude)
    report["total_bytes"] = sum(v for k, v in report.items() if k.endswith("_bytes"))
    return report


def cmd_usage(as_json=False):
    """`usage`: what this bridge keeps on this computer (sizes and counts); `--json` for machines."""
    report = usage_report()
    if as_json:
        print(json.dumps(report))
        return
    for key, value in report.items():
        shown = f"{value / 2**20:,.1f} MB" if key.endswith("_bytes") else value
        print(f"{key:28} {shown}")


# Install, status and routes (one client per OS user per computer; see the SETUP GUIDE).
SERVICE_NAME = "webagent-bridge.service"
LAUNCHD_LABEL = "live.webagent.bridge"
WINDOWS_TASK = "WebAgent Bridge"


def cli_of(provider):
    """The provider's CLI path when installed, None when missing."""
    path = {"claude_bridge": shutil.which("claude") or str(Path.home() / ".local" / "bin" / "claude"),
            "opencode_bridge": OPENCODE, "kilo_bridge": KILO, "codex_bridge": CODEX, "antigravity_bridge": AGY,
            "gemini_bridge": GEMINI, "grok_bridge": GROK, "copilot_bridge": COPILOT}.get(provider)
    if provider == "freebuff_bridge":
        return None if freebuff_missing() else FREEBUFF
    return path if Path(path).exists() or shutil.which(Path(path).name) else None


def installed_script():
    return install_dir() / "bin" / "harness-bridge.py"


def service_files():
    if LINUX:
        config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        return config / "systemd" / "user" / SERVICE_NAME
    if sys.platform == "darwin":
        return Path.home() / "Library" / "LaunchAgents" / (LAUNCHD_LABEL + ".plist")
    return None


def run_quiet(command, timeout=30):
    try:
        return subprocess.run(command, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as error:
        return subprocess.CompletedProcess(command, 1, "", str(error))


def service_state():
    if LINUX:
        if not shutil.which("systemctl"):
            return "no systemctl"
        active = run_quiet(["systemctl", "--user", "is-active", SERVICE_NAME]).stdout.strip()
        enabled = run_quiet(["systemctl", "--user", "is-enabled", SERVICE_NAME]).stdout.strip()
        return f"{active or 'unknown'} ({enabled or 'not installed'})"
    if sys.platform == "darwin":
        return "loaded" if run_quiet(["launchctl", "list", LAUNCHD_LABEL]).returncode == 0 else "not loaded"
    if sys.platform.startswith("win"):
        return "registered" if run_quiet(["schtasks", "/Query", "/TN", WINDOWS_TASK]).returncode == 0 else "not registered"
    return "unsupported"


def install_service(script):
    """Register a user service running `auto` at login; idempotent. Returns what was done."""
    python = sys.executable
    if LINUX:
        unit = service_files()
        unit.parent.mkdir(parents=True, exist_ok=True)
        path = os.pathsep.join([str(Path.home() / ".local" / "bin"), str(Path.home() / ".opencode" / "bin"),
                                "/usr/local/bin", "/usr/bin", "/bin", "/snap/bin"])
        unit.write_text(f"""[Unit]
Description=WebAgent harness bridge client
After=network-online.target

[Service]
WorkingDirectory={script.parent.parent}
ExecStart={python} -B {script} auto
Environment=PATH={path}
Environment=PYTHONUNBUFFERED=1
Restart=always
RestartSec=10

[Install]
WantedBy=default.target
""")
        if not shutil.which("systemctl"):
            return f"wrote {unit}; no systemctl here, start `{python} -B {script} auto` yourself"
        run_quiet(["systemctl", "--user", "daemon-reload"])
        done = run_quiet(["systemctl", "--user", "enable", "--now", SERVICE_NAME])
        run_quiet(["systemctl", "--user", "restart", SERVICE_NAME])
        return f"wrote {unit}; systemctl --user enable --now {SERVICE_NAME}: " + \
            ("ok" if done.returncode == 0 else done.stderr.strip()[:200])
    if sys.platform == "darwin":
        plist = service_files()
        plist.parent.mkdir(parents=True, exist_ok=True)
        log = script.parent.parent / "work" / "harness-bridge" / "service.log"
        plist.write_text(f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key><array><string>{python}</string><string>-B</string><string>{script}</string><string>auto</string></array>
  <key>EnvironmentVariables</key><dict><key>PYTHONUNBUFFERED</key><string>1</string>
    <key>PATH</key><string>{Path.home()}/.local/bin:{Path.home()}/.opencode/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
""")
        run_quiet(["launchctl", "unload", str(plist)])
        done = run_quiet(["launchctl", "load", "-w", str(plist)])
        return f"wrote {plist}; launchctl load: " + ("ok" if done.returncode == 0 else done.stderr.strip()[:200])
    if sys.platform.startswith("win"):
        pythonw = Path(python).with_name("pythonw.exe")
        runner = pythonw if pythonw.exists() else Path(python)
        done = run_quiet(["schtasks", "/Create", "/F", "/SC", "ONLOGON", "/RL", "LIMITED", "/TN", WINDOWS_TASK,
                          "/TR", f'"{runner}" -B "{script}" auto'])
        return f"Task Scheduler task {WINDOWS_TASK!r} at logon: " + \
            ("ok" if done.returncode == 0 else (done.stderr or done.stdout).strip()[:200])
    return f"no service support on {sys.platform}; run `{python} -B {script} auto` yourself"


def cmd_install(service=True):
    target_dir = install_dir()
    for folder in (target_dir, target_dir / "bin", target_dir / "work", target_dir / "work" / "harness-bridge"):
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        os.chmod(folder, 0o700)
    target = installed_script()
    source = Path(__file__).resolve()
    if source != target.resolve():
        temp = target.with_name(target.name + ".tmp")
        shutil.copyfile(source, temp)
        os.chmod(temp, 0o700)
        os.replace(temp, target)
    print(f"installed {target}")
    maybe_import_opencode_auth(load_routes())
    command = f"{sys.executable} -B {target} auto"
    print("service: " + (install_service(target) if service else f"skipped; run `{command}` to serve calls"))
    print(f"next: `{sys.executable} {target} status`, `pair`, `add-route`")


# How often an installed service looks for a newer bridge, and rechecks while a call holds back its restart.
UPDATE_EVERY_SECS = 600
UPDATE_RETRY_SECS = 30
# Calls this process is answering; a self-update restarts only at zero.
IN_FLIGHT = [0]
IN_FLIGHT_LOCK = threading.Lock()


def track(change):
    with IN_FLIGHT_LOCK:
        IN_FLIGHT[0] += change


# Install a newer served bridge over the installed copy and restart the service once no call is in flight.
def self_update(served, target, running_sha, restart):
    """Returns "current", "invalid" (not installed), "waiting" (installed, a call holds the restart) or "restarted"."""
    if hashlib.sha256(served).hexdigest() == running_sha:
        return "current"
    try:
        compile(served, str(target), "exec")
    except (SyntaxError, ValueError):
        return "invalid"
    if not target.exists() or target.read_bytes() != served:
        temp = target.with_name(target.name + ".tmp")
        temp.write_bytes(served)
        os.chmod(temp, 0o700)
        os.replace(temp, target)
        print(f"installed the bridge the app serves ({hashlib.sha256(served).hexdigest()[:12]})")
    with IN_FLIGHT_LOCK:
        if IN_FLIGHT[0] > 0:
            return "waiting"
        print("restarting on the updated bridge")
        restart()
    return "restarted"


def served_bridge(pairing):
    url = pairing["url"].rstrip("/") + "/api/v3/harness-bridge/harness-bridge.py"
    request = urllib.request.Request(url, headers={"User-Agent": "harness-bridge/" + VERSION})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read(4 * 1024 * 1024)


def update_scheduler():
    """Keep an installed service on the bridge its WebAgent serves; the service manager restarts the exit."""
    script = Path(__file__).resolve()
    unit = service_files()
    if script != installed_script().resolve() or not (unit and unit.exists()) or not PAIRINGS:
        return
    running = hashlib.sha256(script.read_bytes()).hexdigest()
    wait = UPDATE_EVERY_SECS
    while True:
        time.sleep(wait)
        try:
            outcome = self_update(served_bridge(default_pairing()), script, running, lambda: os._exit(0))
        except (OSError, ValueError) as error:
            print(f"bridge update check failed ({str(error)[:120]})", file=sys.stderr)
            outcome = "failed"
        wait = UPDATE_RETRY_SECS if outcome == "waiting" else UPDATE_EVERY_SECS


def cmd_status():
    target = installed_script()
    digest_of = lambda path: hashlib.sha256(path.read_bytes()).hexdigest()[:12] if path.exists() else None
    bwrap = shutil.which("bwrap") if LINUX else None
    try:
        routes, routes_error = load_routes(), None
    except (ValueError, OSError) as error:
        routes, routes_error = [], str(error)
    print(json.dumps({
        "installed": target.exists(), "install_path": str(target), "running_from": str(Path(__file__).resolve()),
        "state": str(ROOT), "version": VERSION, "file_sha256": digest_of(Path(__file__).resolve()),
        "installed_sha256": digest_of(target), "platform": sys.platform,
        "pairings": [{"url": p["url"], "client_id": p["client_id"], "name": p["name"], "label": p["label"]}
                     for p in PAIRINGS],
        "routes": routes, **({"routes_error": routes_error} if routes_error else {}),
        "service": service_state(),
        "sandbox": {"available": bool(bwrap), "bwrap": bwrap,
                    "note": "bubblewrap (Linux only); `selftest` runs the real probe" if LINUX else
                            "no sandbox on this OS: routes need --no-sandbox-acknowledged"},
    }, indent=1))


def cmd_add_route(rid, provider, pairings, agents, home, acknowledged):
    if not ID_RE.fullmatch(rid or ""):
        sys.exit("route id must match [A-Za-z0-9_-]{1,64}")
    if provider not in HARNESS_NAMES:
        sys.exit(f"unknown provider {provider!r}; one of {', '.join(HARNESS_NAMES)}")
    for agent in agents:
        if not ID_RE.fullmatch(agent):
            sys.exit(f"agent id must match [A-Za-z0-9_-]{{1,64}}: {agent!r}")
    known = {p["client_id"] for p in PAIRINGS}
    for client in pairings:
        if client not in known:
            sys.exit(f"no pairing {client}; `status` lists them")
    if cli_of(provider) is None:
        sys.exit(f"the CLI for {provider} is not installed on this computer; install it first "
                 "(sign in only if its models need an account)")
    routes = load_routes()
    if any(r["id"] == rid for r in routes):
        sys.exit(f"route {rid} exists; `remove-route {rid}` first")
    if acknowledged:
        print(NO_SANDBOX_WARNING, file=sys.stderr)
        sandbox = "off-acknowledged"
    elif provider not in SANDBOXED:
        sys.exit(f"{provider} is not contained by the bridge sandbox, so a sandboxed route for it would answer only "
                 "the link owner's own chats (a Model Catalog model on it would never answer). Re-run with "
                 "--no-sandbox-acknowledged only after telling the user: " + NO_SANDBOX_WARNING)
    elif LINUX and shutil.which("bwrap"):
        sandbox = "on"
    else:
        sys.exit("no sandbox here (" + ("bubblewrap is not installed" if LINUX else f"none on {sys.platform}") +
                 "). Re-run with --no-sandbox-acknowledged only after telling the user: " + NO_SANDBOX_WARNING)
    route = {"id": rid, "provider": provider, "pairings": pairings or "all", "agents": agents, "sandbox": sandbox}
    if home:
        route["home"] = str(Path(home).expanduser().resolve())
    write_private(ROUTES_FILE, validate_routes(routes + [route]))
    print(json.dumps(route))
    print("restart the service (or `auto`) to use it", file=sys.stderr)


def cmd_remove_route(rid):
    kept = [r for r in load_routes() if r["id"] != rid]
    if all(r["id"] != rid for r in saved_routes()):
        sys.exit(f"no route {rid}")
    write_private(ROUTES_FILE, kept)
    print(f"removed route {rid}; restart the service (or `auto`) to apply it")


def options(args, flags, repeated=(), switches=()):
    """Parse --flag VALUE options; exits on anything unknown."""
    found = {name: [] for name in repeated}
    found.update({name: False for name in switches})
    index = 0
    while index < len(args):
        name = args[index]
        if name in switches:
            found[name] = True
            index += 1
        elif (name in flags or name in repeated) and index + 1 < len(args):
            if name in repeated:
                found[name].append(args[index + 1])
            else:
                found[name] = args[index + 1]
            index += 2
        else:
            sys.exit(f"unexpected argument {name!r}\n" + __doc__)
    return found


if __name__ == "__main__":
    args = sys.argv[1:]
    session = None
    if "--session" in args:
        index = args.index("--session")
        session = args[index + 1]
        del args[index:index + 2]
    if args[:1] == ["pair"] and len(args) >= 3:
        found = options(args[3:], ("--name", "--label"))
        cmd_pair(args[1], args[2], found.get("--name", ""), found.get("--label", ""))
    elif args[:1] == ["unpair"] and len(args) == 2:
        cmd_unpair(args[1])
    elif args[:1] == ["install"] and args[1:] in ([], ["--no-service"]):
        cmd_install(service=args[1:] != ["--no-service"])
    elif args == ["status"]:
        cmd_status()
    elif args == ["import-auth"]:
        cmd_import_auth()
    elif args[:1] == ["add-route"] and len(args) >= 2:
        found = options(args[2:], ("--provider", "--home"), ("--pairing", "--agent"), ("--no-sandbox-acknowledged",))
        cmd_add_route(args[1], found.get("--provider"), found["--pairing"], found["--agent"], found.get("--home"),
                      found["--no-sandbox-acknowledged"])
    elif args[:1] == ["remove-route"] and len(args) == 2:
        cmd_remove_route(args[1])
    elif args == ["routes"]:
        print(json.dumps(load_routes(), indent=1))
    elif args[:1] == ["next"]:
        cmd_next(session)
    elif args[:1] == ["reply"] and len(args) == 3:
        cmd_reply(args[1], args[2])
    elif args[:1] == ["auto"] and args[1:] in ([], ["--personal-own-tools"]):
        PERSONAL = args[1:] == ["--personal-own-tools"]
        cmd_auto(session)
    elif args[:1] == ["mcp"] and len(args) == 2:
        mcp_stub(args[1])
    elif args[:1] == ["stats"] and len(args) <= 2:
        cmd_stats(float(args[1]) if len(args) == 2 else 24)
    elif args[:1] == ["cleanup"] and len(args) <= 2:
        print(json.dumps(cleanup(dry_run="--dry-run" in args)))
    elif args[:1] == ["usage"] and len(args) <= 2:
        cmd_usage("--json" in args)
    elif args[:1] == ["selftest"]:
        selftest()
    else:
        sys.exit(__doc__)
