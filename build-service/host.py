import difflib
"""Fixed development-only build broker. No model-controlled commands or paths.

Install a protected copy, not this writable source, as the host service. Root
creates its listener then drops to ar with the Docker group. A root-owned
snapshot helper supplies only the allowlisted context and two gate JSON files.
"""
import argparse
import asyncio
import concurrent.futures
import contextlib
import hashlib
import fcntl
import functools
import http.client
import io
import importlib.util
import inspect
import traceback
import json
import os
from pathlib import Path
import re
import signal
import shutil
import tempfile
import tomllib
import socket
import stat
import struct
import subprocess
import tarfile
import threading
import copy
import time
import uuid
import sqlite3
import base64
from urllib.parse import quote


import sys
_module_root = Path(os.environ.get("WEBAGENT_BUILD_MODULE_ROOT", str(Path(__file__).resolve().parent)))
_config_spec = importlib.util.spec_from_file_location("webagent_build_config", _module_root / "config.py")
_config_module = importlib.util.module_from_spec(_config_spec)
_config_spec.loader.exec_module(_config_module)
CONFIG = _config_module.load()
_scheduler_spec=importlib.util.spec_from_file_location("build_scheduler",_module_root/"scheduler.py")
scheduler_module=importlib.util.module_from_spec(_scheduler_spec);_scheduler_spec.loader.exec_module(scheduler_module)
scheduler_module.LOCAL_OPERATOR=CONFIG.get("scheduler",{}).get("local_operator",scheduler_module.LOCAL_OPERATOR)
# Per-key identities named through operator_shell.py act with the same operator authority.
scheduler_module.LOCAL_OPERATORS|=set(CONFIG.get("scheduler",{}).get("operators",[]))
resource_module=scheduler_module.sibling("resources")
executor_module=scheduler_module.sibling("executor")
engine_components=scheduler_module.sibling("engine_components")
monitoring_component=scheduler_module.sibling("monitoring_component")
ui_policy_module=scheduler_module.sibling("ui_policy")
ui_publication_module=scheduler_module.sibling("ui_publication")
packaging_cache_module=scheduler_module.sibling("packaging_cache")
image_reuse_module=scheduler_module.sibling("image_reuse")
# Loaded on first use: the install that adds audit.py copies it a release later, so the broker starts without it.
_audit_module = None


def audit_sibling():
    """Load the build-audit module on first use, so the broker starts before audit.py is installed."""
    global _audit_module
    if _audit_module is None:
        _audit_module = scheduler_module.sibling("audit")
    return _audit_module


class LockedAudit:
    """Run every audit store call under one lock, because the store shares one SQLite connection between threads.

    The pre-deploy audit gate polls the store from a job thread while request threads use it too; two threads
    on one connection can raise SQLite misuse errors and read wrong or missing rows."""

    def __init__(self, store, lock):
        self._store = store
        self._lock = lock

    def __getattr__(self, name):
        value = getattr(self._store, name)
        if not callable(value):
            return value

        def locked(*args, **kwargs):
            with self._lock:
                return value(*args, **kwargs)
        return locked


class WorkTable(dict):
    """The broker's task table, which also finds a taken-over task from the chat that took it over.

    A task keeps the key its creating chat built (its draft folder and ownership record use it). take_over
    records the taking chat as the task's user_id and workspace, and that chat's lookups rebuild
    sha256(user_id, workspace, label), so the rebuilt key is kept as an alias of the task's real key.
    Aliases are derived from the saved tasks, so a restarted broker rebuilds them."""

    def __init__(self, items=()):
        super().__init__(items)
        self.aliases = {}
        for item in list(self.values()):
            self.alias(item)

    def alias(self, item):
        """Point the key the task's recorded chat would rebuild at the task's real key."""
        if not isinstance(item, dict) or not isinstance(item.get("key"), str) or not isinstance(item.get("task_id"), str) \
                or item.get("user_id") is None or item.get("workspace") is None:
            return
        for stale in [name for name, key in self.aliases.items() if key == item["key"]]:
            del self.aliases[stale]
        rebuilt = hashlib.sha256(canonical([item["user_id"], item["workspace"], item["task_id"]])).hexdigest()
        if rebuilt != item["key"] and not dict.__contains__(self, rebuilt):
            self.aliases[rebuilt] = item["key"]

    def _real(self, key):
        return key if dict.__contains__(self, key) else self.aliases.get(key, key)

    def get(self, key, default=None):
        return dict.get(self, self._real(key), default)

    def __getitem__(self, key):
        return dict.__getitem__(self, self._real(key))

    def __contains__(self, key):
        return dict.__contains__(self, self._real(key))


SOURCE = Path(CONFIG["checkout_root"])

STATE = Path(CONFIG["state_root"])
UI_TEST_EVIDENCE_KEEP = 4096
# Loaded into each node --test child of the UI fixture container (NODE_OPTIONS --require): it lists the
# /candidate paths the fixture read, so a pass is reused while every one of them is byte-identical.
UI_TRACER = r"""'use strict';
// Records the /candidate paths one node --test child touches, so the broker can reuse a passing
// UI fixture while every file it read is unchanged. Only test children record; the runner does not.
const ROOT = '/candidate/';
const file = process.argv[1] || '';
if (process.env.NODE_TEST_CONTEXT && file.startsWith(ROOT)) {
  const fs = require('fs'), path = require('path'), url = require('url');
  const childProcess = require('child_process'), workers = require('worker_threads'), builtins = require('module');
  const write = fs.writeFileSync, mkdir = fs.mkdirSync;
  const touched = new Set(), listed = new Set();
  let unsafe = '';
  const resolve = value => {
    try {
      if (value instanceof URL) value = url.fileURLToPath(value);
      else if (Buffer.isBuffer(value)) value = value.toString();
      return typeof value === 'string' ? path.resolve(value) : null;
    } catch { return null; }
  };
  const note = (value, into) => { const full = resolve(value); if (full && full.startsWith(ROOT)) into.add(full); };
  const wrap = (owner, name, into) => {
    const original = owner[name];
    if (typeof original !== 'function') return;
    const wrapped = function (target, ...rest) { note(target, into); return original.call(this, target, ...rest); };
    for (const [key, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(original))) {
      if (key !== 'prototype') Object.defineProperty(wrapped, key, descriptor);
    }
    for (const symbol of Object.getOwnPropertySymbols(original)) {
      Object.defineProperty(wrapped, symbol, Object.getOwnPropertyDescriptor(original, symbol));
    }
    owner[name] = wrapped;
  };
  for (const name of ['readFile', 'readFileSync', 'createReadStream', 'open', 'openSync', 'stat', 'statSync', 'lstat',
    'lstatSync', 'access', 'accessSync', 'exists', 'existsSync', 'realpath', 'realpathSync']) wrap(fs, name, touched);
  for (const name of ['readdir', 'readdirSync', 'opendir', 'opendirSync']) wrap(fs, name, listed);
  for (const name of ['readFile', 'open', 'stat', 'lstat', 'access', 'realpath']) wrap(fs.promises, name, touched);
  for (const name of ['readdir', 'opendir']) wrap(fs.promises, name, listed);
  // A subprocess or worker could read files unseen; only the pinned browser is expected.
  for (const name of ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync', 'fork']) {
    const original = childProcess[name];
    childProcess[name] = function (command, ...rest) {
      if (typeof command !== 'string' || !/^\/(opt\/ui-tests|ms-playwright)\//.test(command)) unsafe = 'subprocess';
      return original.call(this, command, ...rest);
    };
  }
  const Worker = workers.Worker;
  workers.Worker = class extends Worker { constructor(...args) { unsafe = 'worker'; super(...args); } };
  builtins.syncBuiltinESMExports();
  process.on('exit', () => {
    try {
      mkdir('/tmp/ui-trace', {recursive: true});
      write('/tmp/ui-trace/' + process.pid + '.json', JSON.stringify({test: file, touched: [...touched].sort(), listed: [...listed].sort(), unsafe}));
    } catch { /* No trace means no traced reuse. */ }
  });
}
"""
UI_TRACE_LIMIT = 4 * 1024 * 1024
READ_UI_TRACES = ("const fs=require('fs');const out=[];try{for(const f of fs.readdirSync('/tmp/ui-trace'))"
                  "out.push(JSON.parse(fs.readFileSync('/tmp/ui-trace/'+f,'utf8')))}catch{}process.stdout.write(JSON.stringify(out))")
SEO_BLOCK_MAX = 16 * 1024
ADMIN_WORKSPACE = "00000000-0000-0000-0000-000000000000"
STABLE_FEATURE = "stable-abilities"  # root Cargo feature that links ability crates into the binary  # server-rendered head block allowed in the /app shell  # passed frontend fixture records reused across releases
SOCKET = Path(CONFIG["runtime_root"])/"build.sock"
CONTEXT = (
    "v3/Dockerfile", "v3/Cargo.toml", "v3/Cargo.lock", "v3/build.rs", "v3/.gitignore",
    "v3/src", "v3/crates", "v3/services/system-monitoring", "v3/ui", "v3/web", "v3/tools", "v3/plugins/engine", "v3/abilities", "v3/plugins/gates",
    "v3/sandbox.py", "v3/live-files.json", "v3/rustfmt.toml", "v3/tests",
    "v3/README.md", "v3/docs", "v3/deploy.sh", "v3/config", "v3/build-service")
UI_SOURCE_PREFIX = "v3/ui/"
# The new UI, built beside ui/ and served at /web/; it releases, tests and rolls back like ui/.
WEB_SOURCE_PREFIX = "v3/web/"
UI_SOURCE_PREFIXES = (UI_SOURCE_PREFIX, WEB_SOURCE_PREFIX)
# Downloadable tools the app serves from a route (the harness bridge client); they release on
# the no-compile lane like web/, but are not UI: no fixture tests and not served as /web files.
TOOLS_SOURCE_PREFIX = "v3/tools/"
# Folders only a signed-in administrator is served (compared lower-cased).
ADMINISTRATOR_UI_PREFIXES = (UI_SOURCE_PREFIX + "main-panel/administrator/", WEB_SOURCE_PREFIX + "admin/")
def checked_git_modes(patch):
    """Render receipt POSIX modes as Git owner-execute modes for checked source patches."""
    def mode(line,prefix):
        value=line.removeprefix(prefix).strip()
        if not re.fullmatch(r"100[0-7]{3}",value):raise ValueError("Unsupported rollback file mode")
        return "100755"if int(value,8)&0o100 else"100644"
    lines=patch.splitlines(keepends=True);out=[];i=0
    while i<len(lines):
        line=lines[i]
        if line.startswith("old mode "):
            if i+1>=len(lines)or not lines[i+1].startswith("new mode "):raise ValueError("Paired rollback modes required")
            before=mode(line,"old mode ");after=mode(lines[i+1],"new mode ")
            if before!=after:out.extend(["old mode "+before+"\n","new mode "+after+"\n"])
            i+=2;continue
        if line.startswith("new mode "):raise ValueError("Unpaired rollback mode")
        if line.startswith("new file mode "):line="new file mode "+mode(line,"new file mode ")+"\n"
        elif line.startswith("deleted file mode "):line="deleted file mode "+mode(line,"deleted file mode ")+"\n"
        out.append(line);i+=1
    return "".join(out)

ABILITY_ROOTS=("v3/abilities/",)
OPTIONAL_CONTEXT={"v3/abilities","v3/web","v3/tools"}
def ability_rest(path):
    """The ability root a path is under and the path below it, or (None, None)."""
    root=next((r for r in ABILITY_ROOTS if path.startswith(r)),None)
    return (root,path[len(root):]) if root else (None,None)
def ability_tree(root):
    """The abilities folder of a release or checkout root that holds a v3/ tree."""
    return next((root/r for r in ABILITY_ROOTS if (root/r).is_dir()),root/ABILITY_ROOTS[0])
def ability_asset_path(path):
    if not path.startswith(ABILITY_ROOTS):return False
    # Rust adapters and legacy Python helpers still have core/image consumers.
    return path.endswith((".json",".md"))
def engine_component_source_path(path):
    """Recognize every registered implementation/contract family at each publication fence."""
    return path.startswith(("v3/plugins/engine/",
        "v3/crates/context-service/","v3/crates/context-assembly/","v3/crates/context-contracts/",
        "v3/crates/background-service/","v3/crates/background-dispatch/","v3/crates/background-contracts/",
        "v3/crates/boot-service/","v3/crates/boot-supervisor/","v3/crates/boot-contracts/",
        "v3/crates/assets-service/","v3/crates/context-assets/","v3/crates/assets-contracts/",
        "v3/crates/capability-service/","v3/crates/capability-context/","v3/crates/capability-contracts/",
        "v3/crates/provider-service/","v3/crates/provider-projection/","v3/crates/provider-contracts/",
        "v3/crates/engine-service/",
        "v3/crates/module-toy/","v3/crates/module-service/","v3/crates/module-interface/",
        "v3/crates/usage-reports/","v3/crates/usage-service/",
        "v3/crates/model-discovery/","v3/crates/models-service/"))

def generic_package_path(path,blob,entries=None):
    """Classify registered engine and isolated ability inputs; authority and actual core dependencies still fence publication."""
    if monitoring_component.package_path(path):return True
    if entries is None:entries=release.entries(blob,context_digest)
    if engine_components.package_path(path,entries):return True
    base,rest=ability_rest(path)
    if base is None:return False
    parts=rest.split("/")
    if len(parts)<3:return False
    prefix=base+"/".join(parts[:2])+"/"
    raw=entries.get(prefix+"plugin.json")
    if raw is None:return False
    manifest=json.loads(raw[1])
    if manifest.get("dispatch")!="isolated":return False
    return "/".join(parts[2:]) in manifest.get("build",{}).get("inputs",[])+manifest.get("build",{}).get("assets",[])+["plugin.json"]
def native_package_migration(path,baseline):
    base,rest=ability_rest(path)
    if base is None:return False
    parts=rest.split("/")
    if len(parts)<3:return False
    prefix=base+"/".join(parts[:2])+"/"
    entries=release.entries(baseline,context_digest)
    raw=entries.get(prefix+parts[1]+".json")
    if raw is None:return False
    installed=entries.get(prefix+"plugin.json")
    if installed is not None:
        installed_manifest=json.loads(installed[1])
        if installed_manifest.get("dispatch")=="isolated":
            return False
    declaration=json.loads(raw[1])
    return declaration.get("readiness")in("ready","partial")or declaration.get("kind")in("virtual_core","service")or bool(declaration.get("required_module"))
HOT_OPERATIONS={"ui_deploy","plugin_deploy"}
# Limit no-compile publication to UI assets and ability metadata paths.
def hot_source_path(path):return path.startswith(UI_SOURCE_PREFIXES)or path.startswith(TOOLS_SOURCE_PREFIX)or ability_asset_path(path) or (path.startswith("v3/config/") and path.endswith(".json")) or path=="v3/src/engine/tools/administrator-schemas.json" or path=="v3/tests/test_codebase_plugin.py"

ASSET_ROOT = STATE / "ui-assets"
TARGETS = (CONFIG["api_container"], CONFIG["loop_container"])
# webagent-work: the tool worker's own group, shared with the app only for workspaces and the
# worker's sockets (stream D1, DATA-5). The API's launcher grants it to the API itself.
WORK_GID = 1105
# Who changed each checkout path outside a release commit (stream D2, BUILD-5): File Manager edits
# through the broker, live-file saves, release promotions and operator adoptions append one line each.
# A preflight lists changed tracked paths without a newer entry (scheduler.authorship_gate:
# "report" lists them, "enforce" refuses the release). Lines older than 30 days are dropped once
# the file passes 1 MiB.
AUTHORSHIP = Path(CONFIG["state_root"]) / "coordination" / "authorship.jsonl"
AUTHORSHIP_LOCK = threading.Lock()
AUTHORSHIP_MAX_BYTES = 1024 * 1024
AUTHORSHIP_RETENTION_SECONDS = 30 * 24 * 3600


def journal_authorship(kind, changes, author, **extra):
    """Append one entry per (checkout-relative path, sha256 or None, whole tree) change."""
    if not changes:
        return
    now = time.time()
    lines = "".join(json.dumps({"at": now, "kind": kind, "path": path, "sha256": digest,
                                **({"tree": True} if tree else {}), "author": author, **extra},
                               sort_keys=True, separators=(",", ":")) + "\n"
                    for path, digest, tree in changes)
    with AUTHORSHIP_LOCK:
        AUTHORSHIP.parent.mkdir(parents=True, exist_ok=True)
        with AUTHORSHIP.open("a", encoding="utf-8") as stream:
            stream.write(lines)
            stream.flush()
            os.fsync(stream.fileno())
        if AUTHORSHIP.stat().st_size > AUTHORSHIP_MAX_BYTES:
            kept = [line for line in AUTHORSHIP.read_text(encoding="utf-8").splitlines(True)
                    if _authorship_entry(line).get("at", 0) >= now - AUTHORSHIP_RETENTION_SECONDS]
            atomic_text = AUTHORSHIP.with_name(AUTHORSHIP.name + ".tmp")
            atomic_text.write_text("".join(kept), encoding="utf-8")
            os.replace(atomic_text, AUTHORSHIP)


def _authorship_entry(line):
    try:
        value = json.loads(line)
    except ValueError:
        return {}
    return value if isinstance(value, dict) and isinstance(value.get("path"), str) else {}


# File Manager Git on the checkout (stream D3, BUILD-10): the app's own Git page code
# (`webagent-v3 --checkout-git`) runs in a one-shot container from the API's image as the operator
# account, so nothing in the app's containers needs write access to `.git`.
CHECKOUT_GIT_ACTIONS = ("git_status", "git_graph", "git_commit_detail", "git_branches", "git_tree_status",
                        "git_line_stats", "git_ignore", "git_tool", "git_commit", "git_settings")
CHECKOUT_GIT_READS = ("git_status", "git_graph", "git_commit_detail", "git_branches", "git_tree_status",
                      "git_line_stats")
CHECKOUT_GIT_SECONDS = 300


def _strings(value):
    """Every text value inside `value` (secrets to keep out of error messages)."""
    if isinstance(value, str):
        return [value] if len(value) >= 6 else []
    if isinstance(value, dict):
        return [text for item in value.values() for text in _strings(item)]
    if isinstance(value, list):
        return [text for item in value for text in _strings(item)]
    return []


def authorship_latest():
    """The newest entry time for each journaled path, and the tree entries (path prefixes)."""
    files, trees = {}, {}
    with AUTHORSHIP_LOCK:
        try:
            text = AUTHORSHIP.read_text(encoding="utf-8")
        except FileNotFoundError:
            text = ""
    for line in text.splitlines():
        entry = _authorship_entry(line)
        if not entry or not isinstance(entry.get("at"), (int, float)):
            continue
        target = trees if entry.get("tree") else files
        target[entry["path"]] = max(target.get(entry["path"], 0), entry["at"])
    return files, trees
# The browser container runs the API image as another service (`--browser-host`). It is
# created once by `deploy.py start-browser` and only follows the API image; it is never a
# release role, so a failure to follow never rolls back the API or loop.
BROWSER = CONFIG["api_container"] + "-browser"
# Stream D4: the tool worker's own container, a follower like the browser container: created on the
# API's image after a healthy release when the API runs the external-worker layout, stopped when it
# does not, never a release role. Its socket folder is `runtime/worker-c` (mounted at /runtime/worker
# inside it), so a rollback to a release whose API starts its own worker on `runtime/worker` never
# puts two workers on one socket.
WORKER = CONFIG["api_container"] + "-worker"
WORKER_NETWORK = "webagent-worker"
WORKER_FIREWALL = Path("/etc/webagent") / CONFIG["instance"] / "worker" / "worker-firewall.sh"
WORKER_SOCKET = "/runtime/worker-c/tools.sock"
# Stream D5: with the external-worker layout the API and the loop mount only the socket folders of
# `runtime/` they use (docs/capacity.md, "Sockets"), each socket-only folder read-only (a socket
# still connects through a read-only mount). Every other folder (the broker's own files beside
# build.sock are private to it anyway, the old in-API worker, browser, promote, worker-legacy) is
# not in either container. `control` (wake sockets, dispatch lock, shutoff marker, access-policy
# lock) and `ability-live` (each process's ability overlay cache) are written by both.
SOCKET_FOLDERS = {
    "api": (("build", True), ("host", True), ("files", True), ("board", True), ("local-models", True),
            ("worker-c", True), ("control", False), ("ability-live", False)),
    "loop": (("build", True), ("host", True), ("board", True), ("local-models", True),
             ("worker-c", True), ("control", False), ("ability-live", False)),
}
# The capabilities the API's launcher (`webagent-v3 --launch`, container root) needs to prepare
# folders and start its own worker; only the in-API worker layout runs the launcher.
LAUNCHER_CAPS = ["CAP_CHOWN", "CAP_FOWNER", "CAP_KILL", "CAP_SETGID", "CAP_SETUID"]
APP_BINARY = "/usr/local/bin/webagent-v3"
# On SIGTERM the loop drains runs for up to its own `drain_timeout_seconds`
# (loop-runtime.json, default 180) before shutting down; this is the backstop.
LOOP_DRAIN_STOP_SECONDS = 240
# The app names a planned restart's deploy job and session in cut-off tool results.
# The app's /runtime folder: the parent of the broker's runtime_root, beside the checkout.
RESTART_CAUSE = Path(CONFIG["runtime_root"]).parent / "control" / "restart-cause.json"
# Replacement phases before any new consumer has passed its health check.
ADOPTABLE_PHASES = ("promoting_checkout", "checking_api", "checking_loop")
# Automatic uncertain-check records kept on one job receipt (oldest dropped first).
UNCERTAIN_RECORDS = 20
# Identical failed automatic acts on one job before acting pauses until its decision or evidence changes.
UNCERTAIN_ACT_ATTEMPTS = 3
# At most one owner note per job for a changed decision in this many seconds (an act's outcome is always noted).
UNCERTAIN_NOTE_SECONDS = 600
AUTO_RESTORE_PHASES = {"stopping_loop", "stopping_api", "switching_ui", "promoting_settings", "renaming_api", "activating_api", "starting_api",
                       "renaming_loop", "activating_loop", "starting_loop", "checking_api"}
LOCAL_WORKSPACE = "71440aad-a6ba-4ba8-adc8-1fcf66250be6"
MAX_LOG = 1024 * 1024
PUBLIC_LOG = 16 * 1024
# A compact job view leads with its summary: the long lists (required tests, artifacts,
# phase timings) sit behind `detail` pages so a status result fits a model's budget.
LOG_EXCERPT = 4000
DETAIL_SECTIONS = ("tests", "artifacts", "preparation", "phases", "log", "record")
# An in-app build_work status keeps each field under this many JSON bytes: bigger ones (link
# proofs, test results, live observation) are listed by size and paged with detail=record.
AGENT_FIELD_BYTES = 1500
# The whole in-app job view stays under this, below the 8192-byte tool result budget with the
# broker_context wrapper: many mid-sized fields can add up past it (issue 320).
AGENT_VIEW_BYTES = 6500
AGENT_KEEP = ("summary", "status", "phase", "job_id", "task_id", "operation", "failing_tests", "failure_line",
              "failure_kind", "next_step", "next", "paused_decision", "queue", "queue_held_by", "progress_note")
DETAIL_PAGE = 25
DETAIL_PAGE_BYTES = 4096
# A build_work status detail=log call with focus also hands the engine's Scout step this much of
# the log's end (the engine removes it before any model sees the result).
SCOUT_LOG_BYTES = 1024 * 1024  # the engine reads at most 2 MiB of reply
COMPACT_PHASES = 24
# _view scrubs each job's full stored log; projecting all receipts made every poll take ~14 s.
DASHBOARD_JOBS = 50
# Busy pages poll the dashboard and progress reads every few seconds; these run under the broker
# lock, so repeat reads within this window reuse the last result instead of recomputing it.
READ_CACHE_SECONDS = 4
# Report folder the host supply-chain scanner (supply_chain_scan.py, run by its timer as the
# checkout owner) writes beside the checkout; read only through supply_chain_scan.read_summary.
SUPPLY_CHAIN_ROOT = SOURCE.parent / "supply-chain"


def supply_chain_summary():
    """The administrator projection of the newest scan summary (bounded, strict, no links)."""
    spec = importlib.util.spec_from_file_location("v3_supply_chain_scan", _module_root / "supply_chain_scan.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.read_summary(SUPPLY_CHAIN_ROOT, CONFIG["source_uid"])
# Summary the nightly opt-in test run (buildctl nightly-tests, run by its timer as the checkout
# owner) writes beside the checkout; read only through opt_in_tests_summary.
OPT_IN_TESTS_ROOT = SOURCE.parent / "opt-in-tests"
OPT_IN_TESTS_LIMIT = 64 * 1024


def opt_in_tests_view(raw):
    """Strict projection of the nightly summary: fixed fields, bounded values, no free text."""
    value = json.loads(raw)
    states = {"passed", "failed", "skipped"}
    if not isinstance(value, dict) or set(value) != {"status", "checked_at", "groups"} or value["status"] not in states:
        raise ValueError("summary shape")
    if type(value["checked_at"]) not in (int, float) or not 0 < value["checked_at"] < 2**33:
        raise ValueError("summary time")
    groups = value["groups"]
    if not isinstance(groups, list) or len(groups) > 16:
        raise ValueError("summary groups")
    view = []
    for group in groups:
        if not isinstance(group, dict) or set(group) != {"group", "status", "job_id", "inputs_sha256", "tests", "failed_tests"}:
            raise ValueError("group shape")
        if not isinstance(group["group"], str) or not re.fullmatch(r"[a-z0-9_]{1,40}", group["group"]):
            raise ValueError("group name")
        if group["status"] not in states | {"error"}:
            raise ValueError("group status")
        if group["job_id"] is not None and (not isinstance(group["job_id"], str) or not re.fullmatch(r"[0-9a-f-]{36}", group["job_id"])):
            raise ValueError("group job")
        if group["inputs_sha256"] is not None and (not isinstance(group["inputs_sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", group["inputs_sha256"])):
            raise ValueError("group inputs")
        if type(group["tests"]) is not int or not 0 <= group["tests"] <= 10000:
            raise ValueError("group tests")
        failed = group["failed_tests"]
        if not isinstance(failed, list) or len(failed) > 50 or any(not isinstance(n, str) or not re.fullmatch(r"[A-Za-z0-9_:]{1,160}", n) for n in failed):
            raise ValueError("group failures")
        view.append(dict(group, failed_tests=list(failed)))
    return {"status": value["status"], "checked_at": value["checked_at"], "groups": view}


def opt_in_tests_summary(root=None, owner_uid=None):
    """The administrator projection of the newest nightly opt-in test summary (no links, bounded)."""
    root = OPT_IN_TESTS_ROOT if root is None else root
    owner_uid = CONFIG["source_uid"] if owner_uid is None else owner_uid
    directory = fd = None
    try:
        directory = os.open(str(root), os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
        fd = os.open("latest.json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=directory)
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != owner_uid or info.st_nlink != 1:
            return {"available": False, "reason": "refused"}
        if info.st_size > OPT_IN_TESTS_LIMIT:
            return {"available": False, "reason": "too_large"}
        raw = os.read(fd, OPT_IN_TESTS_LIMIT + 1)
    except FileNotFoundError:
        return {"available": False, "reason": "missing"}
    except OSError:
        return {"available": False, "reason": "refused"}
    finally:
        if fd is not None:
            os.close(fd)
        if directory is not None:
            os.close(directory)
    try:
        return {"available": True, **opt_in_tests_view(raw)}
    except (ValueError, UnicodeDecodeError):
        return {"available": False, "reason": "malformed"}
# When each broker request arrived, so a caller's short authorization lease is judged at arrival,
# not after it waited for the broker lock.
_ARRIVAL = threading.local()
MAX_CONTEXT = 128 * 1024 * 1024
MIN_DEPLOY_FREE = 8 * 1024 * 1024 * 1024
MIN_SEQUENCE_FREE = 5 * 1024 * 1024 * 1024

# Path of a sibling broker module; a broker run from a file descriptor reads it from the module root.
def _broker_module_file(name):
    return _module_root / name if str(__file__).startswith("/proc/self/fd/") else Path(__file__).with_name(name)


_release_file = (_module_root / "release.py"
                 if str(__file__).startswith("/proc/self/fd/") else Path(__file__).with_name("release.py"))
_release_spec = importlib.util.spec_from_file_location(
    "v3_build_release", _release_file)
release = importlib.util.module_from_spec(_release_spec)
_release_spec.loader.exec_module(release)
_docs_index_file = (_module_root / "docs_index.py"
                    if str(__file__).startswith("/proc/self/fd/") else Path(__file__).with_name("docs_index.py"))
_docs_index_spec = importlib.util.spec_from_file_location("v3_build_docs_index", _docs_index_file)
docs_index = importlib.util.module_from_spec(_docs_index_spec)
_docs_index_spec.loader.exec_module(docs_index)
TASK_CONTEXT = CONTEXT + release.INSPECTION_CONTEXT
# Source file types the task draft `file_search` reads. A file outside this set must be
# read with file_read: silently returning no matches for it would read as "not found".
TASK_SEARCH_SUFFIXES = frozenset({
    ".rs", ".py", ".json", ".md", ".html", ".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx",
    ".css", ".scss", ".toml", ".sh", ".yml", ".yaml", ".sql"})

_performance_file = (_module_root / "performance.py"
                     if str(__file__).startswith("/proc/self/fd/") else Path(__file__).with_name("performance.py"))
_performance_spec = importlib.util.spec_from_file_location("v3_build_performance", _performance_file)
performance = importlib.util.module_from_spec(_performance_spec)
_performance_spec.loader.exec_module(performance)

_production_file = (_module_root / "production.py"
                    if str(__file__).startswith("/proc/self/fd/") else Path(__file__).with_name("production.py"))
_production_spec = importlib.util.spec_from_file_location("v3_build_production", _production_file)
production = importlib.util.module_from_spec(_production_spec)
_production_spec.loader.exec_module(production)

MAX_TASK_CONTEXT = 512 * 1024 * 1024


def agent_job_view(view):
    """An in-app agent's job status: the summary and short fields, with each oversized field
    replaced by its size so the result fits a tool budget; detail=record pages the rest."""
    out, omitted = {}, {}
    for key, value in view.items():
        size = len(json.dumps(value, ensure_ascii=False, default=str))
        if key in AGENT_KEEP or size <= AGENT_FIELD_BYTES:
            out[key] = value
        elif key == "reason":
            # Failing tests and the error line lead the reason; its tail is in the log.
            out[key] = str(value)[:AGENT_FIELD_BYTES]
            omitted[key] = size
        elif key == "log":
            out[key] = str(value)[-AGENT_FIELD_BYTES:]
            omitted[key] = size
        else:
            omitted[key] = size
    def size(value):
        return len(json.dumps(value, ensure_ascii=False, default=str))
    # Over the total, set aside the largest other fields first; the reason and log heads go last.
    # 250 bytes and 12 per field cover the omitted_fields note added below.
    for key in sorted((k for k in out if k not in AGENT_KEEP), key=lambda k: (k in ("reason", "log"), -size(out[k]))):
        if size(out) + 250 + sum(len(k) + 12 for k in omitted) <= AGENT_VIEW_BYTES:
            break
        omitted[key] = size(view[key])
        del out[key]
    if omitted:
        out["omitted_fields"] = {"bytes": omitted, "read": "build_work status job_id=<id> detail=record offset=N pages "
                                 "the whole record as JSON; detail=log pages the log."}
    return out


def canonical(value):
    """Serialize stable structured receipts without formatting-dependent differences."""
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


# Labels a job's docker run/create with its job id, so a restarted broker can find and remove that job's containers.
def label_job_container(argv, job):
    if not job or not job.get("job_id") or len(argv) < 3 or argv[:2] not in (["docker", "run"], ["docker", "create"]):
        return argv
    return argv[:2] + ["--label", "webagent.job=" + job["job_id"]] + argv[2:]

def scrub(text, secrets=()):
    for value in sorted(set(secrets), key=len, reverse=True):
        if len(value) >= 4:
            text = text.replace(value, "[redacted]")
    text = re.sub(r"(?i)(authorization\s*[:=]\s*|bearer\s+|cookie\s*[:=]\s*)[^\r\n]+", r"\1[redacted]", text)
    text = re.sub(r"(?i)((?:password|secret|token|api[_-]?key)\s*[=:]\s*)[^\s,;]+", r"\1[redacted]", text)
    return text[-MAX_LOG:]


# Container environment values become redaction secrets only when the variable's name looks
# secret, or is listed in scheduler.secret_env_names; plain values such as V3_PROCESS_ROLE=loop
# would otherwise hide every "loop" in build output.
SECRET_ENV_NAME = re.compile(r"(?i)key|token|password|passwd|secret|credential|cookie|auth|private")


def secret_env_values(env):
    extra = set(CONFIG.get("scheduler", {}).get("secret_env_names", []))
    return [value for name, separator, value in (item.partition("=") for item in env)
            if separator and (SECRET_ENV_NAME.search(name) or name in extra)]


REJECTION_KINDS=(
    ("denied","denied"),("permission","denied"),("forbidden","denied"),("not allowed","denied"),
    ("not found","not_found"),("does not exist","not_found"),("no such","not_found"),
    ("exceeds","too_large"),("too large","too_large"),("too long","too_large"),
    ("stale","stale"),("changed since","stale"),("drift","stale"),
    ("timed out","timeout"),("timeout","timeout"),
    ("busy","busy"),("locked","busy"),
    ("required","missing_argument"),("missing","missing_argument"),
    ("unsupported","unsupported"),("unknown","unsupported"),
    ("must be","invalid_arguments"),("must ","invalid_arguments"),
    ("invalid","invalid_arguments"),("malformed","invalid_arguments"),
)


# A session's live app lease keeps its owned tasks from lapsing for at most this long after
# the task's last recorded action (a user away for hours still frees the claims for takeover).
SESSION_TASK_KEEP_ALIVE_SECONDS = 7200
# How long a check queued by a local caller stays valid while it waits: no app session
# renews its lease. Its run window (timeout + 120 s; 900 + 120 s for ui_test) starts when it starts.
QUEUED_CHECK_SECONDS = 4 * 3600


def rejection_kind(error, text):
    """A stable cause class for a refused request, so the review log can group it.

    A raise site that knows better may set `error_kind` on the exception; otherwise the
    message is classified. This keeps every written and future rejection labelled at one
    boundary instead of editing each raise site."""
    explicit = getattr(error, "error_kind", None)
    if isinstance(explicit, str) and explicit:
        return explicit
    lowered = str(text).lower()
    for marker, kind in REJECTION_KINDS:
        if marker in lowered:
            return kind
    return "broker_rejected"




def session_name(trusted):
    """The chat title the runtime attached for the caller, bounded to one plain line."""
    name=trusted.get("session_name")
    if not isinstance(name,str):return None
    name=" ".join(name.split())[:80]
    return name or None

def task_session(item):
    """A task's owning session name: the latest chat title, else session= in its summary, else its session ID."""
    item=item or {}
    provenance=item.get("provenance")or{}
    name=provenance.get("session_name")
    if name:return name
    found=re.search(r"session=([^;\]]{1,80})",(item.get("summary")or"")[:200])
    if found:return found.group(1).strip()
    session_id=provenance.get("session_id")
    return "session "+str(session_id)[:8] if session_id else None

def refresh_session_names(work, session_id, name):
    """Copy a chat's current title onto every task it owns; a chat titled after begin stops showing as unknown."""
    if not session_id or not name:return 0
    changed=0
    for item in work.values():
        provenance=item.get("provenance")
        if isinstance(provenance,dict) and provenance.get("session_id")==session_id and provenance.get("session_name")!=name:
            provenance["session_name"]=name;changed+=1
    return changed

# Owner history entries kept per task: the first owner plus the newest changes.
OWNER_HISTORY_LIMIT = 20

def record_owner(item, event, trusted, workspace, reason=None, at=None):
    """Append who owned a task from when and why (begin, takeover, abandon, release) to its owner history."""
    history=item.setdefault("owner_history",[])
    history.append({"event":event,"at":time.time() if at is None else at,"user_id":(trusted or {}).get("user_id"),
                    "session_id":workspace,"session_name":session_name(trusted or {}),"reason":reason})
    if len(history)>OWNER_HISTORY_LIMIT:
        del history[1:len(history)-OWNER_HISTORY_LIMIT+1]
    return history

def release_commit(job):
    """The commit a completed release's closeout recorded, if any."""
    job=job or {}
    return (job.get("rebuild_closeout") or {}).get("commit") or job.get("commit") or None

# Bounds of build_work review: diff lines kept per file, and bytes of diff in all.
REVIEW_FILE_LINES = 80
REVIEW_DIFF_BYTES = 6000
REVIEW_RESULT_BYTES = 7000
# How often a release that cannot park rechecks the build audit gate while it waits (at most park_after_minutes).
AUDIT_HOLD_POLL_SECONDS = 10
# Broker or machine faults a release step can meet after compile and tests passed (12-20, release aba506b0): the
# resource helper, a container that vanished, a lost BuildKit session or connection. Matched on the error text;
# compile errors, test failures and every other refusal never match, so they still fail at once.
STEP_FAULTS = ("Protected resource operation", "Resource control unavailable", "Build container not running",
               "Scheduler container unavailable", "No such container", "no active session", "failed to get session",
               "rpc error: code = Unavailable", "transport is closing", "connection reset by peer")
STEP_FAULT_ATTEMPTS = 3
STEP_FAULT_PAUSE_SECONDS = 10
# Where a parked release rejoins the queue once its audit decides: "next" before other queued work, "end" after it.
RESUME_POSITION = "next"
# One "+5 min" extension of a parked release's deadline, and the longest a release may stay parked in all.
PARK_EXTENSION_SECONDS = 300
PARK_MAX_SECONDS = 3600
# How often the broker checks parked releases for a decided audit or a passed deadline.
PARK_WATCH_SECONDS = 15
# How often the install watcher asks lifecycle.rollback_due whether the running broker install must be reverted.
INSTALL_WATCH_SECONDS = 60

class CommandOutput:
    """Frame before redacting: incomplete or overlong lines never reach readers."""
    limit = 16384

    def __init__(self, secrets, emit):
        import codecs
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.secrets = secrets
        self.emit = emit
        self.pending = ""
        self.dropping = False
        self.sensitive_continuation = False

    def clean(self, line):
        # Splitting a known multiline value must not disclose its individual lines.
        fragments = [part for value in self.secrets if len(value) >= 4
                     for part in value.splitlines() if part]
        for value in sorted(set(fragments), key=len, reverse=True):
            line = line.replace(value, "[redacted]")
        sensitive = re.search(r"(?i)(?:authorization|bearer|cookie|password|secret|token|api[_-]?key)(?:\s*[:=])?\s*$", line)
        if self.sensitive_continuation:
            self.sensitive_continuation = not bool(line.strip())
            return "[redacted continuation]\n"
        if sensitive:
            self.sensitive_continuation = True
            return "[redacted credential line]\n"
        return scrub(line, self.secrets)

    def feed(self, data=b"", final=False):
        text = self.decoder.decode(data, final=final)
        # os.read bounds each input; the retained unfinished record has a hard bound.
        for part in text.splitlines(keepends=True):
            ended = part.endswith(("\n", "\r"))
            if not self.dropping:
                self.pending += part
                if len(self.pending) > self.limit:
                    self.pending = ""
                    self.dropping = True
            if ended:
                self.emit("[overlong output line suppressed]\n" if self.dropping else self.clean(self.pending))
                if self.dropping:
                    self.sensitive_continuation = True
                self.pending = ""
                self.dropping = False
        if final and (self.pending or self.dropping):
            self.emit("[overlong output line suppressed]\n" if self.dropping else self.clean(self.pending))
            self.pending = ""
            self.dropping = False


class CommandObservation:
    """Bounded command telemetry; failure to report never retries or cancels work."""
    interval = 2.0
    max_events = 32

    def __init__(self, runner, job, scope, pid, clock=time.monotonic, wall=time.time):
        self.runner, self.job, self.scope = runner, job, scope
        self.clock, self.wall = clock, wall
        self.started = clock()
        self.started_at = wall()
        self.last_flush = -float("inf")
        self.last_output = None
        self.last_progress = None
        self.sequence = job.get("execution_observation", {}).get("next_cursor", 0)
        self.events = []
        self.buffer = ""
        self.completed = self.failed = self.ignored = 0
        self.active = None
        self.slowest = []
        self.previous_line = ""
        self.pid = pid
        self.parser = CommandOutput(runner.secrets, self.line)

    def line(self, text):
        self.buffer += text
        while len(self.buffer.encode("utf-8")) >= 4096:
            chunk = self.buffer.encode("utf-8")[:4096].decode("utf-8", "ignore")
            self.buffer = self.buffer[len(chunk):]
            self.append(chunk)
        # node --test prints one top-level line per finished test: "✔ name (1.2ms)" or "✖ name (3ms)".
        node = re.fullmatch(r"([\u2714\u2716]) .{1,256} \([0-9.]+ms\)\s*", text)
        # The closing "failing tests:" summary repeats each failure after a "test at <file>" line.
        repeated = self.previous_line.startswith("test at ")
        self.previous_line = text
        if self.scope.get("kind") == "ui_test" and node and not repeated:
            self.completed += 1
            self.failed += node.group(1) == "\u2716"
            self.last_progress = self.wall()
        match = re.fullmatch(r"test ([A-Za-z0-9_:<>., /-]{1,256}) \.\.\. (ok|FAILED|ignored)\s*", text)
        if self.scope.get("kind") == "test" and match:
            name, result = match.groups()
            self.completed += result != "ignored"
            self.failed += result == "FAILED"
            self.ignored += result == "ignored"
            self.last_progress = self.wall()
            if self.active and self.active["name"] == name:
                item = {"name": name, "seconds": round(max(0, self.clock() - self.active["started"]), 3), "result": result}
                self.slowest = sorted(self.slowest + [item], key=lambda row: row["seconds"], reverse=True)[:20]
            self.active = None

    def append(self, text):
        self.sequence += 1
        self.events.append({"cursor": self.sequence, "at": self.wall(), "phase": self.scope["phase"], "text": text})
        self.events = self.events[-self.max_events:]

    def feed(self, data):
        self.last_output = self.wall()
        self.parser.feed(data)
        if self.scope.get("kind") == "test" and not self.parser.dropping:
            match = re.match(r"^test ([A-Za-z0-9_:<>., /-]{1,256}) \.\.\. $", self.parser.pending)
            if match and self.active is None:
                name = match.group(1)
                # A test identity is output too; never use it as a redaction bypass.
                fragments = [p for s in self.runner.secrets if len(s) >= 4 for p in s.splitlines() if p]
                prefix = self.parser.pending
                ambiguous = any(s.startswith(prefix[-length:]) for s in fragments
                    for length in range(1, min(len(s), len(prefix)) + 1))
                if not self.parser.sensitive_continuation and scrub(name, self.runner.secrets) == name and scrub(prefix, self.runner.secrets) == prefix and not ambiguous and not any(name in s or s in name for s in fragments):
                    self.active = {"name": name, "started": self.clock(), "started_at": self.wall()}
                    self.last_progress = self.wall()
        self.flush()

    def flush(self, final=False, outcome=None):
        now = self.clock()
        if not final and now - self.last_flush < self.interval:
            return
        self.last_flush = now
        if final:
            self.parser.feed(final=True)
        if self.buffer:
            self.append(self.buffer)
            self.buffer = ""
        resources = getattr(self.runner, "resources", None)
        row = {}
        paused = 0
        name = getattr(self.runner.job_context, "phase_container", None)
        if resources is not None and name:
            with resources.lock:
                row = dict(resources.rows.get(name, {}))
                paused = resources.elapsed_pause(name)
        state = "terminal" if final else "paused" if row.get("state") in {"parked", "waiting_intervention", "memory_recovery_required"} else "executing"
        sample = row.get("metrics", {})
        safe_metrics = {k: sample.get(k) for k in ("cpu_percent", "cpu_usec", "cpu_throttled_usec", "cpu_throttled_periods", "cpu_periods", "memory", "memory_max", "peak_memory", "oom_events", "oom_kills", "io_read_bytes", "io_write_bytes", "sampled_at", "sample_interval_seconds")}
        active = None if not self.active else {"name": self.active["name"], "started_at": self.active["started_at"], "observed_seconds": round(max(0, now - self.active["started"]), 3)}
        value = {"version": 1, **self.scope, "state": state, "outcome": outcome,
                 "process_id": self.pid, "container_id": row.get("container_id"),
                 "started_at": self.started_at, "heartbeat_at": self.wall(),
                 "elapsed_seconds": round(now - self.started, 3), "paused_seconds": round(paused, 3),
                 "execution_seconds": round(max(0, now - self.started - paused), 3),
                 "last_output_at": self.last_output, "last_progress_at": self.last_progress,
                 "heartbeat_interval_seconds": self.interval, "reporting": "available",
                 "resources": safe_metrics, "resources_status": "available" if sample.get("sampled_at") else "unavailable",
                 "test_progress": {"availability": "observed" if self.completed or self.ignored or active else "unavailable", "completed": self.completed, "failed": self.failed, "ignored": self.ignored,
                                   "active": active, "slowest": self.slowest,
                                   "timing_basis": "observed_serial_libtest_output; unavailable_when_start_not_observed"},
                 "next_cursor": self.sequence}
        lock = getattr(self.runner, "observation_lock", contextlib.nullcontext())
        with lock:
            previous = self.job.get("execution_observation", {})
            value["events"] = (previous.get("events", []) + self.events)[-self.max_events:]
            self.events = []
            self.job["execution_observation"] = value
            # The phase thread keeps its own copy: overlapping phases share the job's.
            self.runner.job_context.last_observation = value
            getattr(self.runner, "resource_progress", lambda _: None)(self.job)


_CONTEXT_DIGESTS = {}


def context_digest(blob):
    """Digest and count of a build context; the same bytes are parsed once (finish/preflight re-check a few blobs many times)."""
    key = hashlib.blake2b(blob, digest_size=32).digest()
    found = _CONTEXT_DIGESTS.get(key)
    if found is None:
        found = _CONTEXT_DIGESTS[key] = _context_digest(blob)
        while len(_CONTEXT_DIGESTS) > 32:
            _CONTEXT_DIGESTS.pop(next(iter(_CONTEXT_DIGESTS)), None)
    return found


def _context_digest(blob):
    if len(blob) > MAX_TASK_CONTEXT:
        raise ValueError("build context exceeds bound")
    entries = {}
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:") as archive:
        for member in archive:
            name = member.name.rstrip("/")
            if name.startswith("./"):
                name = name[2:]
            parts = Path(name).parts
            if name.startswith("/") or ".." in parts or not (release.retired(name) or any(name == p or name.startswith(p + "/") for p in TASK_CONTEXT)):
                raise ValueError("snapshot escaped build allowlist: " + name[:240])
            if "__pycache__" in parts or name.endswith((".pyc", ".pyo")):
                raise ValueError("generated Python cache is not a build input")
            if member.isdir():
                continue
            if not member.isfile() or name in entries:
                raise ValueError("snapshot symlink or duplicate forbidden")
            if member.size > (release.MAX_INSPECTION_FILE if release.inspection_path(name) else 16 * 1024 * 1024):
                raise ValueError("snapshot file exceeds bound")
            digest=hashlib.sha256();size=0
            with archive.extractfile(member)as body:
                while chunk:=body.read(1024*1024):digest.update(chunk);size+=len(chunk)
            if size!=member.size:raise ValueError("Incomplete snapshot input")
            entries[name] = (member.mode & 0o777, size, digest.hexdigest())
    for required in ("v3/Dockerfile", "v3/Cargo.toml", "v3/Cargo.lock"):
        if required not in entries:
            raise ValueError("snapshot missing required input")
    return hashlib.sha256(canonical(entries)).hexdigest(), len(entries)



# Terminal failure classification (P2): additive fields next to the reason, never
# instead of it, so triage does not need to open a megabyte of captured output.
FAILURE_DRIFT_MARKERS=(
    "changed application inputs","changed captured application inputs","changed during UI release",
    "changed during rebase","changed during image build","changed during publication","changed during preparation",
    "source conflict:","release base changed","frozen release changed","frozen UI release changed",
    "build inputs changed","changed before deployment","Checkout differs from the deployed release",
    "release snapshot changed","rebased release snapshot changed","Retained artifact changed","Retained engine")
FAILURE_TEST_MARKERS=("panicked at","test result: FAILED","failures:","failing tests:","has overflowed its stack","fatal runtime error")
def first_diagnostic(data):
    """The first `error[E...]:` or `error: ...` line in command output, never cargo's closing summary."""
    for raw in data.decode("utf-8","replace").splitlines():
        line=raw.strip()
        # --message-format=short prefixes the location: `src/a.rs:3:5: error: ...`.
        if re.search(r"(^|: )error(\[[A-Z]+[0-9]+\])?: ",line)and not any(summary in line for summary in ("error: could not compile","error: aborting due to")):
            return line[:500]
    return None
FAILURE_COMPILE_MARKERS=("error[E","error: could not compile","error: linking with","error: linking")
FAILURE_LINE_MARKERS=FAILURE_COMPILE_MARKERS+("panicked at","fatal runtime error","has overflowed its stack")
PHASE_PROGRESS_NOTES = {
    "waiting": "Queued", "queued_check": "Queued", "checking_source": "Preparing source",
    "building_api": "Building API...", "building_loop": "Building loop...",
    "testing": "Testing...", "frontend_tests": "Testing UI...", "ui_test": "Testing UI...",
    "compiling": "Building...", "running_tests": "Testing...", "packaging": "Publishing...",
    "publishing": "Publishing...", "deploying": "Deploying...", "deploy": "Deploying...",
    "checking_ui": "Checking UI...", "promoting_checkout": "Promoting source...",
    "finished": "Finished", "checking_checkout": "Checking checkout drift...",
}

def progress_note(job):
    """One short line saying what a broker job is doing now, for status and notices."""
    status=job.get("status")
    if status in {"completed","failed","cancelled","stale","uncertain","interrupted","needs_decision"}:
        return {"completed":"Completed","failed":"Failed","cancelled":"Cancelled","stale":"Stale",
                "uncertain":"Needs reconciliation","interrupted":"Interrupted",
                "needs_decision":"Waiting for a decision"}.get(status,status.title())
    if job.get("progress_note"):return job["progress_note"]
    phase=job.get("phase")or""
    if scheduler_module.merge_quiet(job):
        return("Building in a merged build of %d releases"%job["merge"].get("size",0)if phase=="batched_waiting"
               else"Rebuilding after another change in its merged build failed")
    for prefix in ("compile","build"):
        if phase.startswith(prefix):return"Building..."
    if phase.startswith("test")or"test"in phase:return"Testing..."
    return PHASE_PROGRESS_NOTES.get(phase,"Working...")

def failed_release_reopen(store, item):
    """The reopen instruction for a task closed by a failed release, with its current revision and epoch."""
    try:row=store.get(item["key"])
    except (KeyError,ValueError):return FAILED_RELEASE_REOPEN
    return FAILED_RELEASE_REOPEN.replace("(expected_revision, expected_epoch and request_id from build_work status)",
        "(expected_revision %s, expected_epoch %s and a new request_id)"%(row["revision"],row["epoch"]))
def unknown_broker_id(selected, others):
    """#94: why a broker_id names no task of this chat, and the call that does what the agent meant.

    Keeps the "Unknown Broker ID in this caller session" prefix: App Default Save treats it as gone."""
    head = "Unknown Broker ID in this caller session: "
    if not others:
        return (head + "no broker task is named %s. broker_id takes only an ID this chat's begin or a write returned; "
                "build_work status with no arguments lists this chat's tasks." % selected)
    item = others[0]
    session = (item.get("provenance") or {}).get("session_name") or "another chat"
    return (head + "%s is another chat's task (session \"%s\", %s). broker_id selects only this chat's tasks. "
            "Read it with build_work status task_id %s (no broker_id); to work on it, take it over with "
            "build_work take_over task_id %s." % (item.get("task_id"), session, item.get("status"), item.get("task_id"), item.get("task_id")))

FAILED_RELEASE_REOPEN="This task's last release failed and nothing was deployed. Reopen it with build_work action=reopen (expected_revision, expected_epoch and request_id from build_work status); it keeps your draft and claims. Use broker_id=new only for separate work."
CARGO_DEPENDENCY_TABLE=re.compile(r"\[(?:target\..+\.)?(?:dev-|build-)?dependencies(?:\.([A-Za-z0-9_-]+))?\]")

def cargo_dependencies(text):
    """Map each crate declared in a Cargo.toml dependency table to whether it is a path (workspace-internal) crate."""
    deps,in_deps,table={},False,None
    for line in text.splitlines():
        stripped=line.strip()
        if stripped.startswith("["):
            match=CARGO_DEPENDENCY_TABLE.fullmatch(stripped);in_deps,table=bool(match),(match.group(1)if match else None)
            if table:deps.setdefault(table,False)
        elif in_deps and table and re.match(r"path\s*=",stripped):deps[table]=True
        elif in_deps and not table and(key:=re.match(r"\"?([A-Za-z0-9_-]+)\"?\s*[.=]",stripped)):deps[key.group(1)]=deps.get(key.group(1),False)or bool(re.search(r"\bpath\s*=",stripped))
    return deps

def new_cargo_crates(before, after, lock):
    """Crates that `after` adds to a dependency table without a path and that Cargo.lock does not already pin."""
    known=set(re.findall(r'^name = "([^"]+)"',lock,re.M));old=cargo_dependencies(before)
    return [name for name,path in cargo_dependencies(after).items()if name not in old and not path and name not in known]
def dependency_file(name):
    """A file whose bytes key the shared offline Cargo downloads (Executor.dependency_binding)."""
    return name.endswith("/Cargo.toml")or name=="v3/Cargo.lock"or name.startswith("v3/.cargo/")

def lock_packages(text):
    """Map name@version to the dependency names Cargo.lock records for it."""
    return {p["name"]+"@"+p["version"]:set(p.get("dependencies",()))for p in tomllib.loads(text).get("package",[])}

def dependency_changes(before,after):
    """Name the crates and manifest lines a task changed among the files that key the downloads."""
    parts=[]
    for name in sorted(set(before)|set(after)):
        old,new=before.get(name,""),after.get(name,"")
        if old==new:continue
        changes=[]
        if name=="v3/Cargo.lock":
            try:
                was,now=lock_packages(old),lock_packages(new)
                changes=["+"+p for p in sorted(set(now)-set(was))]+["-"+p for p in sorted(set(was)-set(now))]
                for package in sorted(set(was)&set(now)):
                    moved=["+"+d for d in sorted(now[package]-was[package])]+["-"+d for d in sorted(was[package]-now[package])]
                    if moved:changes.append(package.split("@")[0]+" depends "+" ".join(moved))
            except (tomllib.TOMLDecodeError,KeyError,TypeError):changes=[]
        if not changes:
            changes=[line[0]+line[1:].strip()for line in difflib.unified_diff(old.splitlines(),new.splitlines(),lineterm="",n=0)
                     if line[:1]in"+-"and not line.startswith(("+++","---"))and line[1:].strip()and not line[1:].lstrip().startswith("#")]
        parts.append(name.removeprefix("v3/")+": "+(", ".join(changes)if changes else"comments or spacing only"))
    return "; ".join(parts)

def dependency_miss_reason(error,changes):
    """The failed check's reason: the next step first, since notices quote only the start."""
    key=re.search(r"[a-f0-9]{64}",error)
    text=(executor_module.DEPENDENCY_MISS+(" "+key.group()[:12]if key else"")+": nothing was compiled or tested. Next: ask the operator to run "
          "build_work action=check check=dependencies on this task (in-app agents cannot run it), or undo the dependency change; then rerun your check. ")
    text+="Changed by this task: "+changes if changes else"This task changes no Cargo.toml, Cargo.lock or Cargo configuration."
    # The job keeps only the last 600 characters of a reason; a longer list is cut at its end.
    return text if len(text)<=600 else text[:597]+"..."

def rust_base_verdict_line(result):
    """The published-base verdict phrase for a failed Rust release test stage."""
    if not isinstance(result,dict) or result.get("status")!="compared":return""
    published=result.get("published")or{}
    commit=published.get("commit")
    if isinstance(commit,str)and commit:label=commit[:8]
    elif isinstance(published.get("job_id"),str)and published["job_id"]:label="release "+published["job_id"][:8]
    elif isinstance(published.get("source_sha256"),str)and published["source_sha256"]:label="base "+published["source_sha256"][:12]
    else:label="the published base"
    passed=[str(name)for name in result.get("passed")or[]]
    failed=[str(name)for name in result.get("failed")or[]]
    unknown=[str(name)for name in result.get("unknown")or[]]
    pieces=[]
    if failed:pieces.append("also fails on published "+label+": pre-existing, not caused by this task: "+", ".join(failed[:5]))
    if passed:pieces.append("passes on published "+label+": caused by this task: "+", ".join(passed[:5]))
    if unknown:pieces.append("published-base result unavailable for: "+", ".join(unknown[:5]))
    return "; ".join(pieces)

def rust_rerun_line(result):
    """The rerun-alone phrase for a failed Rust release test stage: tests that passed when
    run again on their own are flaky; the release still failed."""
    if not isinstance(result,dict) or result.get("status")!="rerun":return""
    flaky=[str(name)for name in result.get("flaky")or[]]
    still=[str(name)for name,outcome in (result.get("tests")or{}).items()if outcome=="failed"]
    pieces=[]
    if flaky:pieces.append("flaky: passed on rerun alone (release still failed; fix the test's shared state): "+", ".join(flaky[:5]))
    if still:pieces.append("failed again alone: "+", ".join(still[:5]))
    return "; ".join(pieces)

def failure_fields(error,limit=20):
    """Return the bounded terminal cause: kind, failing test names and the first error line."""
    text=str(error)
    if isinstance(error,PermissionError)or text.startswith("Permission"):kind="authority"
    elif any(marker in text for marker in FAILURE_DRIFT_MARKERS):kind="input-drift"
    elif any(marker in text for marker in FAILURE_COMPILE_MARKERS):kind="compile"
    elif any(marker in text for marker in FAILURE_TEST_MARKERS):kind="test"
    else:kind="contract"
    line=""
    # A compiler or clippy diagnostic (`error[E0308]: ...`, `error: <lint message>`) names the cause;
    # cargo's closing "could not compile" summary is only the fallback.
    for candidate in text.splitlines():
        stripped=candidate.strip()
        if re.search(r"(^|: )error(\[[A-Z]+[0-9]+\])?: ",stripped)and not any(summary in stripped for summary in ("error: could not compile","error: aborting due to")):
            line=stripped[:500];break
    for candidate in []if line else text.splitlines():
        if any(marker in candidate for marker in FAILURE_LINE_MARKERS):
            line=candidate.strip()[:500];break
    if not line:
        # A fixture that fails while loading (for example SyntaxError) has no failed-test
        # list: lead with that first error line instead of the loader stack tail.
        for candidate in text.splitlines():
            stripped=candidate.strip()
            if re.match(r"^(SyntaxError|ReferenceError|TypeError|Error):",stripped) or re.search(r"(SyntaxError|ReferenceError|TypeError|Error):",stripped):
                line=stripped[:800];break
    if line and "panicked at" in line:
        # Keep both sides of an assert_eq! (or the next panic message lines) in the line.
        lines=text.splitlines()
        for index,candidate in enumerate(lines):
            if "panicked at" in candidate:
                block=[candidate.strip()]
                for following in lines[index+1:index+10]:
                    if not following.strip()or following.strip().startswith("note:")or following.startswith("test result:"):break
                    block.append(following.strip())
                line=" | ".join(block)[:1200];break
    # The executor names the failed tests from the whole output; this text may keep only its end.
    tests=list(getattr(error,"failed_tests",None)or[])
    if tests and kind in {"contract","compile"}:kind="test"
    lines=text.splitlines()
    for index,candidate in enumerate([]if tests else lines):
        if candidate.strip()=="failures:":
            for name in lines[index+1:]:
                entry=name.strip()
                if not entry or not name.startswith("    "):break
                if len(entry)<=160:tests.append(entry)
                if len(tests)>=limit:break
            break
    if not tests:
        for candidate in lines:
            match=re.match(r"test (.+?) \.\.\. FAILED",candidate)
            if match:tests.append(match.group(1)[:160])
            if len(tests)>=limit:break
    if not tests and "failing tests:" in text:
        # node:test's closing summary: `test at <file>:<line>:<col>`, then `✖ <name> (<ms>)`,
        # then the assertion. Each entry names the test and where it is.
        where=""
        for candidate in text.rsplit("failing tests:",1)[1].splitlines():
            entry=candidate.strip()
            at=re.match(r"test at (\S+?)(?::\d+)?$",entry)
            name=re.match(r"\u2716 (.+?)(?: \([\d.]+m?s\))?$",entry)
            if at:where=at.group(1).removeprefix("/candidate/").removeprefix("v3/")
            elif name and len(tests)<limit:tests.append((name.group(1)[:120]+(" ("+where+")"if where else""))[:160]);where=""
            elif tests and not line and re.match(r"\w*Error\b",entry):line=entry[:500]
        if tests:kind="test"
    if kind=="contract"and not line and not tests and getattr(error,"__traceback__",None)is not None:
        frames=traceback.extract_tb(error.__traceback__)
        frame=next((f for f in reversed(frames)if"/build-service/"in f.filename or f.filename.endswith(".py")),None)
        if frame is not None:
            line=(type(error).__name__+" at "+Path(frame.filename).name+":"+str(frame.lineno)+" in "+frame.name+": "+text)[:500]
    return {"failure_kind":kind,"failing_tests":tests[:limit],"failure_line":line}

def bounded_text(raw, limit):
    """The last bytes of a stored log, decoded and trimmed so the text never exceeds the byte limit."""
    text = raw[-limit:].decode("utf-8", "replace")
    # Replacement characters from a split UTF-8 sequence must not expand the byte limit.
    while len(text.encode("utf-8")) > limit:
        text = text[1:]
    return text

def stage_summary(timing):
    """One finished phase as {phase, seconds}, naming the earlier job whose results it reused."""
    return {"phase": timing.get("phase"), "seconds": timing.get("seconds"),
            **({"reused_from": timing["reused_from"]} if timing.get("reused_from") else {})}

@contextlib.contextmanager
def host_phase(job,name):
    """Attribute host-side publication and packaging work in phase_timings (P3).

    The entry is listed from its start (outcome "running", seconds None) with started_at,
    so progress can show host work such as image builds while it runs."""
    started=time.monotonic()
    entry={"phase":name,"recipe":"host:v1:"+name,"started_at":time.time(),"seconds":None,"outcome":"running"}
    timings=job.setdefault("phase_timings",[])
    timings.append(entry)
    # Image builds record from concurrent threads; trimming only when needed keeps their appends.
    if len(timings)>128:job["phase_timings"]=timings[-128:]
    outcome="failed"
    try:
        yield
        outcome="completed"
    finally:
        entry.update(seconds=round(time.monotonic()-started,3),outcome=outcome)



def read_sqlite_snapshot(path, offset, limit):
    """Paginated text export from an immutable task backup, never a live DB.

    No model SQL, extensions, decryption key or writable SQLite connection.
    BLOBs are explicit base64 chunks; plaintext JSON envelopes stay visible.
    """
    if offset > 1000000 or path.stat().st_size > release.MAX_INSPECTION_FILE:
        raise ValueError("database export exceeds bound")
    db = sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True, timeout=1)
    deadline = time.monotonic() + 5
    db.set_progress_handler(lambda: int(time.monotonic() > deadline), 1000)
    db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, 16 * 1024 * 1024)
    db.execute("PRAGMA query_only=ON")
    def lines():
        yield "SQLite task snapshot: read-only; BLOB encoding is base64; sealed values remain ciphertext."
        tables = db.execute("SELECT name,sql FROM sqlite_schema WHERE type='table' ORDER BY name").fetchall()
        if len(tables) > 256:
            raise ValueError("database table count exceeds bound")
        for table, schema in tables:
            yield json.dumps({"table": table, "schema": schema}, ensure_ascii=True)
            if table.startswith("sqlite_") or "CREATE VIRTUAL TABLE" in (schema or "").upper():
                yield json.dumps({"table": table, "rows": "not exported: internal or virtual table"})
                continue
            quoted = '"' + table.replace('"', '""') + '"'
            cursor = db.execute("SELECT * FROM " + quoted)
            columns = [item[0] for item in cursor.description]
            for row_index, row in enumerate(cursor):
                if time.monotonic() > deadline or row_index >= 100000:
                    raise ValueError("database export scan exceeds bound; narrow the page")
                yield json.dumps({"table": table, "row": row_index, "columns": columns})
                for column, value in zip(columns, row):
                    if isinstance(value, bytes):
                        try:
                            parsed = json.loads(value)
                        except (ValueError, UnicodeError):
                            parsed = None
                        if isinstance(parsed, dict) and parsed.get("format") == "v3-admin-plaintext-v1":
                            value = value.decode("utf-8")
                            encoding = "plaintext-envelope-unverified"
                        else:
                            value = base64.b64encode(value).decode("ascii")
                            encoding = "base64"
                    elif isinstance(value, str):
                        encoding = "text"
                    else:
                        yield json.dumps({"column": column, "value": value})
                        continue
                    for part in range(0, max(1, len(value)), 512):
                        yield json.dumps({"column": column, "encoding": encoding,
                                          "part": part // 512, "text": value[part:part + 512]}, ensure_ascii=True)
    try:
        selected = []
        consumed = 0
        for number, line in enumerate(lines(), 1):
            consumed = number
            if time.monotonic() > deadline:
                raise ValueError("database export scan exceeds bound")
            if number < offset:
                continue
            if len(selected) >= limit or len(canonical(selected + [line])) > 16000:
                if not selected:
                    raise ValueError("database export line exceeds result bound")
                return {"lines": selected, "total_lines": None, "has_more": True,
                        "next_offset": offset + len(selected), "format": "sqlite-text-export"}
            selected.append(line)
            consumed = number
        return {"lines": selected, "total_lines": consumed, "has_more": False,
                "next_offset": offset + len(selected), "format": "sqlite-text-export"}
    except sqlite3.Error as error:
        raise ValueError("read-only database export failed or exceeded bound") from error
    finally:
        db.close()


def source_git(root, arguments, patch):
    """Use fixed Git arguments and environment; never execute repository hooks."""
    env = {"PATH": "/usr/bin:/bin", "HOME": "/tmp", "LANG": "C.UTF-8",
           "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
           "GIT_OPTIONAL_LOCKS": "0", "GIT_NO_REPLACE_OBJECTS": "1"}
    root = Path(root)
    try:
        prefix = root.relative_to(SOURCE).as_posix()
    except ValueError:
        prefix = ""
    if prefix and arguments[0] == "apply":
        # Git invoked below its parent repository silently skips paths outside
        # the current prefix. Anchor the patch at the checkout root instead.
        arguments = ["apply", "--directory=" + prefix, *arguments[1:]]
        cwd = SOURCE
    else:
        cwd = root
    command = ["git", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null",
               "-c", "diff.external=", *arguments]
    result = subprocess.run(command, cwd=cwd, env=env, input=patch, capture_output=True, timeout=30)
    if result.returncode or len(result.stdout) > 65536:
        detail = scrub(result.stderr.decode("utf-8", "replace"))[-500:]
        if arguments[0] == "apply" and "--check" in arguments and detail:
            raise ValueError("checked source patch rejected: " + detail)
        raise ValueError("checked source patch rejected")
    return result.stdout


def validate_source_hunks(patch):
    """Recompute hunk counts from the patch body; return the corrected patch.

    Header counts are derivable from the body, so a miscounted header is
    corrected here instead of rejected; the checked git apply in
    inspect_source_patch remains the gate for context mismatches. Malformed
    headers and malformed body lines still raise with the file location.
    """
    path = "unknown source"
    lines = patch.split("\n")
    trailing_newline = lines[-1] == ""
    if trailing_newline:
        lines.pop()
    corrected = []
    index = 0
    while index < len(lines):
        line = lines[index]
        if line.startswith("diff --git "):
            path = scrub(line.split(" b/", 1)[-1])[:240]
        if not line.startswith("@@ "):
            corrected.append(line)
            index += 1
            continue
        match = re.match(r"@@ -([0-9]+)(?:,([0-9]+))? \+([0-9]+)(?:,([0-9]+))? @@", line)
        if not match:
            raise ValueError(f"source patch malformed hunk header in {path}")
        old_start, new_start = match.group(1), match.group(3)
        body_lines = []
        old_count = new_count = 0
        index += 1
        while index < len(lines) and not lines[index].startswith(("diff --git ", "@@ ")):
            body = lines[index]
            if body.startswith("+"):
                new_count += 1
            elif body.startswith("-"):
                old_count += 1
            elif body.startswith(" "):
                old_count += 1
                new_count += 1
            elif body == "\\ No newline at end of file":
                pass
            else:
                raise ValueError(f"source patch malformed line in {path} after hunk {line[:80]}")
            body_lines.append(body)
            index += 1
        corrected.append(
            f"@@ -{old_start},{old_count} +{new_start},{new_count} @@" + line[match.end():])
        corrected.extend(body_lines)
    result = "\n".join(corrected)
    if trailing_newline:
        result += "\n"
    return result


def prepare_new_source_files(files):
    """Generate exact Git hunks for bounded new text files; do not edit source."""
    if not isinstance(files, list) or not 1 <= len(files) <= 8:
        raise ValueError("prepare requires one to eight new files")
    parts = []
    seen = set()
    total = 0
    for entry in files:
        if not isinstance(entry, dict) or set(entry) != {"path", "content"}:
            raise ValueError("prepare entries require path and content")
        name, content = entry["path"], entry["content"]
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", name)
                or any(part in (".", "..") for part in name.split("/")) or name in seen):
            raise ValueError("prepare source path denied")
        if (not isinstance(content, str) or not content or not content.endswith("\n")
                or "\0" in content or "\r" in content):
            raise ValueError("prepare content must be nonempty LF-terminated text")
        total += len(content.encode("utf-8"))
        if total > 16000:
            raise ValueError("prepare text exceeds 16000-byte bound")
        seen.add(name)
        lines = content.split("\n")[:-1]
        parts.append(f"diff --git a/{name} b/{name}\nnew file mode 100644\n"
                     f"--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{len(lines)} @@\n"
                     + "".join("+" + line + "\n" for line in lines))
    return "".join(parts)


MAX_TEXT_EDITS = 20

# The top-level folders and files of a task tree that source listing shows.
SOURCE_LIST_DIRS = frozenset({"crates", "src", "abilities", "plugins", "tests", "ui", "web", "tools", "docs",
                              "config", "build-service"})
SOURCE_LIST_FILES = frozenset({"Cargo.toml", "Cargo.lock", "build.rs", "Dockerfile", ".gitignore",
                               "README.md", "deploy.sh", "sandbox.py", "live-files.json",
                               "rustfmt.toml"})
# Most names a missing search path lists from its nearest existing folder.
NEAREST_NAMES = 40


def source_not_found(message):
    """A refusal for a missing task source path. The kind is set here because the paths and
    names in the message could otherwise read as another cause."""
    error = ValueError(message)
    error.error_kind = "not_found"
    return error


def missing_search_path(source, scope):
    """The refusal for a task search path that does not exist: the whole requested path and
    what its nearest existing folder contains."""
    folder = (source / scope).parent
    while folder != source and not folder.is_dir():
        folder = folder.parent
    shown = folder.relative_to(source).as_posix()
    message = "[Errno 2] No such file or directory: '%s'" % scope
    if shown != "." and shown.split("/")[0] not in SOURCE_LIST_DIRS:
        return source_not_found(message)
    names = sorted(child.name + ("/" if child.is_dir() else "") for child in folder.iterdir()
                   if not child.is_symlink()
                   and (shown != "." or child.name in SOURCE_LIST_DIRS | SOURCE_LIST_FILES))
    listed = ", ".join(names[:NEAREST_NAMES]) or "nothing"
    if len(names) > NEAREST_NAMES:
        listed += " (and %d more)" % (len(names) - NEAREST_NAMES)
    return source_not_found("%s. Nearest existing folder '%s' contains: %s" % (message, shown, listed))


def unescaped_once(text):
    """`text` with one level of backslash escaping removed (\\\\ to \\, \\" to ", \\' to '):
    the usual mistake when a model copies a line that already holds escapes."""
    return re.sub(r"\\([\\\"'])", r"\1", text)


def loose_span(before, old):
    """The span of the one run of whole lines in `before` that equals `old` line by line
    once leading and trailing spaces are ignored, from the first line's first non-space
    character to the last line's last one; None when there is no such run or several."""
    want = [line.strip() for line in old.split("\n")]
    while want and not want[0]:
        want.pop(0)
    while want and not want[-1]:
        want.pop()
    if not want:
        return None
    lines = before.split("\n")
    starts, at = [], 0
    for line in lines:
        starts.append(at)
        at += len(line) + 1
    found = [i for i in range(len(lines) - len(want) + 1)
             if all(lines[i + k].strip() == want[k] for k in range(len(want)))]
    if len(found) != 1:
        return None
    first, last = found[0], found[0] + len(want) - 1
    return (starts[first] + len(lines[first]) - len(lines[first].lstrip()),
            starts[last] + len(lines[last].rstrip()))


def bigrams(text):
    return {text[i:i + 2] for i in range(len(text) - 1)}


def closest_line_hint(before, old):
    """For a zero match: the file line most like old_text's first non-blank line, and how
    their backslashes differ, so the retry fixes the actual difference."""
    probe = next((line.strip() for line in old.split("\n") if line.strip()), "")
    want = bigrams(probe)
    if len(want) < 3:
        return ""
    best, best_score = None, 0.0
    for number, line in enumerate(before.split("\n"), 1):
        have = bigrams(line.strip())
        if have:
            score = 2 * len(want & have) / (len(want) + len(have))
            if score > best_score:
                best, best_score = (number, line), score
    if best is None or best_score < 0.5:
        return ""
    number, line = best
    hint = " Closest is line %d: %s." % (number, line.strip()[:200])
    sent, held = probe.count("\\"), line.count("\\")
    if sent != held:
        hint += (" That line has %d backslashes where your old_text has %d: copy backslashes "
                 "exactly as file_read shows them, without escaping them again." % (held, sent))
    return hint


LINE_EDIT_HINT = (" Or replace by line number instead: start_line and end_line with new_text, "
                  "plus expected_sha256 from your file_read.")


def text_edit_span(before, label, old, new, notes):
    """Where one old_text edit applies: an exact single match, else the same text with one
    level of escaping removed (new_text unescaped too), else a match that ignores leading
    and trailing spaces. Zero or several matches refuse with what to do next."""
    matches = before.count(old)
    if matches == 1:
        at = before.index(old)
        return at, at + len(old), new
    if matches > 1:
        raise ValueError("%s must match exactly once but matched %d times; no edit was applied. "
                         "Add surrounding lines to old_text until it matches only once" % (label, matches))
    plain = unescaped_once(old)
    if plain != old and before.count(plain) == 1:
        at = before.index(plain)
        notes.append("%s matched after removing one level of backslash escaping; new_text was "
                     "unescaped the same way" % label)
        return at, at + len(plain), unescaped_once(new)
    span = loose_span(before, old)
    if span is not None:
        notes.append("%s matched only when leading and trailing spaces were ignored" % label)
        return span[0], span[1], new
    raise ValueError("%s must match exactly once but matched 0 times; no edit was applied. "
                     "Reread the file and copy old_text exactly, including whitespace.%s%s"
                     % (label, closest_line_hint(before, old), LINE_EDIT_HINT))


def line_edit_span(before, label, edit, hashed):
    """Where one start_line/end_line edit applies: whole lines start_line to end_line
    (counted from 1, inclusive). new_text replaces them; a final newline is kept when the
    replaced lines had one. Needs expected_sha256 so the numbers match the file read."""
    if not hashed:
        raise ValueError("%s: a line-range edit needs expected_sha256 from the file_read the "
                         "line numbers came from" % label)
    first, last, new = edit.get("start_line"), edit.get("end_line"), edit.get("new_text")
    lines = before.splitlines(True)
    if (not isinstance(first, int) or not isinstance(last, int) or isinstance(first, bool)
            or isinstance(last, bool) or not 1 <= first <= last <= len(lines)):
        raise ValueError("%s: start_line and end_line must be line numbers with 1 <= start_line <= "
                         "end_line <= %d (the file's line count)" % (label, len(lines)))
    if not isinstance(new, str):
        raise ValueError("%s: new_text must be text" % label)
    start = sum(len(line) for line in lines[:first - 1])
    end = start + sum(len(line) for line in lines[first - 1:last])
    if new and not new.endswith("\n") and lines[last - 1].endswith("\n"):
        new += "\n"
    return start, end, new


def apply_text_edits(before, args, notes=None):
    """Apply file_edit's replacements to `before`: one edit given at the top level, or
    `edits` (1 to MAX_TEXT_EDITS edits), never both. An edit is old_text/new_text or
    start_line/end_line/new_text. Every edit is located in the original text and matched
    spans may not overlap; any failure rejects the whole call, so the file gets all of the
    edits or none. Fallback matches used are described in `notes`."""
    notes = [] if notes is None else notes
    edit_keys = ("old_text", "new_text", "start_line", "end_line")
    edits = args.get("edits")
    if edits is not None:
        if any(args.get(key) is not None for key in edit_keys):
            raise ValueError("file_edit takes edits or old_text/new_text (or start_line/end_line), not both")
        if not isinstance(edits, list) or not 1 <= len(edits) <= MAX_TEXT_EDITS:
            raise ValueError("edits must list 1 to %d edits" % MAX_TEXT_EDITS)
    else:
        edits = [{key: args.get(key) for key in edit_keys if args.get(key) is not None}]
    hashed = args.get("expected_sha256") is not None
    spans = []
    for number, edit in enumerate(edits, 1):
        single = len(edits) == 1
        if not isinstance(edit, dict) or set(edit) - set(edit_keys):
            raise ValueError("each edit takes old_text and new_text, or start_line, end_line and new_text")
        by_line = edit.get("start_line") is not None or edit.get("end_line") is not None
        if by_line:
            if edit.get("old_text") is not None:
                raise ValueError("an edit takes old_text or start_line/end_line, not both")
            label = "line edit" if single else "edits[%d]" % number
            start, end, new = line_edit_span(before, label, edit, hashed)
        else:
            old, new = edit.get("old_text"), edit.get("new_text")
            if not isinstance(old, str) or not old or not isinstance(new, str):
                raise ValueError("file_edit requires an existing file and nonempty old_text plus new_text")
            label = "old_text" if single else "edits[%d].old_text" % number
            start, end, new = text_edit_span(before, label, old, new, notes)
        spans.append((start, end, new, label))
    spans.sort()
    for (_, end, _, first), (start, _, _, second) in zip(spans, spans[1:]):
        if start < end:
            raise ValueError(first + " and " + second + " overlap; merge them into one edit")
    after, cursor = [], 0
    for start, end, new, _ in spans:
        after += [before[cursor:start], new]
        cursor = end
    return "".join(after + [before[cursor:]])


def source_patch_text_counts(patch):
    """Count all text changes, including lines Git would ignore after a short hunk."""
    added = removed = 0
    in_hunk = False
    for line in patch.split("\n"):
        if line.startswith("diff --git "):
            in_hunk = False
        elif line.startswith("@@ "):
            in_hunk = True
        elif in_hunk and line.startswith("+"):
            added += 1
        elif in_hunk and line.startswith("-"):
            removed += 1
    return added, removed


BINARY_ASSET_SUFFIXES = {".png", ".jpg", ".jpeg", ".webp", ".gif", ".ico", ".woff", ".woff2"}


def inspect_source_patch(root, patch):
    """Confine a checked text diff to V3 source; proposals stay separate until here."""
    paths, _corrected = inspect_source_patch_corrected(root, patch)
    return paths


def inspect_source_patch_corrected(root, patch):
    """inspect_source_patch, also returning the count-corrected patch text.

    Handlers that act on a patch (the checked apply, the receipt hash, a
    stored prepared patch) must use the corrected text: it is the text
    whose hunk counts validate_source_hunks recomputed and whose context
    the checked git apply in this function verified.
    """
    if not root.is_dir() or root.is_symlink() or root.stat().st_uid != CONFIG["service_uid"]:
        raise ValueError("live V3 checkout unavailable")
    if patch.startswith("*** Begin Patch"):
        raise ValueError("source patch must be a Git unified diff starting with diff --git; apply_patch markers are unsupported")
    if not patch.startswith("diff --git a/"):
        raise ValueError("source patch must start with diff --git a/<V3-relative-path> b/<V3-relative-path>")
    # Binary hunks must carry their bytes (git diff --binary); "Binary files ... differ" has none.
    if any(line.startswith(("Binary files ", "rename from ",
                            "rename to ", "copy from ", "copy to "))
           for line in patch.splitlines()):
        raise ValueError("binary or move patch denied")
    for line in patch.splitlines():
        if line.startswith(("new file mode ", "deleted file mode ", "old mode ", "new mode ")):
            if line.rsplit(" ", 1)[-1] not in ("100644", "100755"):
                raise ValueError("unsupported source file mode")
    patch = validate_source_hunks(patch)
    # Deleting a file adds no bytes, so a binary deletion is allowed wherever the path is.
    deleted = set(re.findall(r"^diff --git a/(\S+) b/\S+\ndeleted file mode ", patch, re.M))
    encoded = patch.encode()
    output = source_git(root, ["apply", "--numstat", "-z", "-"], encoded)
    records = [part for part in output.split(b"\0") if part]
    if not output.endswith(b"\0") or not 1 <= len(records) <= 64:
        raise ValueError("invalid source patch path list")
    counted_added = counted_removed = 0
    paths = []
    allowed_files = {"Cargo.toml", "Cargo.lock", "build.rs", "Dockerfile",
                     ".gitignore", "README.md", "deploy.sh",
                     "sandbox.py", "live-files.json", "rustfmt.toml"}
    allowed_dirs = {"crates", "src", "abilities", "plugins", "tests", "ui", "web", "tools", "docs", "config", "build-service"}
    for record in records:
        fields = record.split(b"\t", 2)
        binary = len(fields) == 3 and fields[:2] == [b"-", b"-"]
        if len(fields) != 3 or not binary and (not fields[0].isdigit() or not fields[1].isdigit()):
            raise ValueError("unsupported source patch")
        if not binary:
            counted_added += int(fields[0])
            counted_removed += int(fields[1])
        name = fields[2].decode("utf-8")
        try:
            prefix = root.relative_to(SOURCE).as_posix() + "/"
        except ValueError:
            prefix = ""
        if prefix:
            if not name.startswith(prefix):
                raise ValueError("source patch escaped task workspace")
            name = name[len(prefix):]
        parts = name.split("/")
        if (name in paths or name.startswith("/") or "\\" in name
                or any(ord(char) < 32 or ord(char) == 127 for char in name)
                or any(not part or part in (".", "..") for part in parts)
                or not (name in allowed_files or parts[0] in allowed_dirs and len(parts) > 1
                        or name in deleted and release.retired("v3/" + name)
                        or monitoring_component.package_path("v3/"+name))):
            # Name the refused path (escaped, bounded) and the allowed places so the caller can fix it.
            raise ValueError("source patch path denied: %s. Allowed: files under %s/, or the root files %s"
                             % (ascii(name)[:200], "/, ".join(sorted(allowed_dirs)), ", ".join(sorted(allowed_files))))
        if binary and name not in deleted and not (parts[0] in ("ui", "web") and Path(name).suffix.lower() in BINARY_ASSET_SUFFIXES):
            raise ValueError("binary source patch limited to ui/ and web/ image and font assets")
        cursor = root
        for index, part in enumerate(parts):
            cursor = cursor / part
            if cursor.is_symlink() or (cursor.exists() and
                    (not cursor.is_dir() if index < len(parts) - 1 else not cursor.is_file())):
                raise ValueError("source patch path is not a regular source file")
        paths.append(name)
    if (counted_added, counted_removed) != source_patch_text_counts(patch):
        raise ValueError("source patch hunk line counts mismatch")
    # Check and execution must accept the same zero-context hunks; the digest
    # and old text still bind each edit to the reviewed task snapshot.
    source_git(root, ["apply", "--check", "--unidiff-zero", "--whitespace=error", "-"], encoded)
    return paths, patch


def patch_sections(patch):
    """Split a checked diff into its per-file sections, keyed by V3-relative path."""
    sections, path, lines = {}, None, []
    for line in patch.splitlines(True):
        match = re.match(r"diff --git a/(\S+) b/\S+", line)
        if match:
            if path is not None:
                sections[path] = "".join(lines)
            path, lines = match.group(1), []
        lines.append(line)
    if path is not None:
        sections[path] = "".join(lines)
    return sections


def blob_files(blob, paths):
    """(mode, body) of the named V3 paths in a source archive, without unpacking the rest."""
    wanted, found = {"v3/" + p: p for p in paths}, {}
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:") as archive:
        for member in archive:
            name = member.name.removeprefix("./")
            if member.isfile() and name in wanted:
                found[wanted[name]] = (member.mode & 0o777, archive.extractfile(member).read())
    return found


def file_digests(files):
    """Identity of each file: [mode, SHA-256 of its bytes]. Only the bytes are compared; task trees
    and release archives do not keep modes consistently (0o700 in one, 0o775 in the other)."""
    return {p: [mode, hashlib.sha256(body).hexdigest()] for p, (mode, body) in files.items()}


def queued_patch_published(source, patch):
    """Is every change in the patch already in `source` (it reverse-applies cleanly)?"""
    try:
        source_git(source, ["apply", "--check", "--reverse", "--whitespace=nowarn", "-"], patch.encode())
    except ValueError:
        return False
    return True


def queued_patch_fit(source, patch, paths, before, after):
    """Does a patch made on the `before` files still fit the `after` files in `source`?

    Returns (changed, reasons): the patched paths whose base changed and, per path, why the
    patch cannot be moved onto it. Refuses rather than guesses: only a clean context match counts
    (no 3-way merge, no fuzz), and a changed file's hunks must carry context lines, because a
    zero-context hunk on a moved base would land at a stale line number unchecked.
    """
    def body(files, path):
        return (files.get(path) or [None, None])[1]
    changed = sorted(p for p in paths if body(before, p) != body(after, p))
    build = [p for p in paths if p.startswith("build-service/")]
    if changed and build and len(build) != len(paths):
        return changed, {p: "build-service/ mixed with other files; a broker patch carries build-service files alone"
                         for p in paths}
    sections, reasons = patch_sections(patch), {}
    for path in changed:
        old, new, text = before.get(path), after.get(path), sections.get(path, "")
        if old is not None and new is None:
            reasons[path] = "deleted or renamed upstream"
        elif old is None:
            reasons[path] = "added upstream, and the patch creates it"
        elif re.search(r"^(old|new) mode ", text, re.M):
            reasons[path] = "the patch changes the file mode"
        else:
            try:
                source_git(source, ["apply", "--check", "--whitespace=error", "-"], text.encode())
            except ValueError:
                try:
                    source_git(source, ["apply", "--check", "--reverse", "-"], text.encode())
                    reasons[path] = "the refreshed file already contains this patch's change; drop this edit"
                except ValueError:
                    reasons[path] = "changed upstream in or next to the patched lines"
    if not reasons:
        try:
            source_git(source, ["apply", "--check", "--unidiff-zero", "--whitespace=error", "-"], patch.encode())
        except ValueError:
            reasons = {p: "the whole patch no longer applies" for p in (changed or paths)}
    return changed, reasons


# Environment no longer carried into a replacement container: the diagnostics browser-login
# bridge these configured was removed from the app (2026-11-23); old containers may still hold them.
RETIRED_ENV = ("V3_BROWSER_LOGIN_TOKEN", "V3_BROWSER_LOGIN_CALLER_ID")


def replacement_config(current, old_defaults, new_defaults):
    """Preserve explicit overrides while adopting the new image's defaults; drop RETIRED_ENV."""
    result = dict(current)
    for key in ("Entrypoint", "Cmd", "User", "WorkingDir", "Healthcheck", "StopSignal", "Shell", "ExposedPorts", "Volumes"):
        if current.get(key) == old_defaults.get(key):
            if key in new_defaults:
                result[key] = new_defaults[key]
            else:
                result.pop(key, None)
    def env_map(values):
        return dict(value.split("=", 1) for value in (values or []))
    current_env, old_env, new_env = (env_map(value.get("Env")) for value in (current, old_defaults, new_defaults))
    for key, value in current_env.items():
        if old_env.get(key) != value:
            new_env[key] = value
    for key in RETIRED_ENV:
        new_env.pop(key, None)
    result["Env"] = [key + "=" + value for key, value in sorted(new_env.items())]
    labels = dict(new_defaults.get("Labels") or {})
    for key, value in (current.get("Labels") or {}).items():
        if (old_defaults.get("Labels") or {}).get(key) != value:
            labels[key] = value
    result["Labels"] = labels
    return result


class DockerHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect("/var/run/docker.sock")


def configured_loops():
    """The app's `scheduler.loops` (agent-loop processes in the loop container) from the live
    checkout's `config/engine/loop-runtime.json`; 1 when absent or unreadable."""
    try:
        value = json.loads((SOURCE / "config/engine/loop-runtime.json").read_text())["scheduler"].get("loops", 1)
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return 1
    return value if type(value) is int and 1 <= value <= 16 else 1


def capacity_role(name):
    """The `container_capacity` role of an app container name, or None for any other container."""
    return {TARGETS[0]: "api", TARGETS[1]: "loop", BROWSER: "browser", WORKER: "worker"}.get(name.lstrip("/"))


def capacity_limits(role, loops=1):
    """The limits one app role runs with (docs/capacity.md): the operator's settings, a missing
    task limit taken from `api_pids_limit`, and for `loops` loop processes at least one
    processor each plus one for helpers when capped and 512 tasks each. Never lowers a value."""
    value = dict(_config_module.container_capacity(CONFIG.get("scheduler") or {})[role])
    if value["pids_limit"] is None:
        value["pids_limit"] = CONFIG["api_pids_limit"]
    if role == "loop" and loops > 1:
        if value["cpu_cap"] is not None:
            value["cpu_cap"] = max(value["cpu_cap"], loops + 1)
        value["pids_limit"] = max(value["pids_limit"], 512 * loops)
    return value


def app_runtime():
    """The host folder mounted (whole, or per socket folder) at the app containers' /runtime."""
    return Path(_config_module.layout(CONFIG)["/runtime"])


def runtime_layout(config, host, role, external, runtime):
    """`(config, host)` of a release container with the runtime layout for `role`: with the
    external worker (stream D5) the API and loop mount only their `SOCKET_FOLDERS` (missing optional
    service folders are left out; the loop keeps its own `/runtime/gate`), and the API runs as the
    application identity with the worker group, no added capabilities, no launcher and a read-only
    checkout; otherwise the whole `/runtime` and the API's launcher as before. Pure."""
    config, host = dict(config), dict(host)

    def runtime_target(target):
        return isinstance(target, str) and (target == "/runtime" or (target.startswith("/runtime/")
                                                                      and target != "/runtime/gate"))
    mounts = [dict(item) for item in host.get("Mounts") or [] if not runtime_target(item.get("Target"))]
    if host.get("Binds") is not None:
        host["Binds"] = [item for item in host["Binds"]
                         if len(item.split(":")) < 2 or not runtime_target(item.split(":")[1])]
    if external:
        for name, read_only in SOCKET_FOLDERS[role]:
            source = Path(runtime, name)
            if source.is_dir() and not source.is_symlink():
                mounts.append({"Type": "bind", "Source": str(source), "Target": "/runtime/" + name, "ReadOnly": read_only})
    else:
        mounts.append({"Type": "bind", "Source": str(runtime), "Target": "/runtime", "ReadOnly": False})
    if role == "api":
        for item in mounts:
            if item.get("Target") == "/code":
                item["ReadOnly"] = external
        if external:
            config.update(User=str(CONFIG["app_uid"]) + ":" + str(CONFIG["app_gid"]), Cmd=[APP_BINARY])
            host.update(GroupAdd=[str(WORK_GID)], CapAdd=[])
        else:
            config.update(User="", Cmd=[APP_BINARY, "--launch"])
            host.update(GroupAdd=[], CapAdd=list(LAUNCHER_CAPS))
    host["Mounts"] = mounts
    return config, host


def prepare_app_runtime(runtime, state, workspaces, reset_shutoff=False, ids=None):
    """The API launcher's root work, for the external-worker layout (stream D5): the same owners and
    modes `webagent-v3 --launch` sets on every start (docs/capacity.md), plus `ability-live`, which
    the app made itself while it had the whole runtime folder. Never follows a symbolic link.
    `reset_shutoff` writes "1" to the shutoff marker, as the launcher did at each start, so tools
    stay refused until the starting API restores the saved state. Self-contained (standard library
    only, ids passed in): the broker runs it in a one-shot container, `Runner.prepare_app_runtime`,
    because the broker's own process may not change file owners."""
    import os, stat
    app, app_gid, work, worker = ids or (CONFIG["app_uid"], CONFIG["app_gid"], WORK_GID, CONFIG["worker_uid"])
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC

    def directory(path, uid, gid, mode, create=True):
        if create and not os.path.lexists(path):
            os.mkdir(path, 0o700)
        fd = os.open(path, flags)
        try:
            os.fchown(fd, uid, gid)
            os.fchmod(fd, mode)
        finally:
            os.close(fd)

    def control_file(path, content):
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o640)
        try:
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                raise ValueError("control file is not a regular file")
            if content is not None:
                os.ftruncate(fd, 0)
                os.write(fd, content)
            os.fchown(fd, app, work)
            os.fchmod(fd, 0o640)
        finally:
            os.close(fd)
    directory(state, app, app_gid, 0o770)
    directory(workspaces, 1101, work, 0o770)
    directory(runtime, app, app_gid, 0o755)
    control = os.path.join(runtime, "control")
    directory(control, app, work, 0o710)
    control_file(os.path.join(control, "dispatch.lock"), None)
    shutoff = os.path.join(control, "shutoff")
    control_file(shutoff, b"1" if reset_shutoff or not os.path.lexists(shutoff) else None)
    directory(os.path.join(runtime, "worker-c"), worker, work, 0o750)
    live = os.path.join(runtime, "ability-live")
    if not os.path.lexists(live):
        directory(live, app, app_gid, 0o755)


def app_runtime_ready(runtime):
    """Whether the folders the per-socket mounts need already exist (real folders, not links)."""
    return all(os.path.isdir(os.path.join(runtime, name)) and not os.path.islink(os.path.join(runtime, name))
               for name in ("control", "worker-c", "ability-live"))


def worker_container_body(api, image):
    """The Docker create body of the worker container on `image`, from the running API's inspect:
    the worker's own identity and group, no `/state`, no app secrets, read-only checkout and
    release files, workspaces, its own socket folder and the control files (read-only), its own
    network, memory, tasks and processor weight (`container_capacity.worker`)."""
    sources = {m.get("Destination"): m.get("Source") for m in api.get("Mounts") or []}
    # Since stream D5 an external-layout API mounts only socket folders; the runtime folder then
    # comes from the installation layout.
    runtime = sources.get("/runtime") or str(app_runtime())
    mounts = [{"Type": "bind", "Source": sources[target], "Target": target, "ReadOnly": True}
              for target in ("/code", "/opt/v3/assets", "/opt/v3/abilities", "/opt/v3/config") if target in sources]
    mounts += [{"Type": "bind", "Source": sources["/workspaces"], "Target": "/workspaces", "ReadOnly": False},
               {"Type": "bind", "Source": runtime + "/worker-c", "Target": "/runtime/worker", "ReadOnly": False},
               {"Type": "bind", "Source": runtime + "/control", "Target": "/runtime/control", "ReadOnly": True}]
    # The same environment the API's launcher gives its own worker, and nothing else.
    env = ["PATH=/usr/bin:/bin", "LANG=C.UTF-8", "V3_TOOL_SOCKET=/runtime/worker/tools.sock",
           "V3_TOOL_CLIENT_UID=" + str(CONFIG["app_uid"])]
    if Path(runtime, "browser").is_dir():
        mounts.append({"Type": "bind", "Source": runtime + "/browser", "Target": "/runtime/browser", "ReadOnly": False})
        env.append("V3_BROWSER_HOST=/runtime/browser/host.sock")
    host = capacity_host({}, capacity_limits("worker"))
    host.update(ReadonlyRootfs=True, CapDrop=["ALL"], SecurityOpt=["no-new-privileges:true"],
                NetworkMode=WORKER_NETWORK, RestartPolicy={"Name": "unless-stopped"},
                Tmpfs={"/tmp": "rw,nosuid,nodev,size=64m", "/run": "rw,nosuid,nodev,size=16m"}, Mounts=mounts)
    return {"Image": image, "User": str(CONFIG["worker_uid"]) + ":" + str(WORK_GID), "Env": env,
            "Entrypoint": ["/usr/bin/tini", "--"], "Cmd": ["/usr/local/bin/webagent-v3", "--tool-worker"],
            "Labels": {"webagent.release.role": "worker-follower", "webagent.release.instance": CONFIG["instance"]},
            "Healthcheck": {"Test": ["CMD-SHELL", "test -S /runtime/worker/tools.sock"], "Interval": 30 * 10**9,
                            "Timeout": 5 * 10**9, "StartPeriod": 10 * 10**9, "Retries": 3},
            "StopTimeout": 15, "HostConfig": host}


def external_worker_env(env, name, ready):
    """A release container's environment with the external-worker layout when `ready`: the API
    and loop reach the worker container's socket, and the API's launcher starts no worker."""
    env = [value for value in env if not value.startswith(("V3_TOOL_SOCKET=", "V3_EXTERNAL_WORKER="))]
    if ready:
        env.append("V3_TOOL_SOCKET=" + WORKER_SOCKET)
        if name == TARGETS[0]:
            env.append("V3_EXTERNAL_WORKER=1")
    return env


def capacity_host(previous, limits):
    """HostConfig carrying `limits`: processor weight as Docker CPU shares, the cap as NanoCpus
    (0 = none), memory and tasks. The container's own swap allowance is kept as it was."""
    host = dict(previous)
    memory, swap = previous.get("Memory") or 0, previous.get("MemorySwap") or 0
    if swap > 0:
        # MemorySwap is memory plus swap; keep the swap part (none when they were equal).
        swap = limits["memory_bytes"] + max(0, swap - memory)
    host.update(CpuShares=_config_module.cpu_shares(limits["cpu_weight"]),
                NanoCpus=int(limits["cpu_cap"] * 10**9) if limits["cpu_cap"] else 0,
                CpuQuota=0, CpuPeriod=0, Memory=limits["memory_bytes"], MemorySwap=swap,
                PidsLimit=limits["pids_limit"])
    return host


def capacity_update(host, limits):
    """`docker update` arguments that bring a container with HostConfig `host` to `limits`
    ([] when it already matches) and whether a cap must wait for the next deploy. Docker
    cannot clear NanoCpus live, so a cap is removed with --cpu-quota -1, which survives
    restarts; a cap added back after that would not survive one, so it waits."""
    wanted = capacity_host(host, limits)
    args = []
    if host.get("CpuShares") != wanted["CpuShares"]:
        args += ["--cpu-shares", str(wanted["CpuShares"])]
    removed = host.get("CpuQuota") == -1
    current = None if removed or not host.get("NanoCpus") else host["NanoCpus"]
    pending = False
    if limits["cpu_cap"] is None and current is not None:
        args += ["--cpu-quota", "-1"]
    elif limits["cpu_cap"] is not None and current != wanted["NanoCpus"]:
        if removed:
            pending = True
        else:
            args += ["--cpus", str(limits["cpu_cap"])]
    if (host.get("Memory"), host.get("MemorySwap")) != (wanted["Memory"], wanted["MemorySwap"]):
        args += ["--memory", str(wanted["Memory"]), "--memory-swap", str(wanted["MemorySwap"])]
    if host.get("PidsLimit") != wanted["PidsLimit"]:
        args += ["--pids-limit", str(wanted["PidsLimit"])]
    return args, pending


def loop_plugin_mounts(previous):
    """Expose live removable packages without granting checkout write access."""
    host = dict(previous)
    target = "/code/plugins"
    stale = {target, "/live-checkout/plugins"}
    host["Mounts"] = [dict(item) for item in host.get("Mounts") or []
                      if item.get("Target") not in stale]
    # Replace either Docker mount representation to prevent inherited shadowing.
    if host.get("Binds") is not None:
        host["Binds"] = [item for item in host["Binds"]
                         if len(item.split(":")) < 2 or item.split(":")[1] not in stale]
    host["Mounts"].append({"Type": "bind", "Source": str(SOURCE / "plugins"),
                           "Target": target, "ReadOnly": True})
    return host


def candidate_name(target, job_id):
    """Stopped staging name of a replacement created before any consumer changes."""
    return target + "-candidate-build-" + job_id


def validate_container_mounts(host):
    """Reject a replacement Docker would refuse for duplicate mount points (job 204bdea6)."""
    targets = [item.get("Target") for item in host.get("Mounts") or []]
    targets += [item.split(":")[1] for item in host.get("Binds") or [] if len(item.split(":")) >= 2]
    targets += list(host.get("Tmpfs") or {})
    normal = [os.path.normpath(target) if isinstance(target, str) and target else target for target in targets]
    duplicates = sorted({target for target in normal if normal.count(target) > 1}, key=str)
    if duplicates or None in normal or "" in normal:
        raise ValueError("replacement container mount targets invalid: duplicate " + ", ".join(map(str, duplicates)))


def docker_error(body, secrets=()):
    """Docker's bounded one-line reason, scrubbed of configuration values."""
    try:
        message = json.loads(body).get("message")
    except (ValueError, AttributeError):
        message = None
    if not isinstance(message, str):
        message = bytes(body[:400]).decode("utf-8", "replace")
    return scrub(" ".join(message.split()), secrets)[:300] or "no Docker message"


@contextlib.contextmanager
def pinned_directory(parent,name,owner=None):
    """Hold a directory inode until Docker has mounted it; never follow a symlink."""
    parent_fd=os.open(parent,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC)
    fd=None
    try:
        fd=os.open(name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC,dir_fd=parent_fd)
        if owner is not None and os.fstat(fd).st_uid!=owner:raise PermissionError("Workspace identity changed")
        yield "/proc/"+str(os.getpid())+"/fd/"+str(fd)
    finally:
        if fd is not None:os.close(fd)
        os.close(parent_fd)

def replace_bytes(path, body, mode, owner=None):
    """Write body to path through a same-folder temporary file and an atomic rename, with mode and, where this
    account may set it, owner and group (uid, gid)."""
    path = Path(path)
    temporary = path.with_name(path.name + ".new-" + uuid.uuid4().hex)
    try:
        temporary.write_bytes(body)
        os.chmod(temporary, mode)
        if owner is not None:
            with contextlib.suppress(PermissionError):
                os.chown(temporary, *owner)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def ui_check_summary(result):
    """One-line ui_test check outcome; requested fixtures lead, and a partial pass never reads as a full gate."""
    if not result:return "No UI fixtures depend on this task's changed paths"
    status={"passed":"UI fixtures passed","passed_with_waivers":"UI fixtures PASSED WITH WAIVERS"}.get(result.get("status","passed"),"UI fixtures "+str(result.get("status")))
    if result.get("partial"):status="PARTIAL run, not a full gate: "+status
    requested=result.get("test_names") or result.get("tests") or result.get("executed_tests") or []
    if len(requested)>12:requested=list(requested[:12])+[" (+%d more)"%(len(requested)-12)]
    log=status+": requested "+", ".join(requested)
    if result.get("file_results"):
        log+="; files: "+", ".join(test+"="+str(state) for test,state in list(result["file_results"].items())[:16])
    log+="; executed: "+", ".join(result.get("executed_tests",[]))
    if result.get("reused_tests"):log+="; reused: "+", ".join(result["reused_tests"][:12])
    if result.get("test_names"):log+="; only tests named: "+" | ".join(result["test_names"])
    # A count, not the list: notices keep only the log's end, and a long skipped list hid the tests that ran.
    if result.get("skipped_tests"):log+="; skipped "+str(len(result["skipped_tests"]))+" other fixtures"
    for w in result.get("waived",()):log+="; waived "+w["test"]+"::"+w["name"]+" ("+w["outcome"]+"): "+w["reason"]
    return log

# Python's re can backtrack for a very long time on some patterns, so a draft regex search runs in a
# child process that is killed at its time limit; the broker itself never runs the pattern.
REGEX_SEARCH_CHILD = r"""
import json, re, sys
request = json.load(sys.stdin)
pattern = re.compile(request["pattern"])
found = []
for index, name in enumerate(request["files"]):
    try:
        with open(name, "rb") as stream:
            data = stream.read(1024 * 1024 + 1)
    except OSError:
        continue
    if len(data) > 1024 * 1024 or b"\0" in data:
        continue
    for line_no, line in enumerate(data.decode("utf-8", "replace").splitlines(), 1):
        if pattern.search(line):
            found.append([index, line_no, line[:200]])
            if len(found) > request["limit"]:
                json.dump(found, sys.stdout)
                sys.exit(0)
json.dump(found, sys.stdout)
"""

SOURCE_OUTLINE_RE = re.compile(r"^(\s*)(?:(?:pub(?:\([^)]*\))?|export|default|async|unsafe|const|static|abstract)\s+)*"
                               r"(?:fn|struct|enum|trait|impl|mod|type|def|class|function|interface)\b")

# The named blocks of a draft file (definitions, or Markdown headings) as 1-based {start, end, name} line ranges.
def source_outline(path, lines):
    starts = []
    markdown = path.endswith(".md")
    for number, line in enumerate(lines, 1):
        heading = re.match(r"(#{1,6}) ", line) if markdown else None
        found = None if markdown else SOURCE_OUTLINE_RE.match(line)
        if heading:
            starts.append((number, len(heading.group(1)), line.strip()[:120]))
        elif found:
            starts.append((number, len(found.group(1)), line.strip().rstrip("{:").strip()[:120]))
    blocks = []
    for index, (start, depth, name) in enumerate(starts):
        end = next((later - 1 for later, deeper, _ in starts[index + 1:] if deeper <= depth), len(lines))
        blocks.append({"start": start, "end": end, "name": name})
    return blocks[:2000]

def regex_search(pattern, files, limit, timeout=10):
    """Lines of files matching pattern, as (file index, line number, text) rows, and whether the limit cut them."""
    try:
        done = subprocess.run([sys.executable, "-I", "-B", "-c", REGEX_SEARCH_CHILD], capture_output=True, text=True,
                              input=json.dumps({"pattern": pattern, "files": [str(f) for f in files], "limit": limit}),
                              timeout=timeout)
    except subprocess.TimeoutExpired:
        raise ValueError("regex search stopped after %d seconds; use a simpler pattern or narrow path" % timeout) from None
    if done.returncode != 0:
        raise ValueError("regex search failed: " + done.stderr.strip()[-300:])
    found = json.loads(done.stdout)
    return found[:limit], len(found) > limit

def checked_digests(item, current, kind=None):
    """Input digests whose passing check of this kind counts for finish --if-checked: the current inputs, plus the pre-merge inputs a scoped re-check carried over for that kind."""
    carried = item.get("checks_carried") or {}
    kinds = carried.get("kinds")
    origin = (carried.get("from_inputs_sha256") if carried.get("inputs_sha256") == current
              and (kinds is None or kind in kinds) else None)
    return {current} | ({origin} if origin else set())

def ui_test_advice(jobs, task_id, digest, changed):
    """Advice for a finish that changes web/ files with no full passing ui_test check on its digest."""
    if not any(path.startswith(WEB_SOURCE_PREFIX) for path in changed):return None
    for job in jobs:
        result=job.get("ui_test_result")or{}
        if (job.get("task_id")==task_id and job.get("check_task")=="ui_test" and job.get("status")=="completed"
                and job.get("inputs_sha256")==digest and not result.get("partial") and not result.get("probe")):return None
    return ("No full ui_test check passed on this task's current inputs, so the release runs the UI tests first; "
            "a UI failure then fails the release. Next time run check ui_test before finish.")

TEST_PATH=re.compile(r"(^|/)tests?/|\.test\.(mjs|js|cjs)$|(^|/)test_[^/]*\.py$|_test\.rs$")

def test_change_advice(changed,before,after):
    """Advice for a release that changes source code but no test; None when a test changed (a test file, or more
    #[test] functions in a changed Rust file) or no source changed."""
    source=[p for p in changed if p.endswith((".rs",".js",".mjs",".py"))and not TEST_PATH.search(p)]
    if not source or any(TEST_PATH.search(p)for p in changed):return None
    marks=lambda body:len(re.findall(rb"#\[(?:tokio::)?test\b",body))
    if any(p.endswith(".rs")and marks(after.get(p,(0,b""))[1])>marks(before.get(p,(0,b""))[1])for p in source):return None
    return ("This release changes source ("+", ".join(p.removeprefix("v3/")for p in source[:3])+(", ..."if len(source)>3 else"")
            +") but no test. When a change adds or alters behaviour, add a test that fails without it, or say in your report why none is needed.")

def ui_decision_next(job):
    """The next step for a release paused on twice-failed UI fixtures, naming files that fail often."""
    failure=job["ui_test_failure"];history=failure.get("history")or{}
    files=[f.removeprefix("v3/")for f in failure["files"]]
    often=["%s failed in %d of the last %d releases"%(f.removeprefix("v3/"),c["failed"],history.get("jobs",0))
           for f,c in(history.get("files")or{}).items()if c.get("failed",0)>=2]
    return ("UI tests failed twice before any deployment: "+", ".join(files)+". "
            +("Frequent failure: "+"; ".join(often)+"; say so in your report so it gets fixed. "if often else"")
            +"If the failure is unrelated to your change and you changed no file in that test's folder, call build_work "
            "action=accept_ui_failure with job_id "+job["job_id"]+", paths (exactly these files) and reason; the release "
            "resumes, then follow it with action=wait. Otherwise cancel the job, reopen the task, fix it and finish again.")

PYTHON_TEST_ID=re.compile(r"tests/(test_[a-z0-9_]+)\.py(?:::([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)?))?")

def python_test_target(value):
    """A unittest name from tests/test_x.py or tests/test_x.py::Class[.test]; anything else is refused."""
    match=PYTHON_TEST_ID.fullmatch(value)if isinstance(value,str)else None
    if not match:raise ValueError("python_tests entries are tests/test_x.py or tests/test_x.py::Class.test_name")
    return match[1]+("."+match[2]if match[2]else"")

def unittest_failures(text):
    """Failed or errored test IDs from `python -m unittest -v` output; a module that failed to import is named
    by its module."""
    found=[]
    for name,where in re.findall(r"^(?:FAIL|ERROR): (\S+) \(([^)]+)\)",text,re.M):
        found.append(name+" (import failed)"if where.startswith("unittest.")else where)
    return sorted(set(found))

# Runs unittest with a time limit per test: faulthandler's own thread ends the process even when a test blocks
# or ignores signals, and the last WATCHDOG-START line names the test that hung.
PYTHON_TEST_WATCHDOG=("import faulthandler,sys,unittest\n"
    "limit=float(sys.argv[1])\n"
    "class Result(unittest.TextTestResult):\n"
    "    def startTest(self,test):\n"
    "        print('WATCHDOG-START '+test.id(),file=sys.stderr,flush=True)\n"
    "        faulthandler.dump_traceback_later(limit,exit=True);super().startTest(test)\n"
    "    def stopTest(self,test):\n"
    "        faulthandler.cancel_dump_traceback_later();super().stopTest(test)\n"
    "unittest.main(module=None,argv=['unittest',*sys.argv[2:]],testRunner=unittest.TextTestRunner(resultclass=Result,verbosity=2))\n")
PYTHON_TEST_LIMIT=60

# The test the watchdog stopped: the last one started before faulthandler's timeout dump.
def hung_test(text):
    if "Timeout ("not in text:return None
    started=re.findall(r"^WATCHDOG-START (\S+)$",text,re.M)
    return started[-1]if started else None

# Top-level broker test files that import a changed broker module, directly or through another test module.
def broker_gate_tests(root,changed):
    reach={p.rsplit("/",1)[1][:-3]for p in changed if re.fullmatch(r"v3/build-service/\w+\.py",p)}
    if not reach:return[]
    refs={}
    for path in sorted((Path(root)/"v3/tests").glob("test_*.py")):
        text=path.read_text(errors="replace")
        refs[path.stem]=set(re.findall(r"^\s*(?:from|import)\s+(\w+)",text,re.M))|set(re.findall(r"[\"'/](\w+)\.py[\"']",text))
    while more:={name for name,used in refs.items()if name not in reach and used&reach}:
        reach|=more
    return sorted(name for name in refs if name in reach)

# Collapse runs of control bytes or escaped bytes (a printed tar blob) so one test cannot fill the job log.
def readable_log(text):
    text=re.sub(r"((?:\\x[0-9a-f]{2})|[\x00-\x08\x0b-\x1f\x7f])\1{7,}",lambda m:"[%r x %d]"%(m[1],len(m[0])//len(m[1])),text)
    return re.sub(r"[\x00-\x08\x0b-\x1f\x7f]",lambda m:"\\x%02x"%ord(m[0]),text)

# Each failed test's own traceback block from `python -m unittest -v` output, keyed like unittest_failures.
def unittest_failure_blocks(text,limit=1200):
    blocks={}
    for part in re.split(r"^={20,}$",text,flags=re.M)[1:]:
        part=re.split(r"^-{20,}\nRan \d+ tests?",part,flags=re.M)[0]
        head=re.match(r"\s*(?:FAIL|ERROR): (\S+) \(([^)]+)\)",part)
        if not head:continue
        key=head[1]+" (import failed)"if head[2].startswith("unittest.")else head[2]
        body=readable_log(part.strip())
        blocks.setdefault(key,body if len(body)<=limit else body[:200]+"\n...\n"+body[-(limit-205):])
    return blocks

# The failure text for a python_test check: new failures' tracebacks first, then short tails of pre-existing ones.
def python_failure_report(output,new,known,budget=3000):
    blocks=unittest_failure_blocks(output);parts=[blocks[n]for n in new if n in blocks]
    if not parts:return readable_log(output[-budget:])
    parts+=["(also failing on published source) "+blocks[n][-300:]for n in known if n in blocks]
    return "\n\n".join(parts)[:budget]

def rerun_report(job,jobs,limit=30):
    """Tests a release saw fail and then pass when re-run alone, each with how many of the last `limit`
    releases needed that; None when no test needed it."""
    def passed(j):
        rows=[r for r in(j.get("test_rerun"),j.get("sidekick"))if isinstance(r,dict)and r.get("recheck")=="passed"]
        return {t for r in rows for t in r.get("failing_tests")or()}
    tests=sorted(passed(job))
    if not tests:return None
    recent=sorted((j for j in jobs if j.get("operation")=="build_deploy"and j.get("finished_at")),key=lambda j:j["finished_at"])[-limit:]
    return {"tests":tests,"releases":len(recent),"counts":{t:sum(t in passed(j)for j in recent)for t in tests}}

class Runner:
    """Own fixed host recipes, confined snapshots, measured execution and verified publication effects."""
    def __init__(self, source=SOURCE, snapshot_helper=None, snapshot_socket=None):
        self.source, self.snapshot_helper = Path(source), snapshot_helper
        self.source_config=CONFIG
        self.context_digest=context_digest
        self.secrets = []
        self.snapshot_socket = snapshot_socket or str(Path(CONFIG["runtime_root"])/"snapshot.sock")
        self.cancel = threading.Event()
        self.job_context = threading.local()
        self.git_lock = threading.Lock()

    def compiler_runtime(self,job=None,prepare=False):
        """Use only the reviewed, prepared Mold image; never fall back to GNU ld."""
        recipe=Path(CONFIG["service_dir"])/"compiler.Dockerfile"
        if recipe.is_symlink()or not recipe.is_file():raise ValueError("Protected compiler recipe unavailable")
        body=recipe.read_bytes();recipe_sha=hashlib.sha256(body).hexdigest()
        if recipe_sha!=executor_module.MOLD_COMPILER_DOCKERFILE_SHA256:raise ValueError("Protected compiler recipe changed")
        folder=STATE/"compiler-runtime"/recipe_sha
        if folder.is_symlink()or folder.parent.is_symlink():raise ValueError("Compiler runtime directory symlink")
        folder.mkdir(mode=0o700,parents=True,exist_ok=True);receipt=folder/"receipt.json"
        with self.plugin_build_lock("compiler-runtime-"+recipe_sha):
            if receipt.is_symlink():raise ValueError("Compiler runtime receipt symlink")
            missing=False
            if prepare and receipt.exists():
                if receipt.stat().st_size>256*1024:raise ValueError("Compiler runtime receipt exceeds bound")
                previous=json.loads(receipt.read_bytes())
                if previous.get("recipe_sha256")!=recipe_sha or previous.get("mold_sha256")!=executor_module.MOLD_SHA256 or previous.get("mold_version")!=executor_module.MOLD_VERSION or previous.get("rustflags")!=executor_module.RUSTFLAGS or not re.fullmatch(r"sha256:[a-f0-9]{64}",previous.get("image","")):raise ValueError("Compiler runtime receipt changed")
                try:existing=json.loads(self.command(["docker","image","inspect",previous["image"]],timeout=15,private_raw=True))
                except RuntimeError:missing=True
                else:
                    if len(existing)!=1 or existing[0].get("Id")!=previous["image"]or existing[0].get("Config",{}).get("Labels",{}).get("webagent.compiler.recipe")!=recipe_sha:raise ValueError("Prepared compiler image identity changed")
            if not receipt.exists()or missing:
                if missing:scheduler_module.Scheduler.write_record(folder/("receipt-"+job["job_id"]+".previous.json"),previous)
                if not prepare or not job:raise ValueError("Verified Mold compiler runtime unavailable; run supported dependency preparation")
                root=STATE/"checks"/job["job_id"]/"compiler-runtime";root.mkdir(mode=0o700,parents=True,exist_ok=False)
                (root/"Dockerfile").write_bytes(body);image_file=root/"image.id"
                with self.executor.packager(job,"generic")as builder:
                    log=self.command(["docker","buildx","build","--builder",builder,"--load","--platform","linux/amd64","--provenance=false","--progress=plain","--label","webagent.compiler.recipe="+recipe_sha,"--iidfile",str(image_file),str(root)],timeout=900)
                job["log"]=job.get("log","")+log
                image=image_file.read_text().strip()
                if not re.fullmatch(r"sha256:[a-f0-9]{64}",image):raise ValueError("Compiler image identity invalid")
                container="webagent-compiler-proof-"+uuid.uuid4().hex
                self.command(["docker","create","--name",container,"--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--entrypoint","true",image],timeout=30)
                try:
                    for name,source in (("before.tsv","/usr/local/share/webagent/compiler/before.tsv"),("after.tsv","/usr/local/share/webagent/compiler/after.tsv"),("version.txt","/usr/local/share/webagent/compiler/version.txt"),("mold","/usr/bin/mold")):
                        target=root/name;self.command(["docker","cp",container+":"+source,str(target)],timeout=30)
                        if target.is_symlink()or not target.is_file()or target.stat().st_nlink!=1 or target.stat().st_size>32*1024*1024:raise ValueError("Compiler image proof identity invalid")
                    before=(root/"before.tsv").read_text();after=(root/"after.tsv").read_text();version=(root/"version.txt").read_text()
                    if set(before.splitlines())-set(after.splitlines())or set(after.splitlines())-set(before.splitlines())!={"mold\t"+executor_module.MOLD_VERSION}:raise ValueError("Compiler preparation changed unrelated package versions")
                    if hashlib.sha256((root/"mold").read_bytes()).hexdigest()!=executor_module.MOLD_SHA256 or not version.startswith("mold 1.10.1 "):raise ValueError("Compiler Mold identity changed")
                finally:self.command(["docker","rm",container],timeout=30)
                value={"recipe_sha256":recipe_sha,"image":image,"mold_version":executor_module.MOLD_VERSION,"mold_sha256":executor_module.MOLD_SHA256,"rustflags":executor_module.RUSTFLAGS,"before_packages":before,"after_packages":after,"version_output":version}
                if recipe.read_bytes()!=body:raise ValueError("Protected compiler recipe changed during preparation")
                scheduler_module.Scheduler.write_record(receipt,value)
            if receipt.stat().st_size>256*1024:raise ValueError("Compiler runtime receipt exceeds bound")
            value=json.loads(receipt.read_bytes())
            if value.get("recipe_sha256")!=recipe_sha or value.get("mold_version")!=executor_module.MOLD_VERSION or value.get("mold_sha256")!=executor_module.MOLD_SHA256 or value.get("rustflags")!=executor_module.RUSTFLAGS or not re.fullmatch(r"sha256:[a-f0-9]{64}",value.get("image","")):raise ValueError("Compiler runtime receipt changed")
            try:actual=json.loads(self.command(["docker","image","inspect",value["image"]],timeout=15,private_raw=True))
            except RuntimeError as error:raise ValueError("Prepared compiler image unavailable; run supported dependency preparation without refresh")from error
            if len(actual)!=1 or actual[0].get("Id")!=value["image"]or actual[0].get("Config",{}).get("Labels",{}).get("webagent.compiler.recipe")!=recipe_sha:raise ValueError("Prepared compiler image unavailable or changed; run supported dependency preparation without refresh")
            self.retain_image(value["image"],job["job_id"]if job else None)
            if job:job["compiler_runtime"]=value;self.resource_progress(job)
            return value

    def retain_image(self,image,job_id=None):
        """Pin exact dependencies before create/run and register outputs before later phases."""
        if getattr(self,"retention_enabled",False):
            return self.resource_request({"operation":"retention_pin","image":image,"job_id":job_id})
    def preflight_runtime_mounts(self,job,previous,publication_id=None):
        """Check exact proposed source mounts as runtime users, without state, sockets or activation."""
        selected=publication_id or job["job_id"];uuid.UUID(selected);root=ASSET_ROOT/"releases"/selected
        manifest=release.verify_publication(root,selected,None if publication_id else job["inputs_sha256"])
        view=Path(CONFIG["state_root"])/job["job_id"]/"runtime-preflight-view"
        if view.is_symlink():raise ValueError("Runtime preflight view symlink")
        view.mkdir(mode=0o755,parents=True,exist_ok=True);view.chmod(0o755)
        for folder in (view/"releases",view/"releases"/selected,view/"artifacts"):
            if folder.is_symlink():raise ValueError("Runtime preflight mount placeholder symlink")
            folder.mkdir(mode=0o755,exist_ok=True);folder.chmod(0o755)
        pointer=view/"current"
        if pointer.is_symlink():
            if os.readlink(pointer)!="releases/"+selected:raise ValueError("Runtime preflight pointer changed")
        elif pointer.exists():raise ValueError("Runtime preflight pointer unavailable")
        else:pointer.symlink_to("releases/"+selected)
        program="""import json,os,pathlib,sys
root=pathlib.Path(sys.argv[1]).resolve(strict=True);counts={'files':0,'executables':0,'json_files':0}
def failed(error):raise error
for directory,dirs,files in os.walk(root,followlinks=False,onerror=failed):
 p=pathlib.Path(directory)
 if p.is_symlink()or not os.access(p,os.R_OK|os.X_OK):raise RuntimeError('Runtime directory unreadable')
 for name in dirs:
  if (p/name).is_symlink():raise RuntimeError('Runtime source symlink')
 for name in files:
  path=p/name
  if path.is_symlink()or not path.is_file():raise RuntimeError('Runtime file identity')
  with path.open('rb')as stream:
   parts=path.relative_to(root).parts
   runtime_json=parts[:2]==('v3','config')or(parts[:2]in(('v3','plugins'),('v3','abilities'))and name in {'plugin.json','component.json','catalog.json'})
   if path.suffix=='.json'and runtime_json:json.load(stream);counts['json_files']+=1
   else:stream.read(1)
  counts['files']+=1
  if path.stat().st_mode&0o111:
   if not os.access(path,os.X_OK):raise RuntimeError('Runtime executable inaccessible')
   counts['executables']+=1
# The mounted frozen source can be readable while the baked worker is not.
# Check exact image bytes as the worker identity before any runtime is stopped.
import hashlib
runtime_files=("sandbox.py",)
for name in runtime_files:
 path=pathlib.Path("/opt/v3")/name
 if path.is_symlink()or not path.is_file():raise RuntimeError("Baked runtime Python source identity")
 body=path.read_bytes();frozen=(root/"v3"/name).read_bytes()
 if hashlib.sha256(body).digest()!=hashlib.sha256(frozen).digest():raise RuntimeError("Baked runtime Python source differs from frozen candidate")
 compile(body,str(path),"exec")
counts["runtime_files"]=len(runtime_files)
print(json.dumps(counts))"""
        if job.get("compiler_runtime"):
            program+="""
import subprocess
marker=pathlib.Path("/usr/local/share/webagent/compiler-linker")
if marker.is_symlink()or not marker.is_file()or marker.stat().st_size!=5 or marker.read_bytes()!=b"mold\\n":raise RuntimeError("Baked compiler linker capability invalid")
for name in ("mold","ld.mold"):
 path=pathlib.Path("/usr/bin")/name
 if path.is_symlink()or not path.is_file()or hashlib.sha256(path.read_bytes()).hexdigest()!="MOLD_BINARY_HASH":raise RuntimeError("Baked compiler linker differs from verified compiler")
 if not subprocess.check_output([str(path),"--version"],text=True).startswith("mold 1.10.1 "):raise RuntimeError("Baked compiler linker cannot execute")
if "mold 1.10.1 "not in subprocess.check_output(["cc","-fuse-ld=mold","-Wl,--version","-x","c","/dev/null","-o","/tmp/mold-linker-probe"],stderr=subprocess.STDOUT,text=True):raise RuntimeError("Compiler driver does not select Mold")
""".replace("MOLD_BINARY_HASH",executor_module.MOLD_SHA256)
        images=job.get("images") if publication_id is None else {role:previous[role]["Image"]for role in ("api","loop")}
        if not images or set(images)!={"api","loop"}:raise ValueError("Runtime preflight requires both candidate images")
        results=[];plans=[]
        allowed={"/opt/v3/config","/opt/v3/ui","/opt/v3/abilities","/opt/v3/assets",
            }
        for role in ("api","loop"):
            proposed=release.release_mounts(previous[role]["HostConfig"],root,ASSET_ROOT);mounts=[]
            for item in proposed["Mounts"]:
                target=item.get("Target")
                if target not in allowed:continue
                if item.get("Type")!="bind"or item.get("ReadOnly")is not True:raise ValueError("Runtime code mount must be read-only")
                source=Path(item["Source"])
                if target=="/opt/v3/assets":source=view
                elif not source.resolve().is_relative_to(root.resolve()):raise ValueError("Runtime source mount outside exact publication")
                mounts.append((str(source),target))
            mounts.extend([(str(root),"/opt/v3/assets/releases/"+selected),(str(ASSET_ROOT/"artifacts"),"/opt/v3/assets/artifacts")])
            # Validators read live files relative to /code, as the consumers do from the checkout.
            mounts.append((str(root/"v3"),"/code"));plans.append({"role":role,"mounts":mounts})
            checks=[("application",CONFIG["app_uid"],CONFIG["app_gid"],images[role],"/usr/local/bin/webagent-v3",["--validate-assets=/opt/v3/assets/current/v3"])]
            if role=="api":
                checks.append(("worker_catalog",CONFIG["worker_uid"],CONFIG["worker_gid"],images[role],"/usr/local/bin/webagent-v3",["--validate-assets=/opt/v3/assets/current/v3"]))
                checks.append(("worker",CONFIG["worker_uid"],CONFIG["worker_gid"],images[role],"python3",["-I","-B","-c",program,"/opt/v3/assets/current"]))
            for identity,uid,gid,image,entry,arguments in checks:
                name="webagent-runtime-preflight-"+uuid.UUID(job["job_id"]).hex+"-"+uuid.uuid4().hex[:8]
                argv=["docker","run","--rm","--name",name,"--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges",
                    "--pids-limit","64","--memory","512m","--memory-swap","512m","--cpus","1","--user",str(uid)+":"+str(gid),"--tmpfs","/tmp:rw,size=64m,mode=1777"]
                for source,target in mounts:argv.extend(["--mount","type=bind,src="+source+",dst="+target+",readonly"])
                try:output=self.command([*argv,"--entrypoint",entry,image,*arguments],timeout=60)
                finally:subprocess.run(["docker","rm","-f",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=15)
                value=json.loads(output)
                if identity in {"application","worker_catalog"}and not isinstance(value.get("catalog_version"),str):raise ValueError("Candidate runtime catalog validator unavailable")
                if identity=="worker"and(not value.get("files")or value.get("runtime_files")!=1):raise ValueError("Worker runtime source unreadable or incomplete")
                results.append({"role":role,"identity":identity,"uid":uid,"gid":gid,"status":"passed"})
        release.verify_publication(root,selected,manifest["candidate_sha256"])
        if publication_id and self.current_asset_id()!=publication_id:raise ValueError("Published source changed during runtime preflight")
        for role,name in zip(("api","loop"),TARGETS):
            current=self.inspect(name)
            if current["Id"]!=previous[role]["Id"]or current["Image"]!=previous[role]["Image"]:raise ValueError("Runtime changed during preflight")
        proof={"status":"passed","publication_id":selected,"source_sha256":manifest["candidate_sha256"],"images":images,
            "mounts_sha256":hashlib.sha256(canonical(plans)).hexdigest(),"checks":results}
        job["runtime_preflight"]=proof;getattr(self,"resource_progress",lambda _:None)(job)
        return proof

    def preflight_deploy_images(self,images,job_id):
        """Recheck both immutable outputs immediately before stopping either consumer."""
        if not isinstance(images,dict)or set(images)!={"api","loop"}or any(not isinstance(image,str)or not re.fullmatch(r"sha256:[a-f0-9]{64}",image)for image in images.values())or not isinstance(job_id,str)or not re.fullmatch(r"[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}",job_id):
            raise ValueError("Exact deployment image pair and job required")
        for role in ("api","loop"):
            actual=self.command(["docker","image","inspect","--format","{{.Id}}",images[role]],timeout=10,private_raw=True).strip()
            if actual!=images[role]:raise ValueError("Prepared deployment image unavailable")
        for role in ("api","loop"):self.retain_image(images[role],job_id)
        return dict(images)

    def cleanup_status(self):
        """Expose aggregate cleanup telemetry without other tasks' artifact identities."""
        if not getattr(self,"retention_enabled",False):return None
        result=self.resource_request({"operation":"retention_status"});last=result.get("last_cleanup",{})
        return {"free_bytes":result.get("free_bytes"),"usage_percent":last.get("usage_percent"),"removed_count":len(last.get("removed",[])),"protected_count":last.get("protected_count",len(last.get("protected",[]))),"target_reached":last.get("target_reached"),"deferred":last.get("deferred")}
    def disk_admission(self,name,job,phase,profile):
        """Reserve disk before a phase; caller-owned waits remain cancellable and visible."""
        if not getattr(self,"retention_enabled",False):return {"admitted":True}
        return self.resource_request({"operation":"disk_admit","container":name,"phase":phase,"profile":profile})
    def measure_disk_output(self,name,output):
        """Measure only the phase output footprint; bounded traversal never touches application state."""
        if not getattr(self,"retention_enabled",False):return
        total=0;count=0;deadline=time.monotonic()+1
        for parent,dirs,files in os.walk(output,followlinks=False):
            dirs[:]=[d for d in dirs if not (Path(parent)/d).is_symlink()]
            for entry in files:
                count+=1
                if count>50000 or time.monotonic()>deadline:return
                p=Path(parent)/entry
                if not p.is_symlink():total+=p.stat().st_blocks*512
        self.disk_finish(name,total)
    def disk_finish(self,name,measured_bytes=0):
        """Release exact phase demand; output footprints conservatively calibrate the same recipe."""
        if getattr(self,"retention_enabled",False):return self.resource_request({"operation":"disk_finish","container":name,"measured_bytes":measured_bytes})
    def command(self, argv, stdin=None, timeout=3600, output_file=None, private_raw=False):
        # Explicit arguments only; the model never supplies argv. Environment
        # has no application tokens, cookies or provider credentials.
        argv=label_job_container(list(argv),getattr(self.job_context,"job",None))
        if getattr(self,"retention_enabled",False)and len(argv)>2 and argv[:2]in (["docker","create"],["docker","run"]):
            image=next((a for a in argv[2:]if isinstance(a,str)and(re.fullmatch(r"sha256:[a-f0-9]{64}",a)or "@sha256:"in a)),None)
            if image:
                job=getattr(self.job_context,"job",None)or{};self.retain_image(image,job.get("job_id"))
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": CONFIG["service_home"], "LANG": "C.UTF-8"}
        with subprocess.Popen(argv, cwd=self.source, env=env, stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True) as proc:
            output = bytearray()
            first_error = None
            observer = None
            scope = getattr(self.job_context, "observation_scope", None)
            job = getattr(self.job_context, "job", None)
            if scope and job and not private_raw and output_file is None:
                observer = CommandObservation(self, job, scope, proc.pid)
            def observe(method, *args, **kwargs):
                if observer is not None:
                    try:
                        getattr(observer, method)(*args, **kwargs)
                    except Exception:
                        # Telemetry failure is explicit, content-free and observational.
                        job.setdefault("execution_observation", {})["reporting"] = "unavailable"
            def retain(text):
                nonlocal first_error
                output.extend(text.encode("utf-8"))
                if len(output) > MAX_LOG:
                    # Observed job commands (every check) trim here; keep the first diagnostic first.
                    if first_error is None:
                        first_error = first_diagnostic(bytes(output[:-MAX_LOG]))
                    del output[:-MAX_LOG]
            output_parser = CommandOutput(self.secrets, retain) if observer is not None else None
            outcome = "interrupted"
            observe("flush")
            def feed():
                try:
                    if stdin is not None:
                        if hasattr(stdin,"read"):shutil.copyfileobj(stdin,proc.stdin,1024*1024)
                        else:proc.stdin.write(stdin)
                        proc.stdin.close()
                except (BrokenPipeError, OSError):
                    pass
            writer = threading.Thread(target=feed, daemon=True)
            writer.start()
            deadline = time.monotonic() + timeout
            import select
            try:
                while True:
                    job = getattr(self.job_context, "job", None)
                    event = getattr(self.job_context, "event", None)
                    if self.cancel.is_set() or (event is not None and event.is_set()
                                                and not job.get("effects_started")):
                        error = PermissionError("host job stop requested; reconcile any interrupted effects")
                        # Private Docker inspection may contain values not yet
                        # learned by the scrubber. Never publish partial raw data.
                        error.log = "" if private_raw else scrub(bytes(output).decode("utf-8", "replace"), self.secrets)
                        raise error
                    phase=getattr(self.job_context,"phase_container",None)
                    paused=self.resources.elapsed_pause(phase)if phase and hasattr(self,"resources")else 0
                    if time.monotonic() > deadline+paused:
                        error=TimeoutError("fixed build task timeout")
                        error.log=""if private_raw else scrub(bytes(output).decode("utf-8","replace"),self.secrets)
                        # Name the last test started: Rust `test name ... ` or unittest -v `test_x (mod.Class.test_x) ... `.
                        last=[a or b for a,b in re.findall(r"(?m)^(?:test (\S+)|test\w* \((\S+?)\)) \.\.\. ",error.log[-MAX_LOG:])]
                        hint=("; use check=test with test_filter for a focused test, or finish to run the full release suite"
                              if job and job.get("operation")=="check" and job.get("check_task")=="test"
                              and not job.get("test_filter") else "")
                        error.args=("fixed build task timeout after %ds%s%s%s"%(timeout+paused,
                            "; stage "+str(job.get("phase"))if job and job.get("phase")else"",
                            "; last test reported: "+last[-1]if last else"; no test reported yet",hint),)
                        raise error
                    observe("flush")
                    if select.select([proc.stdout], [], [], .2)[0]:
                        data = os.read(proc.stdout.fileno(), 65536)
                        if not data:
                            break
                        if output_file is not None:
                            output_file.write(data)
                        else:
                            if private_raw:
                                output.extend(data)
                                if len(output) > MAX_LOG:
                                    raise ValueError("private inspect exceeds bound")
                            elif output_parser is not None:
                                output_parser.feed(data)
                                observe("feed", data)
                            else:
                                output.extend(data)
                                if len(output) > MAX_LOG:
                                    # The first compiler or clippy diagnostic usually comes before the warnings
                                    # that push it out of the kept tail; keep it for the failure line.
                                    if first_error is None:
                                        first_error = first_diagnostic(bytes(output[:-MAX_LOG]))
                                    del output[:-MAX_LOG]
                    elif proc.poll() is not None:
                        continue
                if output_parser is not None:
                    output_parser.feed(final=True)
                code = proc.wait(timeout=5)
                outcome = "failed" if code else "completed"
                writer.join(timeout=5)
                text = scrub(bytes(output).decode("utf-8", "replace"), self.secrets)
                if code:
                    lead = first_error + "\n" if first_error and first_error not in text else ""
                    error = RuntimeError("fixed private command failed" if private_raw else "fixed command failed: " + lead + text)
                    error.exit_code = code
                    raise error
                return bytes(output).decode("utf-8", "strict") if private_raw else text
            except TimeoutError:
                outcome = "timed_out"
                raise
            except PermissionError:
                outcome = "cancelled"
                raise
            finally:
                event = getattr(self.job_context, "event", None)
                job = getattr(self.job_context, "job", None)
                stopping = self.cancel.is_set() or (event is not None and event.is_set() and not job.get("effects_started"))
                if proc.poll() is None or stopping:
                    try:
                        os.killpg(proc.pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        pass
                    # The leader may exit on TERM while descendants survive.
                    # Reap the entire original group, never a shared runner PID.
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    proc.wait()
                observe("flush", final=True, outcome=outcome)

    def ensure_workspace(self,workspace):
        # Caller identity and SID are already validated; paths/UIDs never come from arguments.
        with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as connection:
            connection.settimeout(10);connection.connect(self.snapshot_socket)
            connection.sendall(canonical({"workspace":workspace})+b"\n")
            def receive(count):
                data=bytearray()
                while len(data)<count:
                    part=connection.recv(count-len(data))
                    if not part:raise ValueError("Workspace helper disconnected")
                    data.extend(part)
                return bytes(data)
            size=struct.unpack("!Q",receive(8))[0]
            if not 0<size<=256:raise PermissionError("Workspace initialization rejected")
            result=json.loads(receive(size))
            if result.get("workspace")!=workspace:raise PermissionError("Workspace helper scope changed")
            return result

    def resource_request(self,args):
        """Only the protected service peer can control an exact registered build container."""
        args=dict(args)
        if args.get("operation") not in {"stats","initialize","identity","memory_policy","retention_pin","disk_admit","disk_finish","retention_status"}:
            with self.resources.lock:
                row=self.resources.rows.get(args.get("container"))
                if not row or not row.get("container_id"):raise PermissionError("Registered compiler identity required")
                args["expected_id"]=row["container_id"]
        connection=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM);connection.settimeout(15 if args.get("operation")in {"retention_pin","disk_admit","disk_finish","retention_status"}else 6)
        try:
            connection.connect(str(Path(CONFIG["runtime_root"])/"resource.sock"));connection.sendall(canonical(args)+b"\n")
            raw=bytearray()
            while not raw.endswith(b"\n")and len(raw)<65536:
                part=connection.recv(65536-len(raw))
                if not part:raise RuntimeError("Protected resource helper unavailable")
                raw.extend(part)
            result=json.loads(raw)
            if result.get("status")!="success":
                raise RuntimeError(f"Protected resource operation {args.get('operation')} failed: {str(result.get('reason') or 'no reason given')[:240]}")
            return result["output"]
        finally:connection.close()
    def cleanup_phase(self,name):
        """Cancel/remove only the exact compiler container registered by this executor."""
        with self.resources.lock:
            row=self.resources.rows.get(name);identity=row.get("container_id")if row else None
        if row is None:raise PermissionError("Unregistered compiler cleanup denied")
        if not identity:
            recovered=self.resource_request({"operation":"identity","container":name})
            if recovered.get("missing"):return
            identity=recovered.get("container_id")
            if not identity or not re.fullmatch(r"[a-f0-9]{64}",identity):raise PermissionError("Compiler recovery identity unavailable")
            with self.resources.condition:self.resources.rows[name]["container_id"]=identity;self.resources.persist()
        if not re.fullmatch(r"[a-f0-9]{64}",identity):raise PermissionError("Compiler cleanup identity unavailable")
        connection=DockerHTTP("localhost",timeout=10)
        try:
            connection.request("GET","/containers/"+name+"/json");response=connection.getresponse();body=response.read(1024*1024)
            if response.status==404:return
            if response.status!=200:raise RuntimeError("Compiler cleanup unavailable")
            value=json.loads(body);labels=value.get("Config",{}).get("Labels",{})
            if value["Id"]!=identity or labels.get("webagent.scheduler.instance")!=CONFIG["instance"]:
                raise PermissionError("Compiler cleanup identity changed")
        finally:connection.close()
        connection=DockerHTTP("localhost",timeout=30)
        try:
            connection.request("DELETE","/containers/"+identity+"?force=true&v=true");response=connection.getresponse();response.read(4096)
            if response.status not in {204,404}:raise RuntimeError("Compiler removal unconfirmed")
        finally:connection.close()
    execution_application_blob=staticmethod(lambda blob:release.archive({n:v for n,v in release.entries(blob,context_digest).items()if not release.inspection_path(n)},context_digest))
    execution_entries=staticmethod(lambda blob:release.entries(blob,context_digest))
    execution_source_digest_blob=staticmethod(lambda blob:context_digest(blob)[0])
    execution_source_digest=staticmethod(lambda root:context_digest(release.snapshot(root,CONTEXT,context_digest))[0])

    def snapshot(self, inspection=False):
        # Helper path is service configuration, never a tool argument. It must
        # be root-owned and immutable to the development source identity.
        if self.snapshot_socket:
            conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            conn.settimeout(60)
            try:
                conn.connect(self.snapshot_socket)
                conn.sendall(b'{"inspection":true}\n' if inspection else b"{}\n")
                def receive(count):
                    data = bytearray()
                    while len(data) < count:
                        part = conn.recv(min(count-len(data), 1024*1024))
                        if not part:
                            raise ValueError("protected snapshot helper unavailable")
                        data.extend(part)
                    return bytes(data)
                size = struct.unpack("!Q", receive(8))[0]
                if not 0 < size <= (MAX_TASK_CONTEXT if inspection else MAX_CONTEXT):
                    raise ValueError("protected snapshot size rejected")
                blob = receive(size)
                context_digest(blob)
                return blob
            finally:
                conn.close()
        if inspection:
            raise ValueError("inspection requires protected snapshot socket")
        if self.snapshot_helper:
            helper = Path(self.snapshot_helper)
            info = helper.stat()
            if info.st_uid != 0 or info.st_mode & 0o022:
                raise ValueError("snapshot helper must be protected root-owned code")
            argv = ["sudo", "-n", str(helper)]
        else:
            argv = ["sudo", "-n", "tar", "--exclude=__pycache__", "--exclude=*.pyc", "--exclude=*.pyo", *("--exclude=" + p for p in release.INSTALLED_PACKAGES), "-cf", "-", *[n for n in CONTEXT if n not in OPTIONAL_CONTEXT or os.path.lexists(n)]]
        class BoundedContext(io.BytesIO):
            def write(self, data):
                if self.tell() + len(data) > MAX_CONTEXT:
                    raise ValueError("build context exceeds bound")
                return super().write(data)
        result = BoundedContext()
        self.command(argv, timeout=60, output_file=result)
        blob = result.getvalue()
        context_digest(blob)
        return blob

    def promote_checkout(self, before, after, changed, base=None, skipped=None):
        count = release.promote_checkout(self.source, before, after, changed, context_digest, standalone=True, base_blob=base, skipped=skipped)
        job = getattr(self.job_context, "job", None) or {}
        try:
            journal_authorship("release", [(p.removeprefix("v3/"), None, False) for p in changed if p not in (skipped or ())],
                               {"job_id": job.get("job_id"), "task_id": job.get("task_id")})
        except OSError:
            print("Authorship journal unavailable for a promotion", flush=True)
        try:
            # New live files must be readable by the app at once, not at the next maintenance pass.
            release.expose_live(self.source, release.live_patterns(release.entries(after, context_digest)))
        except (OSError, ValueError):
            pass
        return count

    def promote_settings(self, before, after, settings, base, job_id):
        """Write a release's changed live settings files (config/<module>/*.json) into the checkout while the
        old containers are stopped and before the new ones start: the app reads the checkout copy first, so
        promoting them after the start left a changed value unused until the next release (max_connected
        384, 11-27). The bytes they replace are saved first so a rollback can put them back. Same checks as
        the final promotion (an edit since the task began stops it); that promotion then finds them done."""
        folder = Path(CONFIG["state_root"]) / "execution" / job_id
        folder.mkdir(parents=True, exist_ok=True)
        saved = {}
        for name in settings:
            path = self.source / name.removeprefix("v3/")
            if path.is_file() and not path.is_symlink():
                info = path.stat()
                saved[name] = {"body": base64.b64encode(path.read_bytes()).decode(), "mode": info.st_mode & 0o777,
                               "uid": info.st_uid, "gid": info.st_gid}
            else:
                saved[name] = None
        promoted = {name: base64.b64encode(body).decode() for name, (_mode, body) in release.entries(after, context_digest).items() if name in settings}
        replace_bytes(folder / "settings-before.json", json.dumps({"before": saved, "promoted": promoted}, sort_keys=True).encode(), 0o600)
        count = release.promote_checkout(self.source, before, after, settings, context_digest, standalone=True, base_blob=base)
        with contextlib.suppress(OSError, ValueError):
            release.expose_live(self.source, release.live_patterns(release.entries(after, context_digest)))
        return count

    def restore_settings(self, job_id):
        """Put back the settings files promote_settings replaced, but only where the checkout still holds the
        promoted bytes (a later edit is never overwritten). Returns the restored names."""
        record = self._settings_record(job_id)
        restored = []
        for name in self.promoted_settings_left(job_id):
            before = record["before"][name]
            target = self.source / name.removeprefix("v3/")
            if before is None:
                target.unlink(missing_ok=True)
            else:
                # Same mode, and owner and group where this account may set them (the app writes these files too).
                replace_bytes(target, base64.b64decode(before["body"]), before["mode"], (before["uid"], before["gid"]))
            restored.append(name)
        if restored:
            with contextlib.suppress(OSError, ValueError):
                release.expose_live(self.source, release.live_patterns({release.LIVE_MANIFEST: (0o644, (self.source / "live-files.json").read_bytes())}))
        return restored

    def _settings_record(self, job_id):
        path = Path(CONFIG["state_root"]) / "execution" / job_id / "settings-before.json"
        return json.loads(path.read_text()) if path.is_file() else {"before": {}, "promoted": {}}

    def promoted_settings_left(self, job_id):
        """Settings files that still hold exactly the bytes promote_settings wrote for this job."""
        record, left = self._settings_record(job_id), []
        for name, promoted in record["promoted"].items():
            target = self.source / name.removeprefix("v3/")
            current = target.read_bytes() if target.is_file() and not target.is_symlink() else None
            if current == base64.b64decode(promoted):
                left.append(name)
        return left

    def promote_live_ui(self, before, after, changed, base=None):
        # The app deliberately serves the checkout in live-editing mode.
        # Once this release is active/healthy, promote only conflict-free UI
        # before checking served bytes. Final full promotion stays checked.
        # Live settings moved to config/ (2026-11-20); the old place stays a fallback.
        settings = next((p for p in (self.source / "config/webapp/app-settings.json",
                                     self.source / "crates/modules/webapp/app-settings.json") if p.exists()),
                        self.source / "config/webapp/app-settings.json")
        try:
            enabled = json.loads(settings.read_text())["development"]["live_ui_editing"] is True
        except (OSError, ValueError, KeyError, TypeError):
            enabled = False
        if enabled:
            self.promote_checkout(before, after, [p for p in changed if p.startswith(UI_SOURCE_PREFIXES)], base)
        return enabled

    def checkout_matches(self, blob, changed):
        return release.checkout_matches(self.source, blob, changed, context_digest, standalone=True)

    def promotion_preview(self, before, after, changed, base=None):
        """promote_checkout's checks without writing: raises the ValueError a promotion would hit (uncertain check)."""
        return release.promote_checkout(self.source, before, after, changed, context_digest, standalone=True,
                                        base_blob=base, dry_run=True)

    def readable_assets(self,destination):
        # Only allowlisted, frozen source/index artifacts cross into application
        # containers. Private task inspection snapshots are never published here.
        paths=[destination,*destination.rglob("*")]
        # Validate the whole source-only tree before changing any permission bits.
        for path in paths:
            if path.is_symlink():raise PermissionError("Published asset symlink forbidden")
            if release.inspection_path(path.relative_to(destination).as_posix()):
                raise PermissionError("Private inspection data cannot be published")
            if not path.is_dir() and not path.is_file():raise PermissionError("Published asset is not regular source")
        for path in paths:
            if path.is_dir():path.chmod(0o755)
            # Any execute bit means executable for every runtime identity, as Git's 100755 does.
            else:path.chmod(0o555 if path.stat().st_mode&0o111 else 0o444)

    def stage_assets(self, blob, job_id, *, asset_root=None, base_release_id=None):
        engine_outputs=self.build_engine_artifacts(job_id,source_root=Path((getattr(self.job_context,"job",None)or{}).get("release_root",ASSET_ROOT/"releases"/job_id)))
        destination = release.stage_assets(Path(asset_root)if asset_root is not None else ASSET_ROOT, job_id, blob, context_digest)
        engine_components.seal(destination,engine_outputs,ASSET_ROOT)
        monitoring_outputs=monitoring_component.build(self,job_id,Path((getattr(self.job_context,"job",None)or{}).get("release_root",destination)),STATE,ASSET_ROOT,executor_module,scheduler_module)
        monitoring_component.seal(destination,monitoring_outputs,ASSET_ROOT)
        if base_release_id is None:engine_components.seal_catalog(destination,job_id,ASSET_ROOT)
        else:engine_components.seal_catalog(destination,job_id,ASSET_ROOT,base_release_id=base_release_id)
        self.readable_assets(destination)
        release.write_source_receipt(destination,job_id,context_digest(blob)[0])
        return destination

    def index_command(self,arguments,timeout=120,kind="ui_test",traces=False):
        """Run UI tests in a measured, attributable, bounded container.

        With traces, return (output, fixture read traces or None); traces need the measured container."""
        resources=getattr(self,"resources",None)
        job=getattr(self.job_context,"job",None)
        if not CONFIG.get("scheduler",{}).get("component_indexing",False)or resources is None or not resources.enabled or not job:
            result=self.command(arguments,timeout=timeout)
            return (result,None)if traces else result
        if arguments[:3]!=["docker","run","--rm"]or arguments.count("--entrypoint")!=1:raise ValueError("Fixed index container recipe required")
        entry=arguments.index("--entrypoint")
        if kind!="ui_test"or arguments[entry+1]!="node":raise ValueError("Fixed protected verification recipe required")
        phase="ui_test"
        image=arguments[entry+2];program=arguments[entry+3:]
        name="webagent-build-"+CONFIG["instance"]+"-"+uuid.UUID(job["job_id"]).hex+"-"+phase+"-"+uuid.uuid4().hex[:8]
        profile=kind+":"+hashlib.sha256((Path(CONFIG["service_dir"])/"ui_policy.py").read_bytes()).hexdigest()+":"+image
        # Resource admission and execution have separate bounded budgets. Queue
        # contention must not silently consume the fixture's execution allowance.
        resources.enter(name,job,phase,profile,kind,timeout=timeout)
        deadline=time.monotonic()+timeout
        identity=None;success=False;oom=False
        try:
            create=["docker","create","--name",name,"--cgroup-parent","webagent-build-"+CONFIG["instance"]+".slice",
                "--label","webagent.scheduler.instance="+CONFIG["instance"],"--label","webagent.scheduler.job="+uuid.UUID(job["job_id"]).hex,
                "--label","webagent.scheduler.phase="+phase,"--memory-swap","1g",*arguments[3:entry],"--entrypoint","sleep",image,"infinity"]
            self.command(create,timeout=30,private_raw=True)
            value=self.resource_request({"operation":"identity","container":name})
            candidate=value.get("container_id")
            if not isinstance(candidate,str)or not re.fullmatch(r"[a-f0-9]{64}",candidate)or value.get("state")!="created"or value.get("phase")!=phase:raise ValueError("Index container identity invalid")
            identity=candidate
            self.command(["docker","start",name],timeout=30)
            resources.attached(name,identity);self.job_context.phase_container=name
            # Observed output marks progress per finished test, so a slow run never reads as stalled.
            # Only the pre-publication run: early runs overlap a compile that owns the job's observation.
            outer=getattr(self.job_context,"observation_scope",None)
            if job.get("phase")=="frontend_tests":
                self.job_context.observation_scope={"phase":phase,"recipe":profile,"kind":kind,"target":"ui-fixtures"}
            try:
                result=self.command(["docker","exec",name,arguments[entry+1],*program],timeout=max(1,deadline-time.monotonic()))
            finally:
                self.job_context.observation_scope=outer
            counters=self.resource_request({"operation":"stats","container":name})
            with resources.lock:resources.rows[name]["metrics"]=counters
            oom=counters.get("oom_kills",0)>0 or counters.get("oom_events",0)>0
            if oom:raise RuntimeError("UI tests exceeded memory budget")
            recorded=None
            if traces:
                # A missing or unreadable trace only forgoes traced reuse.
                try:recorded=self.command(["docker","exec",name,"node","-e",READ_UI_TRACES],timeout=30,private_raw=True)
                except Exception:recorded=None
            success=True;return (result,recorded)if traces else result
        finally:
            self.job_context.phase_container=None
            self.executor.finish_phase(name,identity,success and not oom)

    def plugin_artifact_verified(self,artifact,entry,key):
        """Reuse a compiler result only when its immutable input key and stored output digest agree."""
        binary=artifact/entry;receipt=artifact/"compiler-receipt.json"
        if artifact.is_symlink()or binary.is_symlink()or receipt.is_symlink():raise ValueError("Plugin cache identity invalid")
        if not binary.exists()and not receipt.exists():return False
        if not binary.is_file()or not receipt.is_file():raise ValueError("Plugin cache incomplete; reconcile immutable artifact before retry")
        if binary.is_symlink()or receipt.is_symlink()or binary.stat().st_nlink!=1 or binary.stat().st_size>32*1024*1024:
            raise ValueError("Plugin cache identity invalid")
        if receipt.stat().st_nlink!=1 or receipt.stat().st_size>65536:raise ValueError("Plugin cache receipt identity or bound invalid")
        value=json.loads(receipt.read_bytes())
        if not isinstance(value,dict):raise ValueError("Plugin cache receipt object required")
        recipe=value.get("recipe");legacy=executor_module.RUST+":release:locked:offline:debug0"
        mold=isinstance(recipe,str)and re.fullmatch(re.escape(executor_module.PLUGIN_COMPILER_RECIPE)+r":sha256:[a-f0-9]{64}:native-release:locked:offline",recipe)is not None
        expected={"input_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"recipe":recipe}
        if mold:
            comment=value.get("linker_comment")
            if not isinstance(comment,str)or len(comment)>32768 or not re.search(r"\bmold 1\.10\.1\b",comment):raise ValueError("Plugin Mold linker proof invalid")
            expected["linker_comment"]=comment
        if recipe!=legacy and not mold or value!=expected:
            raise ValueError("Plugin cache output differs from verified compilation")
        return value

    @contextlib.contextmanager
    def plugin_build_lock(self,key):
        """Serialize one artifact key while unrelated package builds retain independent execution."""
        folder=STATE/"plugin-build-locks";folder.mkdir(mode=0o700,parents=True,exist_ok=True)
        fd=os.open(folder/key,os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW,0o600)
        try:
            deadline=time.monotonic()+3600
            while True:
                try:fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB);break
                except BlockingIOError:
                    job=getattr(self.job_context,"job",None);event=getattr(self.job_context,"event",None)
                    if self.cancel.is_set()or(event is not None and event.is_set())or(job and(job.get("revoked")or job.get("lease_until",0)<=time.time())):
                        raise PermissionError("Artifact admission cancelled")
                    if time.monotonic()>deadline:raise TimeoutError("Artifact lock timeout")
                    time.sleep(.1)
            yield
        finally:os.close(fd)

    def build_engine_artifacts(self,job_id,source_root=None):
        """Use the registered service recipe and seal only publication generations."""
        self.inspect_api_name=TARGETS[0]
        root=ASSET_ROOT/"releases"/job_id if source_root is None else Path(source_root)
        if source_root is not None and (root/engine_components.ROOT/engine_components.ID/"component.json").exists():
            active=getattr(self.job_context,"job",None)
            if not active or active["job_id"]!=job_id or root!=Path(active["release_root"])or root.resolve()!=root:raise ValueError("Owned frozen engine compiler source required")
        return engine_components.build(self,job_id,root,STATE,ASSET_ROOT,executor_module,scheduler_module)

    def build_ability_artifacts(self,job_id,source_root=None):
        """Compile fixed declared inputs before publication; revalidation reuses verified immutable artifacts."""
        root=ASSET_ROOT/"releases"/job_id if source_root is None else Path(source_root)
        if source_root is not None:
            active=getattr(self.job_context,"job",None)
            if not active or active["job_id"]!=job_id or root!=Path(active["release_root"])or root.resolve()!=root:
                raise ValueError("Owned frozen compiler source required")
        outputs=[]
        for declaration in sorted(ability_tree(root).glob("*/*/plugin.json")):
            manifest=json.loads(declaration.read_bytes())
            if manifest.get("dispatch")!="isolated"or manifest.get("build",{}).get("toolchain")!="rust-1.99":continue
            package=declaration.parent;build=manifest["build"];entry=manifest.get("entrypoint")
            if manifest.get("runtime")!="executable"or not isinstance(entry,str)or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}",entry)or build.get("dependencies")!=[]or build.get("flags")!=[]:
                raise ValueError("Unsupported standalone Rust build contract")
            names=build.get("inputs")
            if not isinstance(names,list)or len(names)>1024 or not {"Cargo.toml","Cargo.lock"}<=set(names)or len(names)!=len(set(names)):raise ValueError("Locked declared Rust inputs required")
            inputs={}
            for name in names:
                if not isinstance(name,str)or not re.fullmatch(r"[A-Za-z0-9_./-]+",name)or any(p in ("",".","..")for p in name.split("/")):raise ValueError("Unsafe build input")
                path=package/name
                if path.is_symlink()or not path.is_file()or path.stat().st_size>16*1024*1024:raise ValueError("Invalid build input")
                inputs[name]=hashlib.sha256(path.read_bytes()).hexdigest()
            for source in package.rglob("*.rs"):
                # native/, tools/ and tests/ hold the ability's in-app tool code and tests (compiled
                # into the engine); only declared inputs enter the plugin builder, so they never compile here.
                if source.relative_to(package).parts[0]in("native","tools","tests"):continue
                if str(source.relative_to(package))not in inputs:raise ValueError("Undeclared Rust source")
                text=source.read_text()
                for match in re.finditer(r"include(?:_str|_bytes)?!\s*\(\s*([^)]+)\)",text):
                    raw=match[1].strip()
                    if not re.fullmatch(r'"[^"]+"',raw):raise ValueError("Dynamic compile include is not supported")
                    include=(source.parent/raw[1:-1]).resolve()
                    if not include.is_relative_to(package)or str(include.relative_to(package))not in inputs:raise ValueError("Undeclared compile include")
            # Runtime assets belong to the bundle generation, not executable compilation.
            compile_build={k:v for k,v in build.items()if k!="assets"}
            key=hashlib.sha256(canonical({"build":compile_build,"entrypoint":entry,"inputs":inputs})).hexdigest()
            legacy_key=hashlib.sha256(canonical({"build":build,"entrypoint":entry,"inputs":inputs})).hexdigest()
            with self.plugin_build_lock(key):
                artifact=ASSET_ROOT/"artifacts"/key;binary=artifact/entry
                proof=self.plugin_artifact_verified(artifact,entry,key)
                if proof:
                    outputs.append({"package":manifest["id"],"build_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"reused":True,"compiler_recipe":proof["recipe"],"linker":"mold"if"linker_comment"in proof else"legacy-default"});continue
                legacy=ASSET_ROOT/"artifacts"/legacy_key/entry
                proof=self.plugin_artifact_verified(legacy.parent,entry,legacy_key)
                if proof:
                    artifact.mkdir(parents=True,exist_ok=True);temporary=artifact/("."+entry+".new")
                    shutil.copyfile(legacy,temporary);temporary.chmod(0o555);os.replace(temporary,binary)
                    scheduler_module.Scheduler.write_record(artifact/"compiler-receipt.json",{**proof,"input_key":key})
                    outputs.append({"package":package.name,"build_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"reused":True,"migrated_from":legacy_key,"compiler_recipe":proof["recipe"],"linker":"mold"if"linker_comment"in proof else"legacy-default"})
                    continue
                cache=STATE/"plugin-builds"/key;cache.mkdir(parents=True,exist_ok=True)
                # Only the declared application package enters the builder. No credentials,
                # state, workspaces, control sockets or network enter compilation.
                source=cache/"source";source.mkdir(exist_ok=True)
                for name in names:
                    target=source/name;target.parent.mkdir(parents=True,exist_ok=True);target.write_bytes((package/name).read_bytes())
                controlled=getattr(getattr(self,"resources",None),"enabled",False)
                if controlled:
                    active=getattr(self.job_context,"job",None)
                    if active is None or active["job_id"]!=job_id:raise ValueError("Owned attributable plugin job required")
                    # Reuse only registry bytes bound to a completed engine compiler receipt.
                    self.executor.dependencies(active,source,cache,prepare=True)
                    registry={"hashes":self.executor.artifact_hashes(cache/"cargo/registry")}
                    self.executor.phase(active,"plugin_test","plugin",source,cache,
                        ["cargo","test","--locked","--offline","--","--test-threads=1"],
                        "plugin:rust1.90:"+manifest["id"]+":tests",600)
                    self.executor.phase(active,"plugin_compile","plugin",source,cache,
                        ["cargo","build","--release","--locked","--offline","--bin",entry],
                        "plugin:rust1.90:"+manifest["id"],600)
                    linker_comment=self.executor.phase(active,"engine_metadata","dependency",source,cache,
                        ["readelf","-p",".comment","/output/target/release/"+entry],
                        "plugin:rust1.90:"+manifest["id"]+":mold-proof",60)
                    if self.executor.artifact_hashes(cache/"cargo/registry")!=registry["hashes"]:
                        raise ValueError("Native compilation changed verified dependency registry")
                else:
                    self.command(["docker","run","--rm","--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges",
                        "--user",str(CONFIG["service_uid"])+":"+str(CONFIG["service_gid"]),"--pids-limit","128","--memory","2g","--cpus","1",
                        "--tmpfs","/tmp:rw,size=128m,mode=1777","--mount","type=bind,src="+str(source)+",dst=/package,readonly",
                        "--mount","type=bind,src="+str(cache)+",dst=/output","-w","/package",
                        "-e","CARGO_HOME=/output/cargo","-e","CARGO_TARGET_DIR=/output/target","-e","CARGO_BUILD_JOBS=3","-e","CARGO_PROFILE_RELEASE_DEBUG=0","-e","RUSTFLAGS="+executor_module.RUSTFLAGS,
                        self.compiler_runtime()["image"],
                        "cargo","build","--release","--locked","--offline","--bin",entry],timeout=600)
                    linker_comment=self.command(["docker","run","--rm","--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges",
                        "--user",str(CONFIG["service_uid"])+":"+str(CONFIG["service_gid"]),"--pids-limit","128","--memory","2g","--cpus","1",
                        "--mount","type=bind,src="+str(cache)+",dst=/output,readonly","--entrypoint","readelf",
                        self.compiler_runtime()["image"],"-p",".comment","/output/target/release/"+entry],timeout=60)
                if len(linker_comment)>32768 or not re.search(r"\bmold 1\.10\.1\b",linker_comment):raise ValueError("New native executable lacks Mold linker proof")
                if any(hashlib.sha256((source/name).read_bytes()).hexdigest()!=inputs[name]for name in names):
                    raise ValueError("Plugin build inputs changed")
                output=cache/"target/release"/entry
                if output.is_symlink()or not output.is_file()or output.stat().st_size>32*1024*1024:raise ValueError("Invalid plugin artifact")
                artifact.mkdir(parents=True,exist_ok=True);temporary=artifact/("."+entry+".new")
                shutil.copyfile(output,temporary);temporary.chmod(0o555);os.replace(temporary,binary)
                scheduler_module.Scheduler.write_record(artifact/"compiler-receipt.json",{"input_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"recipe":self.executor.plugin_compiler_recipe()+":native-release:locked:offline","linker_comment":linker_comment})
                outputs.append({"package":manifest["id"],"build_key":key,"artifact_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"reused":False,"compiler_recipe":self.executor.plugin_compiler_recipe()+":native-release:locked:offline","linker":"mold"})
        return outputs

    # Run selected fixtures in an isolated measured browser worker; reuse exact evidence. Config: build-service/scheduler-defaults.json -> ui_test_image, component_indexing.
    def retain_ui_test_runtime(self,image,recipe_hash):
        """Keep the reviewed test image available without application mounts or browser work."""
        if not re.fullmatch(r"sha256:[a-f0-9]{64}",image)or not re.fullmatch(r"[a-f0-9]{64}",recipe_hash):raise ValueError("Pinned UI runtime identity required")
        actual=self.command(["docker","image","inspect","--format","{{.Id}}",image],timeout=10,private_raw=True).strip()
        if not re.fullmatch(r"sha256:[a-f0-9]{64}",actual):raise ValueError("UI runtime image unavailable")
        name="webagent-"+CONFIG["instance"]+"-ui-test-retain-"+hashlib.sha256(canonical([actual,recipe_hash])).hexdigest()[:16]
        labels={"webagent.retention.instance":CONFIG["instance"],"webagent.retention.kind":"ui-test-runtime","webagent.retention.image":actual,"webagent.retention.recipe":recipe_hash}
        def inspect_holder():
            """Inspect only this host-derived holder; application inspection stays confined."""
            values=json.loads(self.command(["docker","inspect",name],timeout=30,private_raw=True))
            if not isinstance(values,list)or len(values)!=1 or not isinstance(values[0],dict):raise ValueError("UI runtime holder inspection invalid")
            return values[0]
        reused=True
        try:value=inspect_holder()
        except RuntimeError:
            pins=self.command(["docker","ps","-a","--no-trunc","--filter","label=webagent.retention.instance="+CONFIG["instance"],"--filter","label=webagent.retention.kind=ui-test-runtime","--format","{{.ID}}"],timeout=10,private_raw=True).split()
            if len(pins)>=2 or any(not re.fullmatch(r"[a-f0-9]{64}",p)for p in pins):raise ValueError("Retire an unused prior UI runtime holder before retaining a third version")
            reused=False
            args=["docker","create","--name",name,"--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--restart","unless-stopped","--memory","32m","--memory-swap","32m","--cpus","0.01","--pids-limit","8","--user",str(CONFIG["app_uid"])+":"+str(CONFIG["app_gid"])]
            for key,entry in labels.items():args.extend(["--label",key+"="+entry])
            self.command([*args,"--entrypoint","sleep",actual,"infinity"],timeout=30,private_raw=True);value=inspect_holder()
        policy=value.get("HostConfig",{});settings=value.get("Config",{})
        if(value.get("Image")!=actual or any(settings.get("Labels",{}).get(k)!=v for k,v in labels.items())or value.get("Mounts")or settings.get("Entrypoint")!=["sleep"]or settings.get("Cmd")!=["infinity"]or settings.get("User")!=str(CONFIG["app_uid"])+":"+str(CONFIG["app_gid"])or settings.get("Healthcheck")or policy.get("NetworkMode")!="none"or not policy.get("ReadonlyRootfs")or policy.get("Privileged")or policy.get("CapAdd")or policy.get("CapDrop")!=["ALL"]or not any(s in {"no-new-privileges","no-new-privileges:true"}for s in policy.get("SecurityOpt",[]))or policy.get("PortBindings")or policy.get("PublishAllPorts")or policy.get("Memory")!=33554432 or policy.get("MemorySwap")!=33554432 or policy.get("NanoCpus")!=10000000 or policy.get("PidsLimit")!=8 or policy.get("RestartPolicy",{}).get("Name")!="unless-stopped"):
            raise ValueError("UI runtime retention identity or budget changed")
        if value.get("State",{}).get("Status")in {"created","exited"}:
            self.command(["docker","start",name],timeout=30,private_raw=True);value=inspect_holder()
        if value.get("State",{}).get("Status")!="running"or value.get("State",{}).get("Pid",0)<=0:raise ValueError("UI runtime retention lease is not running")
        return {"container":name,"container_id":value["Id"],"image":actual,"recipe_sha256":recipe_hash,"reused":reused,"memory_max":33554432,"swap_max":0,"cpu_limit":0.01,"pids_limit":8}

    def prepare_ui_test_runtime(self,job):
        """Build only the fixed protected ancillary test recipe in the measured packager."""
        recipe=Path(CONFIG["service_dir"])/"ui-test.Dockerfile"
        if recipe.is_symlink()or not recipe.is_file():raise ValueError("Protected UI verification recipe unavailable")
        body=recipe.read_bytes();root=STATE/"checks"/job["job_id"]/"ui-test-runtime"
        root.mkdir(mode=0o700,parents=True,exist_ok=False);(root/"Dockerfile").write_bytes(body)
        image_file=root/"image.id";tag="webagent-v3-ui-tests:"+job["job_id"]
        # Pulling the fixed packager image does not compile application source.
        self.command(["docker","pull",executor_module.BUILDKIT],timeout=180)
        with self.executor.packager(job,"generic")as builder:
            self.command(["docker","buildx","build","--builder",builder,"--load","--progress","plain","--tag",tag,"--iidfile",str(image_file),str(root)],timeout=600)
        image=image_file.read_text().strip()
        if not re.fullmatch(r"sha256:[a-f0-9]{64}",image):raise ValueError("UI test image identity invalid")
        if recipe.read_bytes()!=body:raise ValueError("Protected UI test recipe changed")
        result={"image":image,"recipe_sha256":hashlib.sha256(body).hexdigest(),"application_images_changed":False}
        # Only the host's explicit operator job requests a durable availability lease.
        if job.get("retain_ui_runtime"):
            result["retention_pin"]=self.retain_ui_test_runtime(image,result["recipe_sha256"])
            result["image"]=result["retention_pin"]["image"]
        return result

    @staticmethod
    def ui_test_timeout(tests):
        """Bound the serial aggregate by selected fixture count, retaining every required fixture."""
        return min(900,max(300,45*len(tests)))

    @staticmethod
    def ui_test_record(store,key):
        """A broker-written passed fixture record for this exact reuse key, or None."""
        path=store/(key+".json")
        if store.is_symlink()or path.is_symlink()or not path.is_file()or path.stat().st_size>4096:return None
        try:value=json.loads(path.read_bytes())
        except (OSError,ValueError):return None
        if value.get("reuse_key")!=key or value.get("status")!="passed"or not isinstance(value.get("verified_job_id"),str):return None
        os.utime(path)
        return value

    @staticmethod
    def record_ui_test(store,key,test,job_id,verified_at):
        """Publish one verified fixture pass atomically; keep the most recent records only."""
        if store.is_symlink():raise ValueError("UI test evidence store symlink")
        store.mkdir(mode=0o700,parents=True,exist_ok=True)
        temporary=store/(key+".tmp-"+uuid.uuid4().hex)
        temporary.write_text(json.dumps({"reuse_key":key,"test":test,"status":"passed","verified_job_id":job_id,"verified_at":verified_at},sort_keys=True))
        os.replace(temporary,store/(key+".json"))
        for old in sorted(store.glob("*.json"),key=lambda p:p.stat().st_mtime)[:-UI_TEST_EVIDENCE_KEEP]:old.unlink(missing_ok=True)

    @staticmethod
    def ui_trace_inventory(root,paths,folders):
        """Bytes of each traced candidate path ('missing' when absent) and each listed folder's names.

        None when a path is unsafe to judge (a symlink or outside the UI trees): no traced reuse then."""
        if len(paths)+len(folders)>20000:return None
        files={};names={}
        for rel in sorted(paths):
            if not rel.startswith(("v3/ui/","v3/web/","ui/"))or ".."in Path(rel).parts:return None
            path=root/rel
            if any(part.is_symlink()for part in (path,*path.parents)if root in part.parents):return None
            files[rel]=hashlib.sha256(path.read_bytes()).hexdigest()if path.is_file()else"folder"if path.is_dir()else"missing"
        for rel in sorted(folders):
            if not rel.startswith(("v3/ui/","v3/web/","ui/"))or ".."in Path(rel).parts:return None
            path=root/rel
            if path.is_symlink():return None
            names[rel]=sorted(os.listdir(path))if path.is_dir()else None
        return {"files":files,"folders":names}

    @staticmethod
    def ui_trace_record(store,key):
        """A broker-written traced pass for this exact fixture key, or None."""
        path=store/(key+".json")
        if store.is_symlink()or path.is_symlink()or not path.is_file()or path.stat().st_size>UI_TRACE_LIMIT:return None
        try:value=json.loads(path.read_bytes())
        except (OSError,ValueError):return None
        if value.get("trace_key")!=key or value.get("status")!="passed"or not isinstance(value.get("inventory"),dict):return None
        return value

    @staticmethod
    def record_ui_trace(store,key,test,job_id,verified_at,inventory):
        """Publish one traced fixture pass atomically; keep the most recent records only."""
        body=json.dumps({"trace_key":key,"test":test,"status":"passed","verified_job_id":job_id,"verified_at":verified_at,"inventory":inventory},sort_keys=True)
        if len(body)>UI_TRACE_LIMIT:return
        if store.is_symlink():raise ValueError("UI test trace store symlink")
        store.mkdir(mode=0o700,parents=True,exist_ok=True)
        temporary=store/(key+".tmp-"+uuid.uuid4().hex)
        temporary.write_text(body)
        os.replace(temporary,store/(key+".json"))
        for old in sorted(store.glob("*.json"),key=lambda p:p.stat().st_mtime)[:-UI_TEST_EVIDENCE_KEEP]:old.unlink(missing_ok=True)

    def validate_selected_tests(self,job_id,root,evidence):
        """Execute dependency-selected frontend fixtures in one isolated browser-capable worker."""
        tests=evidence["tests"]
        names=evidence.get("test_names")or[];waivers=evidence.get("ui_waivers")or[]
        image=CONFIG.get("scheduler",{}).get("ui_test_image")
        recipe="node:experimental-vm-modules:test-concurrency=1:network-none:ui-trees-v1"
        import inspect
        recipe_sha256=hashlib.sha256(inspect.getsource(Runner.validate_selected_tests).encode()).hexdigest()
        environment={"uid":CONFIG["app_uid"],"gid":CONFIG["app_gid"]}
        job=getattr(self.job_context,"job",None)
        previous=(job or {}).get("ui_test_evidence",{})
        prior=previous.get("fixtures",{}) if previous.get("status")=="passed" else {}
        fixtures={};pending=[];reused=[];store=STATE/"ui-test-evidence";trace_store=STATE/"ui-test-traces"
        probe=(job or {}).get("check_source")=="published"
        tracer_sha256=hashlib.sha256(UI_TRACER.encode()).hexdigest()
        def trace_key(test):
            return hashlib.sha256(canonical({"test":test,"image":image,"recipe":recipe,"recipe_sha256":recipe_sha256,
                "environment":environment,"tracer_sha256":tracer_sha256,"policy_sha256":evidence.get("policy_sha256")})).hexdigest()
        def traced_pass(test):
            # A fixture whose reads the static graph cannot bound is reused only while every
            # file its last passing run read (and every folder it listed) is byte-identical.
            record=Runner.ui_trace_record(trace_store,trace_key(test))
            if not record:return None
            inventory=record["inventory"]
            current=Runner.ui_trace_inventory(Path(root),set(inventory.get("files",{})),set(inventory.get("folders",{})))
            return record if current==inventory else None
        for test in tests:
            proof=evidence.get("test_inputs",{}).get(test)
            dependency=proof["sha256"] if proof else evidence["sha256"]
            binding=hashlib.sha256(canonical({"dependencies":dependency,"runtime_images":evidence.get("runtime_images",{}),"image":image,"recipe":recipe,"recipe_sha256":recipe_sha256,"environment":environment,"test":test})).hexdigest()
            # Cross-release reuse leaves out runtime images: the fixture container sees only
            # the UI trees, and even an unresolved fixture's proof covers exactly those trees.
            reuse_key=(hashlib.sha256(canonical({"dependencies":dependency,"image":image,"recipe":recipe,"recipe_sha256":recipe_sha256,"environment":environment,"test":test})).hexdigest()
                if proof else None)
            saved=prior.get(test,{})
            stored=None if probe else (Runner.ui_test_record(store,reuse_key)if reuse_key else None)
            if probe:
                # Published-source probes prove "new tests fail/pass on live code" and must never
                # satisfy or poison release evidence.
                fixtures[test]={"binding":binding,"reuse_key":None,"status":"pending","reused":False,"conservative":True,"probe":True};pending.append(test)
            elif names:
                # A name-filtered run proves only the named tests: no reuse either way.
                fixtures[test]={"binding":binding,"reuse_key":None,"status":"pending","reused":False,"conservative":True};pending.append(test)
            elif saved.get("status")=="passed" and saved.get("binding")==binding:
                fixtures[test]={**saved,"reused":True};reused.append(test)
            elif stored:
                fixtures[test]={"binding":binding,"reuse_key":reuse_key,"status":"passed","reused":True,"reused_from":stored["verified_job_id"],
                    "verified_job_id":stored["verified_job_id"],"verified_at":stored["verified_at"],"conservative":False};reused.append(test)
            elif proof and proof.get("conservative")and(traced:=traced_pass(test)):
                fixtures[test]={"binding":binding,"reuse_key":reuse_key,"status":"passed","reused":True,"reused_from":traced["verified_job_id"],
                    "verified_job_id":traced["verified_job_id"],"verified_at":traced["verified_at"],"conservative":False,"traced":True};reused.append(test)
            else:
                fixtures[test]={"binding":binding,"reuse_key":reuse_key,"status":"pending","reused":False,"conservative":proof.get("conservative",True)if proof else True}
                pending.append(test)
        if tests:
            if not isinstance(image,str)or not re.fullmatch(r"sha256:[a-f0-9]{64}",image):raise ValueError("Protected pinned UI test runtime required")
            if len(tests)>256 or len(set(tests))!=len(tests)or any(not p.startswith(UI_SOURCE_PREFIXES)or ".."in Path(p).parts or not(root/p).is_file()for p in tests):raise ValueError("Bounded selected frontend fixtures required")
        waived_failed=set()
        if pending:
            # The container sees only the candidate's UI trees: fixture results cannot
            # depend on backend sources, which lets fixtures reuse evidence across
            # backend-only releases.
            # Copy, unstamp and open the UI trees (release.ui_test_mount); a broker install trial runs the same code.
            mount=release.ui_test_mount(root,STATE/"ui-test-mounts",UI_TRACER)
            try:
                try:reply=self.index_command(release.ui_test_command(mount,image,CONFIG["app_uid"],CONFIG["app_gid"],names,pending),
                    timeout=self.ui_test_timeout(pending),kind="ui_test",traces=True)
                except RuntimeError as error:
                    failed=ui_publication_module.failing_tests(str(error))
                    waived_ids={(w["test"],w["name"])for w in waivers}
                    if not failed or any(f not in waived_ids for f in failed):raise
                    waived_failed=set(failed);reply=None
            finally:
                shutil.rmtree(mount,ignore_errors=True)
            recorded=reply[1]if isinstance(reply,tuple)and len(reply)==2 else None
            reads={}
            try:rows=json.loads(recorded)if recorded else[]
            except ValueError:rows=[]
            for row in rows if isinstance(rows,list)else[]:
                if not isinstance(row,dict)or row.get("unsafe")or not isinstance(row.get("test"),str):continue
                rel=lambda value:value.removeprefix("/candidate/")
                # Only the UI trees are mounted: any other /candidate path is absent in every run.
                mounted=lambda value:isinstance(value,str)and rel(value).startswith(("v3/ui/","v3/web/","ui/"))
                files,folders=reads.setdefault(rel(row["test"]),(set(),set()))
                files.update(rel(p)for p in row.get("touched",())if mounted(p))
                folders.update(rel(p)for p in row.get("listed",())if mounted(p))
            failed_files={f for f,_ in waived_failed}
            for test in pending:
                if probe or names or test in failed_files:
                    # Probe/partial/waived evidence is never recorded for reuse.
                    state="waived" if (not probe and test in failed_files and not names) else ("partial" if names else ("passed" if not (test in failed_files) else "waived"))
                    if probe:
                        state="waived" if test in failed_files else "passed"
                    fixtures[test].update(status=state,verified_job_id=job_id,verified_at=time.time());continue
                fixtures[test].update(status="passed",verified_job_id=job_id,verified_at=time.time())
                if fixtures[test].get("reuse_key"):Runner.record_ui_test(store,fixtures[test]["reuse_key"],test,job_id,fixtures[test]["verified_at"])
                proof=evidence.get("test_inputs",{}).get(test)
                # A browser pointed at file:// reads past the tracer, so such fixtures are never traced.
                direct=lambda rel:(Path(root)/rel).is_file()and re.search(rb"file://|pathToFileURL",(Path(root)/rel).read_bytes())
                if proof and test in reads and not any(direct(rel)for rel in {test,*proof.get("static_inputs",())}):
                    files,folders=reads[test]
                    inventory=Runner.ui_trace_inventory(Path(root),files|set(proof.get("static_inputs",()))|{test},folders)
                    if inventory:Runner.record_ui_trace(trace_store,trace_key(test),test,job_id,fixtures[test]["verified_at"],inventory)
        binding=hashlib.sha256(canonical({p:row["binding"]for p,row in fixtures.items()})).hexdigest()
        hit=waived_failed
        waived=[{**w,"outcome":"failed"if(w["test"],w["name"])in hit else"passed"if w["test"]in pending else"not_run"}for w in waivers]
        status="not_applicable"if not tests else"passed_with_waivers"if hit else"passed"
        return {"binding":binding,"image":image,"recipe":recipe,"tests":tests,"status":status,
                "reused":bool(tests)and not pending,"reused_tests":reused,"executed_tests":pending,"fixtures":fixtures,
                "file_results":{test:row.get("status") for test,row in fixtures.items()},
                **({"waived":waived}if waived else{}),**({"test_names":names,"partial":True}if names else{}),**({"probe":True,"check_source":"published"}if probe else{})}

    def validate_ui(self, job_id, changed, *, root=None, baseline=False):
        """Validate complete candidate assets and registered packages against the owning runtime before activation.

        With baseline (asset-only plugin_deploy releases, which ship no Rust code) the live
        publication is mounted read-only as the app's --validate-baseline, so a tool schema
        edit the unchanged code could not follow is refused before activation."""
        root = Path(root)if root is not None else ASSET_ROOT / "releases" / job_id
        (ASSET_ROOT/"artifacts").mkdir(parents=True,exist_ok=True)
        active=getattr(getattr(self,"job_context",None),"job",None)
        # Compilation consumes the owned frozen source; the sealed staging tree is
        # validation input only and must not become a compiler authority bypass.
        compiler_root=Path(active["release_root"])if active and active.get("job_id")==job_id and active.get("release_root")else None
        artifacts=self.build_ability_artifacts(job_id,source_root=compiler_root)
        if active is not None:active["plugin_artifacts"]=artifacts
        manifest=root/release.LIVE_MANIFEST
        live=release.live_patterns({release.LIVE_MANIFEST:(0o644,manifest.read_bytes())})if manifest.is_file()else()
        # Live files take the app's own configuration validators, as a full release does.
        if any(name.startswith(ABILITY_ROOTS) or engine_component_source_path(name) or name.startswith("v3/config/") or release.is_live(name,live) or name=="v3/src/engine/tools/administrator-schemas.json" for name in changed):
            # A foundation release introduces the validator itself. Validate with
            # its already-tested candidate API image; hot updates use the retained consumer.
            image=(active["images"]["api"] if active is not None
                and active.get("operation")=="build_deploy" else self.inspect(TARGETS[0])["Image"])
            live_root=(ASSET_ROOT/"current"/"v3").resolve()if baseline and (ASSET_ROOT/"current"/"v3"/"abilities").is_dir()else None
            compare=(["--mount","type=bind,src="+str(live_root)+",dst=/baseline/v3,readonly"]if live_root else[])
            result=self.command(["docker","run","--rm","--network","none","--read-only",
                "--cap-drop","ALL","--security-opt","no-new-privileges",
                "--user",str(CONFIG["app_uid"])+":"+str(CONFIG["app_gid"]),
                "--pids-limit","64","--memory","256m","--tmpfs","/tmp:rw,size=64m,mode=1777",
                "--mount","type=bind,src="+str(root)+",dst=/candidate,readonly",
                "--mount","type=bind,src="+str(root/"v3")+",dst=/code,readonly",
                "--mount","type=bind,src="+str(ASSET_ROOT/"artifacts")+",dst=/opt/v3/assets/artifacts,readonly",*compare,
                "--entrypoint","/usr/local/bin/webagent-v3",image,"--validate-assets=/candidate/v3",
                *(["--validate-baseline=/baseline/v3"]if live_root else[])],timeout=30)
            receipt=json.loads(result)
            program=("import json,pathlib; root=pathlib.Path('/candidate/v3/abilities'); "
                "packages=[p for p in root.glob('*/*/plugin.json') if json.loads(p.read_bytes()).get('dispatch')=='isolated']; "
                "[(compile(source.read_bytes(),str(source),'exec')) for p in packages "
                "if json.loads(p.read_bytes()).get('runtime')=='python3' for source in p.parent.rglob('*.py')]; print('syntax valid')")
            self.command(["docker","run","--rm","--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges",
                "--user",str(CONFIG["worker_uid"])+":"+str(CONFIG["worker_gid"]),"--pids-limit","64","--memory","256m",
                "--tmpfs","/tmp:rw,size=64m,mode=1777","--mount","type=bind,src="+str(root)+",dst=/candidate,readonly",
                "--entrypoint","python3",image,"-I","-B","-c",program],timeout=30)
            if not isinstance(receipt.get("catalog_version"),str):raise ValueError("Installed catalog validator unavailable")
        for name in changed:
            if not name.startswith(UI_SOURCE_PREFIX):
                path=root/name
                if path.is_file()and path.suffix==".json":json.loads(path.read_text(encoding="utf-8"))
                continue
            path = root / name
            if not path.is_file():
                continue
            if name.endswith(".json"):
                json.loads(path.read_text(encoding="utf-8"))
            elif name.endswith(".js"):
                self.command(["node", "--check", str(path)], timeout=10)

    def current_asset_id(self):
        return release.current_asset_id(ASSET_ROOT)

    def activate_assets(self, job_id):
        return release.activate_assets(ASSET_ROOT, job_id)

    def ui_hot_swappable(self):
        api = self.inspect(TARGETS[0])
        mounts = api.get("Mounts") or []
        env = api.get("Config", {}).get("Env") or []
        return (any(item.get("Destination") == "/opt/v3/assets" and
                    item.get("Source") == str(ASSET_ROOT) and not item.get("RW")
                    for item in mounts) and
                "V3_UI_ROOT=/opt/v3/assets/current/v3/ui" in env)

    def core_compile_inputs(self):
        """Preserve normalized installed compiler inputs, including embedded documentation."""
        import posixpath
        try:
            raw=self.command(["docker","exec",TARGETS[0],"cat","/usr/local/lib/webagent/core-inputs.txt"],timeout=10,private_raw=True)
        except (RuntimeError,subprocess.TimeoutExpired):
            # Recovery must not depend on a healthy application process. Read only
            # the same immutable image's attestation, with no runtime state mounted.
            current=self.inspect(TARGETS[0]);image=current.get("Image");identity=current.get("Id")
            if not isinstance(image,str)or not re.fullmatch(r"sha256:[a-f0-9]{64}",image)or not isinstance(identity,str)or not re.fullmatch(r"[a-f0-9]{64}",identity):raise ValueError("Exact compiler-attestation image unavailable")
            name="webagent-compiler-manifest-"+uuid.uuid4().hex
            argv=["docker","run","--rm","--name",name,"--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--pids-limit","16","--memory","64m","--memory-swap","64m","--cpus","1","--user",str(CONFIG["app_uid"])+":"+str(CONFIG["app_gid"]),"--entrypoint","/bin/cat",image,"/usr/local/lib/webagent/core-inputs.txt"]
            try:raw=self.command(argv,timeout=10,private_raw=True)
            finally:subprocess.run(["docker","rm","-f",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=15)
            observed=self.inspect(TARGETS[0])
            if observed.get("Id")!=identity or observed.get("Image")!=image:raise ValueError("Compiler-attestation runtime changed")
        paths=set()
        for path in raw.splitlines():
            if path.startswith("/build/"):path=path[len("/build/"):]
            normalized=posixpath.normpath(path)
            if normalized.startswith(("src/","crates/","abilities/","plugins/","config/","docs/")):paths.add("v3/"+normalized)
        if "v3/src/main.rs"not in paths:raise ValueError("Installed compiler dependency manifest unavailable")
        return paths
    def plugin_hot_swappable(self):
        socket_path="/runtime/worker/tools.sock"
        for name in TARGETS:
            value=self.inspect(name)
            # With the worker container on (stream D4) the API reaches the worker on
            # WORKER_SOCKET, as its own V3_TOOL_SOCKET says; only the two known paths are used.
            if name==TARGETS[0] and "V3_TOOL_SOCKET="+WORKER_SOCKET in value.get("Config",{}).get("Env",[]):
                socket_path=WORKER_SOCKET
            if not any(m.get("Destination")=="/opt/v3/assets" and m.get("Source")==str(ASSET_ROOT)
                       and not m.get("RW") for m in value.get("Mounts",[])):
                return False
            if "V3_UI_ROOT=/opt/v3/assets/current/v3/ui" not in value.get("Config",{}).get("Env",[]):
                return False
        # Ask the installed worker contract, not a filename or source-byte guess.
        program=("import socket,json; s=socket.socket(socket.AF_UNIX); s.settimeout(10); "
            "s.connect('"+socket_path+"'); "
            "s.sendall(json.dumps({'version':2,'id':'plugin-protocol','name':'ability_plugins_protocol',"
            "'workspace':'"+LOCAL_WORKSPACE+"','arguments':{}}).encode()+bytes([10])); "
            "print(s.makefile('rb').readline(4096).decode())")
        # Since stream D1 the app reaches the worker's socket through the worker's group
        # (webagent-work); a release from before D1 still serves it to the app group.
        for user in (str(CONFIG["app_uid"])+":"+str(WORK_GID),str(CONFIG["app_uid"])):
            try:
                reply=json.loads(self.command(["docker","exec","--user",user,
                    TARGETS[0],"python3","-I","-B","-c",program],timeout=15,private_raw=True))
                if reply.get("version")==2 and reply.get("id")=="plugin-protocol" and reply.get("result")=={"status":"success","output":{"protocol":1,"catalog":1,"dispatch":1}}:
                    return True
            except (OSError,RuntimeError,ValueError):continue
        return False

    def boot_adoption(self):
        """Read the protected local boot host over its authenticated bounded Unix socket."""
        path=Path(CONFIG["install_root"]).parent/"boot-supervisor/ui.sock"
        if not path.exists():return None
        with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as peer:
            peer.settimeout(2);peer.connect(str(path))
            _,uid,_=struct.unpack("3i",peer.getsockopt(socket.SOL_SOCKET,socket.SO_PEERCRED,12))
            if uid!=0:raise ValueError("Boot authority peer changed")
            peer.sendall(b'{"operation":"status"}\n')
            raw=peer.makefile("rb").readline(65537)
        if len(raw)>65536 or not raw.endswith(b"\n"):raise ValueError("Boot adoption bounds")
        reply=json.loads(raw)
        if reply.get("status")!="success":raise ValueError("Boot adoption unavailable")
        value=reply["output"]
        if value.get("version")!=1 or value.get("mode")!="live":raise ValueError("Boot mode unavailable")
        expected=hashlib.sha256((Path(CONFIG["service_dir"])/"boot_host.py").read_bytes()).hexdigest()
        if value.get("host_sha256")!=expected or type(value.get("required"))is not bool:
            raise ValueError("Boot host adoption identity")
        if value["required"] and value.get("component_paused"):
            raise ValueError("Required boot service unavailable")
        return value

    def engine_execution_modes(self,expected_revision=None):
        """Read actual compiled execution modes from both protected engine adoption receipts."""
        program=("import json,pathlib; root=pathlib.Path('/state/publication'); "
            "print(json.dumps({r:json.loads((root/('engine-'+r+'.json')).read_text()) for r in ['api','loop']}))")
        value=json.loads(self.command(["docker","exec","--user",str(CONFIG["app_uid"]),TARGETS[0],"python3","-I","-B","-c",program],timeout=10,private_raw=True))
        if any(value.get(role,{}).get("mode")not in {"live","linked"}or(expected_revision is not None and value[role].get("revision")!=expected_revision)for role in ("api","loop")):
            raise ValueError("Actual engine execution mode or adoption unavailable")
        modes={role:value[role]["mode"]for role in ("api","loop")}
        boot=self.boot_adoption()
        if boot is not None:
            if expected_revision is not None and boot["revision"]!=expected_revision:raise ValueError("Boot adoption stale")
            modes["boot"]=boot["mode"]
        return modes
    def engine_hot_swappable(self):
        """Linked, missing or unknown modes require a coordinated core release, never service substitution."""
        try:return all(mode=="live"for mode in self.engine_execution_modes(self.current_asset_id()).values())
        except (OSError,ValueError,RuntimeError,KeyError):return False

    def verify_plugin_adoption(self,job_id):
        # A healthy shared server may queue readiness behind catalog work. Keep
        # each attempt bounded while allowing the protected consumer to respond.
        deadline=time.monotonic()+45
        program=("import json,pathlib; root=pathlib.Path('/state/publication'); "
                 "print(json.dumps({r:json.loads((root/(r+'.json')).read_text()) for r in ['api','loop']}))")
        while time.monotonic()<deadline:
            # Readiness acquires an API snapshot; the scheduler acquires the loop snapshot.
            connection=http.client.HTTPConnection({"0.0.0.0":"127.0.0.1","::":"::1"}.get(CONFIG["bind_address"],CONFIG["bind_address"]),CONFIG["port"],timeout=15)
            try:
                connection.request("GET","/health/ready");response=connection.getresponse();ready=json.loads(response.read(4096))
                receipt=json.loads(self.command(["docker","exec","--user",str(CONFIG["app_uid"]),TARGETS[0],"python3","-I","-B","-c",program],timeout=10,private_raw=True))
                if response.status==200 and all(receipt[r]["revision"]==job_id and receipt[r]["catalog_version"]==ready["catalog_version"] and receipt[r].get("engine_revision")==job_id for r in ("api","loop")):
                    boot=self.boot_adoption()
                    if boot is not None and boot["revision"]!=job_id:continue
                    result={r:{"revision":job_id,"catalog_version":ready["catalog_version"],"engine_revision":job_id}for r in ("api","loop")}
                    if boot is not None:result["boot"]={"revision":job_id,"engine_revision":job_id,"mode":boot["mode"],"component_paused":boot["component_paused"]}
                    return result
            except (OSError,RuntimeError,ValueError,KeyError):pass
            finally:connection.close()
            time.sleep(.25)
        raise RuntimeError("API and loop did not adopt the published catalog")
    @staticmethod
    def shell_matches(expected, body):
        """The app shell is the frozen index.html, optionally with one server-rendered SEO block.

        The block sits directly after the first </title>, as "</title>\\n" + block, and
        holds only <meta>/<link> tags and one closing JSON-LD script. Every other byte
        must equal the frozen file."""
        if body == expected:
            return True
        marker = expected.find(b"</title>")
        if marker < 0:
            return False
        head, tail = expected[:marker + 8] + b"\n", expected[marker + 8:]
        if not (body.startswith(head) and body.endswith(tail)) or len(body) - len(head) - len(tail) <= 0:
            return False
        block = body[len(head):len(body) - len(tail)]
        if len(block) > SEO_BLOCK_MAX or not block.startswith(b'<meta name="description"') or not block.endswith(b"</script>"):
            return False
        script = block.rfind(b'<script type="application/ld+json">')
        if script < 0 or b"<" in block[script + 35:-9]:
            return False
        tags = re.findall(rb"<\s*(/?)([A-Za-z!][A-Za-z0-9-]*)", block[:script])
        return all(slash == b"" and name.lower() in (b"meta", b"link") for slash, name in tags) and block.count(b"<script") == 1

    def commit_live(self, patterns, settle=10, now=None, released=None):
        """Commit settled in-place live-file edits as one commit; never stage or commit other paths.

        `released(path)` returns the published release's bytes (None when absent); a file that
        still matches its release was promoted by that release, and the release commit owns it,
        unless HEAD's copy came from an earlier live edit: then the file was restored to the
        release (a test's temporary value put back) and nothing else would commit it."""
        if not patterns:
            return None
        root = CONFIG["checkout_root"]
        git = ["git", "-C", root]
        specs = [":(glob)" + pattern.removeprefix("v3/") for pattern in patterns]
        with self.git_lock:
            raw = self.command([*git, "status", "--porcelain=v1", "-z", "--untracked-files=all", "--", *specs],
                               timeout=30, private_raw=True)
            rows = [(record[:2], record[3:]) for record in raw.split("\0") if len(record) > 3]
            rows = [(state, path) for state, path in rows if release.is_live("v3/" + path, patterns)]
            if released is not None:
                def current(path):
                    target = Path(root) / path
                    return target.read_bytes() if target.is_file() and not target.is_symlink() else None
                def live_committed(path):
                    subject = self.command([*git, "log", "-1", "--format=%s", "--", path], timeout=30)
                    return subject.startswith("Live config edit: ")
                rows = [(state, path) for state, path in rows
                        if current(path) != released(path) or live_committed(path)]
            if not rows:
                return None
            now = time.time() if now is None else now
            for _, path in rows:
                target = Path(root) / path
                # Wait for an editor or the app to finish; never follow a planted link.
                if target.is_symlink() or (target.exists() and now - target.stat().st_mtime < settle):
                    return None
            paths = sorted(path for _, path in rows)
            untracked = [path for state, path in rows if state == "??"]
            if untracked:
                self.command([*git, "add", "--intent-to-add", "--", *untracked], timeout=60)
            shown = ", ".join(paths[:3]) + (f" (+{len(paths) - 3} more)" if len(paths) > 3 else "")
            # --only commits these paths from the working tree and leaves any other staged work untouched.
            self.command([*git, "commit", "-q", "--only", "-m", "Live config edit: " + shown, "--", *paths], timeout=120)
            return self.command([*git, "rev-parse", "HEAD"], timeout=30).strip()

    def commit_release(self, paths, message):
        """Commit exactly a completed rebuild's released checkout paths; never another writer's staged work."""
        # Serialized with the live-file committer so neither sees the other's index state.
        with getattr(self, "git_lock", contextlib.nullcontext()):
            root = CONFIG["checkout_root"]
            git = ["git", "-C", root]
            if self.command([*git, "diff", "--cached", "--name-only"], timeout=30).strip():
                raise ValueError("Checkout has staged changes from another writer; rebuild commit skipped")
            # A released deletion of a file git never tracked has nothing to commit, and git refuses its pathspec.
            tracked = set(self.command([*git, "ls-files", "--", *paths], timeout=30).splitlines()) if paths else set()
            paths = [p for p in paths if p in tracked or os.path.lexists(os.path.join(root, p))]
            if paths:
                self.command([*git, "add", "--", *paths], timeout=60)
                if self.command([*git, "diff", "--cached", "--name-only", "--", *paths], timeout=30).strip():
                    self.command([*git, "commit", "-q", "-m", message, "--", *paths], timeout=120)
                else:
                    # Nothing new to commit (a retried closeout): name the commit that last committed these paths,
                    # not whatever another writer has made HEAD since.
                    last = self.command([*git, "log", "-1", "--format=%H", "--", *paths], timeout=30).strip()
                    if last:
                        return last
            return self.command([*git, "rev-parse", "HEAD"], timeout=30).strip()

    def verify_ui(self, changed=()):
        # A docs-only release (every changed path a docs/*.md page) changes nothing served, so
        # the served-UI check is skipped; the release's container health check still runs.
        if changed and all(name.startswith("v3/docs/") and name.endswith(".md") for name in changed):
            return
        # Static routes are public and must serve the exact selected bytes (administrator
        # pages excepted, below); the app shell may carry one bounded server-rendered SEO head block.
        # `/app` is the new shell, web/index.html; the old app stays a static file at /ui/index.html.
        paths = [("v3/web/index.html", "/app")]
        paths.extend((name, "/" + name[len("v3/"):])
                     for name in changed if name.startswith(UI_SOURCE_PREFIXES) and
                     name != "v3/web/index.html")
        for name, route in paths:
            expected_path = ASSET_ROOT / "current" / name
            expected = expected_path.read_bytes() if expected_path.is_file() else None
            # An app that just restarted can miss one request (12-18: a single 10 s timeout left a
            # release uncertain), so a timeout or refused connection is retried before it fails.
            for attempt in range(UI_VERIFY_ATTEMPTS):
                connection = http.client.HTTPConnection({"0.0.0.0":"127.0.0.1","::":"::1"}.get(CONFIG["bind_address"],CONFIG["bind_address"]), CONFIG["port"], timeout=10)
                try:
                    # Ask like a browser does, without "Accept-Encoding: identity": with it, tower-http
                    # ServeDir answers a missing "<folder>.<ext>" with the folder (200, empty body).
                    connection.putrequest("GET", quote(route, safe="/"), skip_accept_encoding=True)
                    connection.endheaders()
                    response = connection.getresponse()
                    body = response.read(16 * 1024 * 1024 + 1)
                    break
                except OSError:
                    if attempt + 1 >= UI_VERIFY_ATTEMPTS:
                        raise
                    time.sleep(UI_VERIFY_RETRY_SECONDS)
                finally:
                    connection.close()
            if expected is None and response.status == 404:
                continue
            # Administrator pages are served only to a signed-in administrator, so this
            # anonymous request must get the missing-file 404 (checks that gate too).
            if name.lower().startswith(ADMINISTRATOR_UI_PREFIXES):
                if response.status != 404:
                    raise RuntimeError("administrator UI file served without sign-in: " + name)
                continue
            matches = (Runner.shell_matches(expected, body) if route == "/app" and expected is not None
                       else body == expected)
            if response.status != 200 or not matches:
                raise RuntimeError("served UI does not match frozen asset release: " + name)

    def inspect(self, name):
        if name not in (*TARGETS, BROWSER, WORKER) and not any(re.fullmatch(re.escape(target)+r"-(?:pre|failed|candidate)-build-[0-9a-f-]{36}",name) for target in (*TARGETS, BROWSER, WORKER)):
            raise ValueError("container outside development target")
        value = json.loads(self.command(["docker", "inspect", name], timeout=30, private_raw=True))[0]
        self.secrets.extend(secret_env_values(value.get("Config", {}).get("Env") or []))
        return value

    def inspect_recovery(self,name):
        """Discover only fixed release names; a Docker error never means absent."""
        if name not in (*TARGETS, BROWSER, WORKER) and not any(re.fullmatch(re.escape(target)+r"-(?:pre|failed|candidate)-build-[0-9a-f-]{36}",name)for target in (*TARGETS, BROWSER, WORKER)):
            raise ValueError("Recovery container outside development target")
        identities=self.command(["docker","ps","--all","--no-trunc","--filter","name=^/"+name+"$","--format","{{.ID}}"],timeout=30).splitlines()
        if not identities:return None
        if len(identities)!=1 or not re.fullmatch(r"[a-f0-9]{64}",identities[0]):raise ValueError("Ambiguous recovery container")
        value=self.inspect(name)
        if value.get("Id")!=identities[0]or value.get("Name")!="/"+name:raise ValueError("Recovery container discovery changed")
        return value

    def check_space(self, minimum):
        free = shutil.disk_usage(self.source).free
        if free < minimum:
            raise ValueError(f"development build needs {minimum // (1024 ** 3)} GiB free; {free // (1024 ** 3)} GiB available")
        return free

    def prepare_build_space(self):
        # Honor the protected free-space floor here too. Individual phases still
        # reserve their additional measured/compiler/package demand separately.
        minimum = CONFIG.get("scheduler", {}).get("disk_min_free_bytes", MIN_SEQUENCE_FREE)
        return self.check_space(minimum)

    def cargo_task(self, source, check_dir, task, timeout):
        # Full Rust tests intentionally edit and restore their manifest-local
        # configuration. Supply a disposable application-only copy: neither
        # frozen task inputs nor inspection database backups are writable.
        image = self.compiler_runtime()["image"]
        command = ["cargo", "check", "--locked"] if task == "check" else ["cargo", "test", "--locked", "--", "--test-threads=1"]
        check_dir.mkdir(parents=True, exist_ok=True)
        scratch = None
        working = "/build/v3"
        if task == "test":
            scratch = check_dir / ("scratch-" + uuid.uuid4().hex)
            blob = release.snapshot(Path(source), CONTEXT, context_digest)
            release.extract(scratch, blob, context_digest)
            working = "/check/" + scratch.name + "/v3"
        source_mount = [] if task == "test" else [
            "--mount", "type=bind,src=" + str(source) + ",dst=/build,readonly"]
        try:
            return self.command(["docker", "run", "--rm", "--user", str(CONFIG["service_uid"])+":"+str(CONFIG["service_gid"]),
                                 *source_mount,
                                 "--mount", "type=bind,src=" + str(check_dir) + ",dst=/check",
                                 "-e", "CARGO_HOME=/check/cargo", "-e", "CARGO_TARGET_DIR=/check/target",
                                 "-e", "CARGO_BUILD_JOBS=3", "-e", "RUSTFLAGS="+executor_module.RUSTFLAGS, "-w", working, image, *command],
                                timeout=timeout)
        finally:
            if scratch is not None:
                shutil.rmtree(scratch)

    @contextlib.contextmanager
    def workspace_volumes(self,base,selected):
        # Docker's local volume driver accepts pinned FD devices. Runc rejects
        # direct /proc FD bind sources; daemon-owned mountpoints retain the inode.
        created=[]
        with pinned_directory(base.parent,base.name,CONFIG["worker_uid"]) as writable, pinned_directory(selected.parent,selected.name,CONFIG["service_uid"]) as readonly:
            try:
                for device in (writable,readonly):
                    volume="webagent-workspace-pin-"+uuid.uuid4().hex
                    self.command(["docker","volume","create","--driver","local","--opt","type=none","--opt","device="+device,"--opt","o=bind",volume],timeout=30)
                    created.append(volume)
                yield tuple(created)
            finally:
                for volume in reversed(created):
                    subprocess.run(["docker","volume","rm",volume],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=30)

    def workspace_task(self,base,selected,image,name,args,job):
        with self.workspace_volumes(base,selected) as (base_mount,selected_mount):
            container="webagent-workspace-"+uuid.uuid4().hex
            spec=json.dumps({"name":name,"arguments":args,"workspace":base.name})
            argv=["docker","run","--rm","--name",container,"--network","none","--read-only","--cap-drop","ALL","--security-opt","no-new-privileges","--user",str(CONFIG["worker_uid"])+":"+str(CONFIG["app_gid"]),"--pids-limit","128","--memory","1g","--cpus","1","--tmpfs","/tmp:rw,size=64m,mode=1777","--tmpfs","/run:rw,size=16m,mode=1777","--mount","type=volume,src="+base_mount+",dst=/workspaces/"+base.name+",volume-nocopy","--mount","type=volume,src="+selected_mount+",dst=/opt/v3/assets/releases/"+selected.name+",readonly,volume-nocopy","--mount","type=bind,src="+str(self.source_config["service_dir"])+",dst=/opt/v3/build-service,readonly","--env","V3_CODE_TEMPLATE=/opt/v3/assets/releases/"+selected.name+"/v3","--env","V3_BUILD_EXECUTOR=1","--entrypoint","python3",image,"-I","/opt/v3/build-service/workspace_executor.py",spec]
            finished=threading.Event()
            def guard():
                while not finished.wait(.5):
                    if job.get("revoked") or job["lease_until"]<=time.time() or self.cancel.is_set():
                        subprocess.run(["docker","stop","--time","2",container],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=10)
                        return
            watcher=threading.Thread(target=guard,daemon=True);watcher.start()
            try:return json.loads(self.command(argv,timeout=650,private_raw=True))
            finally:
                finished.set();watcher.join(timeout=12)
                subprocess.run(["docker","rm","-f",container],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=10)
    def build(self, blob, job_id, role):
        if hasattr(self,"resources")and self.resources.enabled:
            job=getattr(self.job_context,"job",None)
            if not job or job["job_id"]!=job_id:raise PermissionError("Bound compiler job required")
            # Source merged while the job waited: drop images built from the older source and rebuild from this one.
            receipts=job.get("image_receipts")or{}
            if any(row.get("source_sha256")!=image_reuse_module.digest(blob)for row in receipts.values()):
                job.pop("image_receipts",None);job.pop("images",None);job.pop("packaging_resume",None)
                job["stale_images_rebuilt"]=job.get("stale_images_rebuilt",0)+1
            if job.get("image_receipts",{}).get(role):
                image=image_reuse_module.reuse(self,job,blob,role)
                self.retain_image(image,job_id)
                return image,"Verified existing "+role+" image reused; no packaging or package download.\n"
            if job.get("legacy_image_proof"):
                cache=getattr(self,"package_cache",None)
                if cache is None or not cache.enabled:raise ValueError("Verified dependency cache required before legacy image recovery")
                prior=cache.broker.jobs[job["legacy_image_proof"]["source_job_id"]]
                proof=image_reuse_module.legacy_pair(self,prior,blob)
                if proof!=job["legacy_image_proof"]:raise ValueError("Legacy image evidence changed")
                self.retain_image(proof["images"][role],job_id)
                return proof["images"][role],"Verified prior "+role+" image and compiler receipt reused; no packaging or package download.\n"
            preflight=self.executor.preflight_packaging(job,blob)
            preflight["recipe"]=image_reuse_module.recipe_receipt(self)
            self.resource_progress(job)
            # The API build also packages the loop image when it has none yet, so both image
            # builds share one BuildKit daemon; build(blob,job_id,"loop") then reuses it.
            roles=[role]+(["loop"]if role=="api"and not job.get("image_receipts",{}).get("loop")else[])
            if job.get("packaging_resume"):
                artifacts=image_reuse_module.packaging_artifacts(self,job,blob)
                tests=self.executor.finished("Verified frozen compiler artifacts reused for packaging; compilation and tests were not repeated.\n")
            else:
                # Retained tests replayed, or on a dev compile the test half still running, run beside
                # packaging; nothing is recorded until they pass (the receipts below wait for tests.result()).
                artifacts,tests=self.executor.engine(job,blob,lambda root,data:release.extract(root,data,context_digest),lambda data:context_digest(data)[0],defer_tests=True)
            self.resource_progress(job)
            failure=None
            try:built=self._package_roles(job,blob,artifacts,roles)
            except BaseException as error:failure=error
            compiler_log=tests.result()
            # Tests passed: a packaging failure still leaves a resumable compiler checkpoint.
            job["compiler_checkpoint"]={"source_sha256":image_reuse_module.digest(blob),"compiler_receipt_sha256":image_reuse_module.source_receipt(self,job,blob),"recipe":image_reuse_module.recipe_receipt(self)}
            if failure is not None:raise failure
            for name,(image,package_log,context_sha256) in built.items():
                self.retain_image(image,job_id)
                job.setdefault("image_receipts",{})[name]=image_reuse_module.record(self,job,blob,name,image,context_sha256)
                job.setdefault("images",{})[name]=image
            if role=="api":
                self._package_browser(job,blob,artifacts)
            self.resource_progress(job)
            return built[role][0],(compiler_log if role=="api"else"")+"".join(built[name][1]for name in roles)
        tag = TARGETS[1 if role=="loop" else 0]+":job-"+job_id
        log = self.command(["docker", "buildx", "build", "--builder", "default", "--load",
                            "--progress=plain", "--target", role, "-f", "v3/Dockerfile",
                            "-t", tag, "-"], stdin=blob)
        image = self.command(["docker", "image", "inspect", "--format", "{{.Id}}", tag], timeout=30).strip()
        if not re.fullmatch(r"sha256:[0-9a-f]{64}", image):
            raise ValueError("invalid image identity")
        self.retain_image(image,job_id)
        return image, log

    def _package_browser(self,job,blob,artifacts):
        """Stream D6: the browser container's own image (Dockerfile stage `browser`), packaged after
        the release's api and loop images from the same verified artifacts. It is a follower image,
        never one of the release's `images`: a failure is recorded in `follower_images_error` and
        the browser container keeps following the API image, as before."""
        cache=getattr(self,"package_cache",None)
        if cache is None or not cache.enabled:return
        try:
            dockerfile=release.entries(blob,context_digest)["v3/Dockerfile"][1].decode()
            if "browser" not in packaging_cache_module.stages(dockerfile):return
            image=self._package_roles(job,blob,artifacts,["browser"])["browser"][0]
            self.retain_image(image,job["job_id"])
            job.setdefault("follower_images",{})["browser"]=image
            job.pop("follower_images_error",None)
        except Exception as error:
            job["follower_images_error"]=scrub(str(error),self.secrets)[:300]

    def _package_roles(self,job,blob,artifacts,roles):
        """Package each role's context, then build every image concurrently on one BuildKit daemon.

        Returns {role: (image, log, context_sha256)}; the context archives are always removed."""
        job_id=job["job_id"];contexts={}
        cache=getattr(self,"package_cache",None)
        transform=packaging_cache_module.package_dockerfile if cache is not None and cache.enabled else None
        try:
            if cache is not None and cache.enabled:
                cache.ready(blob)
                self.job_context.source_blob=blob
            for role in roles:
                path=Path(CONFIG["state_root"])/"execution"/job_id/("package-"+role+".tar")
                path.parent.mkdir(parents=True,exist_ok=True)
                if path.exists():raise ValueError("Packaging context requires reconciliation")
                contexts[role]=path
                with host_phase(job,"packaging_"+role):
                    self.executor.package(blob,artifacts,lambda data:release.entries(data,context_digest),role=role,destination=path,recipe_transform=transform)
            images=self._build_packaged(contexts,job_id)
            digests={}
            for role,path in contexts.items():
                with path.open("rb") as stream:digests[role]=hashlib.file_digest(stream,"sha256").hexdigest()
            return {role:(*images[role],digests[role])for role in roles}
        finally:
            for path in contexts.values():path.unlink(missing_ok=True)

    # Both role images copy from the same lazily loaded OCI dependency context (`voice`, 821 MB, read
    # from the local layout in dependency-cache/bases through the client's BuildKit session). Built at
    # the same time, BuildKit merged that read between the two builds; when the build owning the
    # session ended first, the other's read stopped part-way (jobs 7fb55d77, 7d35b1ea, a1f7a2a9,
    # f156476b, 5a16e190) and left a partial download in the persistent cache volume, which every later
    # read then failed to resume ("unsupported offset"). So the roles build one after another, partial
    # downloads are cleared before the first build, and a role that still loses its session is built
    # once more after clearing them.
    BUILDKIT_SESSION_LOST=("no active session","the client connection is closing","error reading from server","unsupported offset")
    BUILDKIT_INGEST="/var/lib/buildkit/runc-overlayfs/content/ingest"

    def _clear_buildkit_ingests(self,builder,job):
        """Remove partial downloads from this daemon's cache volume. Safe before or between builds: the
        packager owns the volume exclusively and no build is running, so none is in use."""
        count=self.command(["docker","exec",builder,"sh","-c",'d='+self.BUILDKIT_INGEST+'; n=$(ls -A "$d" 2>/dev/null | wc -l); rm -rf "$d"/* 2>/dev/null; echo "$n"'],timeout=60).strip()
        job.setdefault("package_ingests_cleared",[]).append(int(count)if count.isdigit()else count[-40:])

    def _build_packaged(self,contexts,job_id):
        """Package already verified artifacts; BuildKit does not execute Cargo in this context.

        contexts maps role to its packaging archive; the roles build one after another on one daemon,
        which alone may own the persistent package cache."""
        job=getattr(self.job_context,"job",None)
        if job is None or job["job_id"]!=job_id:raise ValueError("Owned packaging job required")
        cache=getattr(self,"package_cache",None)
        inputs=cache.package_inputs(job,self.job_context.source_blob) if cache is not None and cache.enabled else []
        def build(builder,role):
            tag="webagent-v3-"+role+"-"+job_id
            with host_phase(job,"image_build_"+role):
                with Path(contexts[role]).open("rb")as stream:
                    log=self.command(["docker","buildx","build","--builder",builder,"--load","--progress=plain","--target",role,"-f","v3/Dockerfile","-t",tag,*inputs,"-"],stdin=stream,timeout=3600)
                image=self.command(["docker","image","inspect","--format","{{.Id}}",tag],timeout=30).strip()
            if not re.fullmatch(r"sha256:[0-9a-f]{64}",image):raise ValueError("Image identity unavailable")
            return image,log
        # The daemon's profile names the API stage whenever it builds it (the larger image).
        with self.executor.packager(job,role="api"if "api"in contexts else next(iter(contexts)))as builder:
            self._clear_buildkit_ingests(builder,job)
            results={}
            for role in contexts:
                try:results[role]=build(builder,role)
                except Exception as error:
                    if not any(mark in str(error)for mark in self.BUILDKIT_SESSION_LOST):raise
                    self._clear_buildkit_ingests(builder,job)
                    image,log=build(builder,role)
                    results[role]=(image,"Rebuilt once: the first build lost its BuildKit session part-way through a dependency read.\n"+log)
        return results


    def export(self, images, destination):
        if any(not re.fullmatch(r"sha256:[0-9a-f]{64}", image) for image in images):
            raise ValueError("invalid rollback image")
        temporary = destination.with_name(".rollback-" + uuid.uuid4().hex + ".tar")
        try:
            self.command(["docker", "save", "-o", str(temporary), *images])
            os.chmod(temporary, 0o600)
            fd = os.open(temporary, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
            try:
                if not stat.S_ISREG(os.fstat(fd).st_mode):
                    raise ValueError("rollback export is not a regular file")
                os.fsync(fd)
            finally:
                os.close(fd)
            os.replace(temporary, destination)
            parent = os.open(destination.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                os.fsync(parent)
            finally:
                os.close(parent)
        finally:
            try:
                temporary.unlink()
            except FileNotFoundError:
                pass

    def stop(self, name, seconds=30):
        self.command(["docker", "stop", "--time", str(seconds), name], timeout=seconds + 30)

    def rename(self, name, target):
        self.command(["docker", "rename", name, target], timeout=30)

    def published_runtime_source(self, release_root):
        """Bind runtime mounts to the verified readable copy, keeping task modes private."""
        job=getattr(self.job_context,"job",None)or{}
        if not job.get("job_id") or Path(job.get("release_root",""))!=Path(release_root):
            raise ValueError("Owned frozen runtime source required")
        destination=ASSET_ROOT/"releases"/job["job_id"]
        release.verify_publication(destination,job["job_id"],job["inputs_sha256"])
        return destination

    def create(self, name, image, previous, release_root=None, as_name=None):
        """Create the replacement for target `name`, optionally under the stopped staging name `as_name`."""
        if release_root is not None and name in TARGETS and self.worker_external_ready():
            # Stream D5: the folders the per-socket mounts need, as the launcher made them.
            self.prepare_app_runtime(image)
        config = self.container_config(name, image, previous, release_root)
        conn = DockerHTTP("localhost", timeout=30)
        try:
            conn.request("POST", "/containers/create?name=" + (as_name or name), body=canonical(config), headers={"Content-Type": "application/json"})
            response = conn.getresponse()
            body = response.read(1024 * 1024)
            if response.status != 201:
                raise RuntimeError("development container create failed (" + str(response.status) + "): "
                                   + docker_error(body, [*self.secrets, *(item.partition("=")[2] for item in config.get("Env") or [])]))
            return json.loads(body)["Id"]
        finally:
            conn.close()

    def create_body(self, body, as_name):
        """Create a container from a complete Docker create body (the worker follower)."""
        conn = DockerHTTP("localhost", timeout=30)
        try:
            conn.request("POST", "/containers/create?name=" + as_name, body=canonical(body), headers={"Content-Type": "application/json"})
            response = conn.getresponse()
            reply = response.read(1024 * 1024)
            if response.status != 201:
                raise RuntimeError("worker container create failed (" + str(response.status) + "): " + docker_error(reply, self.secrets))
            return json.loads(reply)["Id"]
        finally:
            conn.close()

    def prepare_app_runtime(self, image, reset_shutoff=False):
        """Run `prepare_app_runtime` in a one-shot container on `image` as root with only CHOWN,
        FOWNER and DAC_OVERRIDE, no network and a read-only root, mounting only the state,
        workspaces and runtime folders (the pattern `deploy.py start-browser` uses for the browser
        folders). When it cannot run, a release still goes ahead if the folders already exist."""
        layout = _config_module.layout(CONFIG)
        runtime, state, workspaces = layout["/runtime"], layout["/state"], layout["/workspaces"]
        ids = (CONFIG["app_uid"], CONFIG["app_gid"], WORK_GID, CONFIG["worker_uid"])
        program = (inspect.getsource(prepare_app_runtime) + "\nprepare_app_runtime('/r', '/s', '/w', "
                   + repr(bool(reset_shutoff)) + ", " + repr(ids) + ")\n")
        # Under load runc can fail to start the one-shot container (12-18: 21:08 and 21:36), so it runs twice
        # before a release goes ahead on the existing folders, and the full error is logged each time.
        for attempt in range(2):
            name = "webagent-runtime-prepare-" + uuid.uuid4().hex[:12]
            argv = ["docker", "run", "--rm", "--name", name, "--user", "0:0", "--network", "none", "--read-only",
                    "--cap-drop", "ALL", "--cap-add", "CHOWN", "--cap-add", "FOWNER", "--cap-add", "DAC_OVERRIDE",
                    "--security-opt", "no-new-privileges", "--pids-limit", "16", "--memory", "64m", "--memory-swap", "64m",
                    "--mount", "type=bind,src=" + str(runtime) + ",dst=/r", "--mount", "type=bind,src=" + str(state) + ",dst=/s",
                    "--mount", "type=bind,src=" + str(workspaces) + ",dst=/w", "--entrypoint", "python3", image, "-I", "-B", "-c", program]
            try:
                self.command(argv, timeout=60)
                return
            except Exception as error:
                subprocess.run(["docker", "rm", "-f", name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
                print("App runtime preparation attempt %d failed: %s" % (attempt + 1, scrub(str(error), self.secrets)[:4000]),
                      flush=True)
                if attempt == 0:
                    time.sleep(2)
                    continue
                if reset_shutoff or not app_runtime_ready(str(runtime)):
                    raise
                print("App runtime preparation skipped: the runtime folders already exist", flush=True)

    def worker_external_ready(self):
        """Whether releases start the external-worker layout: `scheduler.worker_container` is on and
        the host has the worker network and its firewall script (set up by the operator, README)."""
        if CONFIG["scheduler"].get("worker_container") is not True:
            return False
        if not WORKER_FIREWALL.is_file():
            return False
        try:
            self.command(["docker", "network", "inspect", WORKER_NETWORK], timeout=30)
        except (OSError, RuntimeError, subprocess.SubprocessError):
            return False
        return True

    def container_config(self, name, image, previous, release_root=None):
        """Compute and validate one replacement's Docker create body; no Docker effects."""
        # Docker engine JSON preserves the inspected container configuration,
        # including private Env values, without shell escaping or printing it.
        old_defaults = json.loads(self.command(["docker", "image", "inspect", previous["Image"]], timeout=30, private_raw=True))[0]["Config"]
        new_defaults = json.loads(self.command(["docker", "image", "inspect", image], timeout=30, private_raw=True))[0]["Config"]
        config = replacement_config(previous["Config"], old_defaults, new_defaults)
        config["Image"] = image
        host = dict(previous["HostConfig"])
        if release_root is not None:
            # Image releases adopt the protected operator budget; retained-image
            # reconfiguration already carries its explicitly selected HostConfig.
            if name in TARGETS:
                # Both app roles share the operator task budget: the loop's startup
                # database burst overran a fixed 256 and deferred its queue drains.
                host["PidsLimit"]=CONFIG["api_pids_limit"]
            if name == TARGETS[0]:
                # tini (root, PID 1) needs CAP_KILL to forward SIGTERM to the launcher,
                # which runs as the application identity; without it a stop kills the
                # container with no drain. Every other process drops it with its identity.
                # No process reads past file modes (the launcher checks worker sockets as
                # their owner), so CAP_DAC_READ_SEARCH is removed from earlier configs.
                host["CapAdd"]=sorted((set(host.get("CapAdd")or[])-{"CAP_DAC_READ_SEARCH"})|{"CAP_KILL"})
            host = release.release_mounts(host, self.published_runtime_source(release_root), ASSET_ROOT,
                                          _config_module.layout(CONFIG))
            if name in TARGETS:
                env = [value for value in config.get("Env", [])
                       if not value.startswith(("V3_UI_ROOT=", "V3_WEB_ROOT=", "V3_SHARED_UI_ROOT=",
                                                "V3_ABILITIES_ROOT="))]
                abilities = next((m["Target"] for m in host.get("Mounts") or []
                                  if m.get("Target") in release.ABILITY_TARGETS), "/opt/v3/abilities")
                # web/ lives in the same frozen asset mount; its path never depends on ui/ existing.
                env.extend(("V3_UI_ROOT=/opt/v3/assets/current/v3/ui",
                            "V3_WEB_ROOT=/opt/v3/assets/current/v3/web",
                            "V3_ABILITIES_ROOT=" + abilities))
                # Stream D4: the external-worker layout, only while the switch is on and the host is
                # ready; otherwise the API's launcher starts its own worker as before.
                external = self.worker_external_ready()
                config["Env"] = external_worker_env(env, name, external)
                # Stream D5: per-socket mounts and, for the API, no launcher, capabilities or
                # checkout writes while the worker runs in its own container.
                config, host = runtime_layout(config, host, "api" if name == TARGETS[0] else "loop",
                                              external, app_runtime())
                job=getattr(self.job_context,"job",None)or{}
                if not re.fullmatch(r"[a-f0-9-]{36}",job.get("job_id","")):raise ValueError("Attributable release container required")
                config["Labels"]={**(config.get("Labels")or{}),"webagent.release.job":job["job_id"],
                    "webagent.release.role":"api"if name==TARGETS[0]else"loop","webagent.release.instance":CONFIG["instance"]}
        if name == TARGETS[1]:
            host = loop_plugin_mounts(host)
            # The loop reaches the tool worker's socket through the worker's own group
            # (webagent-work, stream D1), not through the app group the worker no longer has.
            host["GroupAdd"] = sorted(set(host.get("GroupAdd") or []) | {str(WORK_GID)})
        if capacity_role(name) and (release_root is not None or name == BROWSER):
            # Processor weight, optional cap, memory and tasks from `container_capacity`; the loop
            # scales for its loop processes (multi-loop). Retained-image reconfiguration keeps its
            # explicitly selected HostConfig.
            host = capacity_host(host, capacity_limits(capacity_role(name), configured_loops()))
        # Container-id-derived values must not be reused. Preserve configured
        # mounts, network, limits, ports, restart policy and security options.
        host.pop("ContainerIDFile", None)
        config["HostConfig"] = host
        config.pop("Hostname", None)
        config.pop("Domainname", None)
        config.pop("MacAddress", None)
        validate_container_mounts(host)
        return config

    def remove(self, name):
        self.command(["docker", "rm", name], timeout=30)

    # Off only for retained-image reconfiguration, which selects its own HostConfig.
    capacity_on_start = True

    def apply_capacity(self, name):
        """Bring one app container's limits to `container_capacity` with `docker update` (live
        when running, kept for its next start when stopped). Returns its role, the arguments
        applied and whether a cap waits for the next deploy; None for other containers."""
        # Restoration starts a predecessor by its container ID; release names go through recovery discovery.
        if re.fullmatch(r"[0-9a-f]{64}", name):
            value = json.loads(self.command(["docker", "inspect", name], timeout=30, private_raw=True))[0]
            self.secrets.extend(secret_env_values(value.get("Config", {}).get("Env") or []))
        else:
            value = self.inspect_recovery(name)
        role = capacity_role(value["Name"]) if value else None
        if not role:
            return None
        args, pending = capacity_update(value["HostConfig"], capacity_limits(role, configured_loops()))
        if args:
            self.command(["docker", "update", *args, value["Id"]], timeout=30)
        return {"role": role, "updated": args, "cap_waits_for_deploy": pending}

    def start(self, name):
        if name == TARGETS[0] and self.worker_external_ready():
            # Stream D5: an API without its launcher; the broker resets the shutoff marker as the
            # launcher did, so the worker refuses tools until the API restores the saved state.
            try:
                self.prepare_app_runtime(self.inspect(name)["Image"], reset_shutoff=True)
            except Exception:
                print("App runtime preparation failed before an API start", flush=True)
        if self.capacity_on_start:
            # Every start of an app container (release, browser sync, rollback, restore) gets
            # the same limits; a failed update never blocks bringing the service back.
            try:
                self.apply_capacity(name)
            except Exception:
                print("Container capacity update deferred for a starting container", flush=True)
        self.command(["docker", "start", name], timeout=30)

    def release_healthy(self):
        """True when the API and loop containers are healthy and readiness answers 200."""
        for name in TARGETS:
            state = self.inspect(name)["State"]
            if state.get("Status") != "running" or state.get("Health", {}).get("Status") != "healthy":
                return False
        host = {"0.0.0.0": "127.0.0.1", "::": "::1"}.get(CONFIG["bind_address"], CONFIG["bind_address"])
        connection = http.client.HTTPConnection(host, CONFIG["port"], timeout=15)
        try:
            connection.request("GET", "/health/ready")
            response = connection.getresponse()
            response.read(4096)
            return response.status == 200
        except OSError:
            return False
        finally:
            connection.close()

    def healthy(self, name, expected):
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if self.cancel.is_set():
                raise PermissionError("host broker stopping; deployment outcome requires reconciliation")
            current = self.inspect(name)
            if current["Image"] != expected:
                return False
            state = current["State"]
            if state.get("Status") == "running" and state.get("Health", {}).get("Status") == "healthy":
                return True
            time.sleep(1)
        return False


# Content-free broker timings: step names, durations and process byte counts only.
_PERF_LOCK = threading.Lock()
_PERF = {"steps": [], "requests": {}, "locks": {}}
_PERF_LOCAL = threading.local()


def _process_io():
    try:
        rows = dict(line.split(": ") for line in Path("/proc/self/io").read_text().splitlines())
        return int(rows["rchar"]), int(rows["wchar"])
    except (OSError, KeyError, ValueError):
        return 0, 0


def _record_step(step, started, read, written):
    now_read, now_written = _process_io()
    with _PERF_LOCK:
        _PERF["steps"].append({"step": step, "at": int(time.time()), "seconds": round(time.monotonic() - started, 3),
                               "read": now_read - read, "written": now_written - written})
        del _PERF["steps"][:-300]


def perf_mark(part):
    """Attribute the enclosing timed step's cost since its previous mark to one named part."""
    active = getattr(_PERF_LOCAL, "active", None)
    if active is None:
        return
    name, started, read, written = active
    _record_step(name + "." + part, started, read, written)
    _PERF_LOCAL.active = (name, time.monotonic(), *_process_io())


def timed(name):
    """Time a broker step in its calling thread; perf_mark inside it splits the cost into parts."""
    def wrap(function):
        @functools.wraps(function)
        def inner(*args, **kwargs):
            previous = getattr(_PERF_LOCAL, "active", None)
            started, read, written = time.monotonic(), *_process_io()
            _PERF_LOCAL.active = (name, started, read, written)
            try:
                return function(*args, **kwargs)
            finally:
                if _PERF_LOCAL.active[1] != started:
                    perf_mark("rest")
                _record_step(name, started, read, written)
                _PERF_LOCAL.active = previous
        return inner
    return wrap


def request_key(name, action=None):
    """A bounded label for a request: validated operation name and action, never arguments."""
    key = name if isinstance(name, str) and re.fullmatch(r"[a-z0-9_]{1,64}", name) else "other"
    if key != "other" and isinstance(action, str) and re.fullmatch(r"[a-z_]{1,40}", action):
        key += "." + action
    return key


def broker_log(text):
    """A dated line in broker-error.log (stderr); content-free operational notices only."""
    print(time.strftime("%Y-%m-%d %H:%M:%S") + " " + text, file=sys.stderr, flush=True)


SLOW_LOCK_SECONDS = 5
_LOCK_LABEL = threading.local()


def call_labelled(label, function, *args):
    """Run function with label naming this thread's broker-lock holds."""
    _LOCK_LABEL.name = label
    try:
        return function(*args)
    finally:
        _LOCK_LABEL.name = None



class BrokerLock:
    """The broker's global RLock. Every request and job phase change waits on it, so holds and waits
    past SLOW_LOCK_SECONDS are logged with the holder, and each holder's longest hold is kept."""
    def __init__(self):
        self._lock, self._local, self.holder = threading.RLock(), threading.local(), None

    def acquire(self, blocking=True, timeout=-1):
        asked = time.monotonic()
        if not self._lock.acquire(blocking, timeout):
            return False
        depth = getattr(self._local, "depth", 0)
        self._local.depth = depth + 1
        if depth == 0:
            previous = self.holder
            self.holder = getattr(_LOCK_LABEL, "name", None) or threading.current_thread().name
            self._local.since = time.monotonic()
            if self._local.since - asked > SLOW_LOCK_SECONDS:
                broker_log(f"{self.holder} waited {self._local.since - asked:.1f}s for the broker lock, last held by {previous}")
        return True

    def release(self):
        self._local.depth -= 1
        if self._local.depth == 0:
            held, holder = time.monotonic() - self._local.since, self.holder
            if held > SLOW_LOCK_SECONDS:
                broker_log(f"broker lock held {held:.1f}s by {holder}")
            with _PERF_LOCK:
                row = _PERF["locks"].setdefault(holder, {"count": 0, "seconds": 0.0, "max": 0.0})
                row["count"] += 1
                row["seconds"] = round(row["seconds"] + held, 3)
                row["max"] = max(row["max"], round(held, 3))
        self._lock.release()

    def __enter__(self):
        return self.acquire()

    def __exit__(self, *exc):
        self.release()


def record_request(name, seconds, read, written, action=None):
    """Aggregate request cost per validated operation name and action; arguments are never recorded."""
    key = request_key(name, action)
    with _PERF_LOCK:
        row = _PERF["requests"].setdefault(key, {"count": 0, "seconds": 0.0, "read": 0, "written": 0})
        row["count"] += 1
        row["seconds"] = round(row["seconds"] + seconds, 3)
        row["read"] += read
        row["written"] += written


def write_thread_stacks(folder, keep=200):
    """Operator diagnostics: every thread's name and Python stack (code locations, no values) in a new file under
    folder; the newest `keep` dumps are kept. Read-only for the broker: it takes no lock and changes no state."""
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    names = {thread.ident: thread.name for thread in threading.enumerate()}
    lines = []
    for ident, frame in sys._current_frames().items():
        lines.append(f"--- thread {names.get(ident, '?')} ({ident})")
        lines.extend(line.rstrip("\n") for line in traceback.format_stack(frame, limit=40))
    stamp = time.time_ns()
    while True:
        # Nanosecond names sort by time; two dumps in the same instant take the next free name.
        path = folder / f"stacks-{stamp}.txt"
        try:
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
            break
        except FileExistsError:
            stamp += 1
    with os.fdopen(fd, "w") as stream:
        stream.write("\n".join(lines) + "\n")
    for old in sorted(folder.glob("stacks-*.txt"))[:-keep]:
        old.unlink(missing_ok=True)
    return {"path": str(path), "threads": len(names)}


def write_performance(path):
    """Persist bounded timings atomically for operators; callers ignore failures."""
    with _PERF_LOCK:
        value = {"updated_at": int(time.time()), "steps": list(_PERF["steps"]),
                 "requests": {k: dict(v) for k, v in _PERF["requests"].items()},
                 "locks": {k: dict(v) for k, v in _PERF["locks"].items()}}
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(value, sort_keys=True))
    os.replace(temporary, path)


# Stage progress: execution steps and job phases collapse into the stages a person reads.
STAGE_OF = {"dependency": "dependencies", "compile_test": "compile tests", "test": "run tests",
    "compile_linked": "release build", "compile_release": "release build", "live_smoke": "release build",
    "package": "package release", "building_loop": "package release", "preparing_plugins": "package release",
    "preparing_ui": "UI build and tests", "frontend_tests": "UI build and tests", "fmt": "format check"}
# A standalone check runs its execution steps inside checking_source, as a release does inside building_api.
STEP_PHASES = {"building_api", "checking_source"}
# ui_test runs early beside a compile too (shown under Background); frontend_tests owns the UI stage.
STAGE_SKIP = {"engine_metadata", "linked_smoke", "start", "finished", "admitted", "queued_check", "ui_test", None} | STEP_PHASES
STAGE_ORDER = ["dependencies", "format check", "compile tests", "run tests", "release build", "package release",
    "UI build and tests", "deploy and health checks"]
# The dev core-features check runs as a compile_test phase beside the suite (executor CORE_CHECK_RECIPE);
# it belongs to no stage, so "compile tests" keeps measuring the test compile alone.
BESIDE_RECIPES = {"engine:rust1.90:compile_test:core-v1"}
# Timed host steps that belong to a stage; early work runs beside the stages (background).
HOST_STAGE = {"packaging_api": "package release", "packaging_loop": "package release",
    "image_build_api": "package release", "image_build_loop": "package release"}
EARLY_WORK = {"early_ui_tests": ("early UI tests", "ui"), "early_rollback_save": ("rollback save", "rollback")}
# Broker eb579161 (2026-11-02 05:15) changed build_deploy timings: the suite and release compile
# stopped sharing a Cargo lock, both images build at once, and UI fixtures and the rollback save
# start early. build_deploy ranges count only jobs created since; older jobs still give stage order.
BUILD_DEPLOY_SINCE = 1793614500


def stage_spans(job, now=None):
    """{stage: [start, end or None]} from step records, running phases and job phases.

    Phases that overlap (the full suite beside the linked compile) keep their own
    spans. Steps started inside a later job phase (loop image packaging, plugin
    component builds) belong to that phase's stage."""
    history = sorted((e.get("at"), e.get("phase")) for e in job.get("phase_history") or [] if e.get("at"))
    terminal = job.get("status") not in {"queued", "running"}
    def phase_at(t):
        before = [p for at, p in history if at <= t]
        return before[-1] if before else None
    def stage(phase, t):
        if phase_at(t) is not None and phase_at(t) not in STEP_PHASES:
            return None
        return STAGE_OF.get(phase, None if phase in STAGE_SKIP else "deploy and health checks")
    spans = {}
    def add(name, a, b):
        if name:
            lo, hi = spans.get(name, (a, b))
            spans[name] = [min(lo, a), None if b is None or hi is None else max(hi, b)]
    for e in job.get("execution_history") or []:
        if e.get("started_at") and e.get("recipe") not in BESIDE_RECIPES:
            add(stage(e.get("phase"), e["started_at"]), e["started_at"], e["started_at"] + (e.get("elapsed_seconds") or 0))
    # Phases run on the broker sidekick leave timings only (no local execution step).
    for t in job.get("phase_timings") or []:
        if t.get("where") == "sidekick" and t.get("started_at") and t.get("seconds") is not None and t.get("recipe") not in BESIDE_RECIPES:
            add(STAGE_OF.get(t.get("phase")), t["started_at"], t["started_at"] + t["seconds"])
    # Image packaging runs on the host (no execution step) inside building_api since broker eb579161.
    for t in job.get("phase_timings") or []:
        if HOST_STAGE.get(t.get("phase")) and t.get("started_at"):
            if t.get("seconds") is not None:
                add(HOST_STAGE[t["phase"]], t["started_at"], t["started_at"] + t["seconds"])
            elif not terminal:
                add(HOST_STAGE[t["phase"]], t["started_at"], None)
    if not terminal:
        running = [(a.get("phase"), a.get("started_at")) for a in job.get("active_phases") or []
                   if a.get("started_at") and a.get("recipe") not in BESIDE_RECIPES]
        live = job.get("execution_observation") or {}
        if not running and live.get("phase") and now is not None:
            running = [(live["phase"], now - (live.get("elapsed_seconds") or 0))]
        for phase, t in running:
            add(stage(phase, t), t, None)
    for i, (at, phase) in enumerate(history):
        nxt = history[i + 1][0] if i + 1 < len(history) else (job.get("finished_at") if terminal else None)
        add(STAGE_OF.get(phase, None if phase in STAGE_SKIP else "deploy and health checks"), at, nxt)
    return spans


def stage_places(job):
    """{stage: "sidekick" | "sidekick → server"} for stages that ran on the broker sidekick; the second when
    the server also ran that stage's work (a fallback). Stages run only here are left out."""
    remote = {STAGE_OF.get(t.get("phase")) for t in job.get("phase_timings") or []
              if t.get("where") == "sidekick" and t.get("recipe") not in BESIDE_RECIPES}
    local = {STAGE_OF.get(e.get("phase")) for e in job.get("execution_history") or [] if e.get("recipe") not in BESIDE_RECIPES}
    return {stage: "sidekick → server" if stage in local else "sidekick" for stage in remote if stage}


def job_class(job):
    """Complexity class from the work actually done: operation, compile or reused artifacts, tests run or reused."""
    if job.get("operation") != "build_deploy":
        return job.get("operation")
    timings = [(t.get("phase"), t.get("seconds") or 0) for t in job.get("phase_timings") or []]
    compiled = any(p in {"compile_test", "compile_linked", "compile_release"} and s > 30 for p, s in timings)
    tested = any(p == "test" and s > 60 for p, s in timings)
    return f"build_deploy/{'compile' if compiled else 'artifacts-reused'}/{'tests-ran' if tested else 'tests-reused'}"


def stage_baselines(jobs):
    """p50/p90/p95 seconds per stage and wall per class, from completed receipts with step timestamps.

    Each class's 30 newest completed jobs set its stage order; build_deploy ranges use only jobs
    created since BUILD_DEPLOY_SINCE, and a stage without such jobs has no range (n=0)."""
    def pct(values, q):
        values = sorted(values)
        return round(values[min(len(values) - 1, int(round(q * (len(values) - 1))))])
    def stat(values):
        return {"p50": pct(values, .5), "p90": pct(values, .9), "p95": pct(values, .95)} if values else None
    classes = {}
    # Container-free releases have phase records only.
    for job in sorted(jobs, key=lambda j: j.get("finished_at") or 0, reverse=True):
        if (job.get("status") != "completed" or not job.get("finished_at") or not job.get("started_at")
                or not (job.get("execution_history") or job.get("phase_history"))):
            continue
        name = job_class(job)
        c = classes.setdefault(name, {"jobs": 0, "seen": {}, "walls": [], "spans": {}})
        if c["jobs"] >= 30:
            continue
        c["jobs"] += 1
        spans = {stage: hi - lo for stage, (lo, hi) in stage_spans(job).items() if hi is not None}
        for stage in spans:
            c["seen"][stage] = c["seen"].get(stage, 0) + 1
        if name.startswith("build_deploy") and (job.get("created_at") or 0) < BUILD_DEPLOY_SINCE:
            continue
        c["walls"].append(job["finished_at"] - job["started_at"])
        for stage, seconds in spans.items():
            c["spans"].setdefault(stage, []).append(max(0, seconds))
    return {name: {"jobs": len(c["walls"]), "wall": stat(c["walls"]) or {},
                   "stages": [{"stage": s, "n": len(c["spans"].get(s, [])), **(stat(c["spans"].get(s, [])) or {"p50": None, "p90": None, "p95": None})}
                              for s in STAGE_ORDER if c["seen"].get(s, 0) * 5 >= c["jobs"]]}
            for name, c in classes.items()}


def stage_ids(stages, cls):
    """Stage numbers in order; stages that run at the same time share a number with letters (3a, 3b).

    A compile runs the suite beside the release build; with reused artifacts the test replay
    runs beside packaging (broker eb579161)."""
    group = ("run tests", "package release") if "artifacts-reused" in (cls or "") else ("run tests", "release build")
    grouped = sum(s in group for s in stages) > 1
    ids, number, letter = [], 0, 0
    for i, stage in enumerate(stages):
        joins = grouped and stage in group and i and stages[i - 1] in group
        number, letter = (number, letter + 1) if joins else (number + 1, 0)
        ids.append(f"{number}{'abcdefgh'[letter]}" if grouped and stage in group else str(number))
    return ids


# Tries per served UI file, and the pause between them, before a release's UI check fails.
UI_VERIFY_ATTEMPTS = 6
UI_VERIFY_RETRY_SECONDS = 5
# Job operations that publish a release; any other running job (a check) never blocks reconciling one.
RELEASE_OPERATIONS = frozenset(("deploy", "build_deploy", "ui_deploy", "plugin_deploy",
                                "host_service_deploy"))


def failure_summary(text, limit=300):
    """The failing lines of a test run, not its first line: node's ✖ lines and "failing tests:" block,
    Rust's panics and FAILED tests. Falls back to the output's end, where the cause usually is."""
    text = text.removeprefix("fixed command failed: ")
    lines = [l.strip() for l in text.splitlines()]
    keep = [l for i, l in enumerate(lines)
            if l.startswith("✖") or " FAILED" in l or "panicked at" in l or (i and "panicked at" in lines[i - 1])
            or "Error:" in l or "Timeout" in l or "timed out" in l]
    if "failing tests:" in text:
        keep += [l.strip() for l in text.rsplit("failing tests:", 1)[1].splitlines() if l.strip()][:8]
    seen = list(dict.fromkeys(l for l in keep if l))
    return ("; ".join(seen) if seen else " ".join(text.split())[-limit:])[:limit]


def early_work(job, now, needed_by):
    """Work started beside the stages (rollback save, UI fixtures), each with its time and result."""
    rows = []
    for t in job.get("phase_timings") or []:
        if t.get("phase") not in EARLY_WORK:
            continue
        name, key = EARLY_WORK[t["phase"]]
        recorded = (job.get("early_work") or {}).get(key)
        status = t.get("outcome") or "completed"
        if status == "running" and job.get("status") not in {"queued", "running"}:
            status = "interrupted"
        result = None
        if isinstance(recorded, str):
            status, result = "failed", recorded.strip()[:300] or "failed"
        elif key == "ui" and isinstance(recorded, dict):
            evidence = job.get("ui_test_evidence") or {}
            result = f"ran {recorded.get('executed', 0)}"
            if evidence.get("tests"):
                result += f"; UI checks reused {len(evidence.get('reused_tests') or [])}/{len(evidence['tests'])}"
        elif key == "rollback" and status == "completed":
            redo = [r.get("seconds") for r in job.get("phase_timings") or [] if r.get("phase") == "rollback_export"]
            if redo and redo[-1] is not None:
                result = "used" if redo[-1] < 1 else f"saved again at deploy ({round(redo[-1])}s)"
        seconds = t.get("seconds") if t.get("seconds") is not None else now - (t.get("started_at") or now)
        rows.append({"name": name, "status": status, "seconds": round(seconds), "needed_by": needed_by, "result": result})
    return rows


def job_progress(job, baselines, now):
    """Finished, running and upcoming stages against class p50-p90; names and timings only, never logs."""
    now = job.get("finished_at") or now  # a finished job's clock stops at its end
    phases = ({e.get("phase") for e in job.get("execution_history") or []} | {(job.get("execution_observation") or {}).get("phase")}
              | {t.get("phase") for t in job.get("phase_timings") or []})
    # Host packaging steps (packaging_api, image_build_*) mean the compile is settled: a replay job reaches them
    # without any compile step, so their presence fixes the class while it runs.
    known = job.get("operation") != "build_deploy" or bool(phases & {"compile_test", "compile_linked", "compile_release", "package", *HOST_STAGE})
    cls = job_class(job) if known or job.get("status") not in {"queued", "running"} else "build_deploy/compile/tests-ran"
    if job.get("status") in {"queued", "running"} and phases & {"compile_test", "compile_linked", "compile_release"}:
        # job_class needs a compile step past 30 s; a running job compiles as soon as one appears.
        cls = cls.replace("/artifacts-reused/", "/compile/")
    if job.get("status") in {"queued", "running"} and cls.endswith("/tests-reused") and "test" in {a.get("phase") for a in job.get("active_phases") or []} | phases | ({"test"} if "package" not in phases else set()):
        cls = cls.replace("/tests-reused", "/tests-ran")  # a running job's suite has not reported yet
    plan = baselines.get(cls, {"stages": [], "wall": {}})
    stats = {s["stage"]: s for s in plan["stages"] if s.get("p50") is not None}
    names = [s["stage"] for s in plan["stages"]]
    started = next((t for t in (job.get("started_at"), job.get("created_at")) if t is not None), now)
    spans = stage_spans(job, now)
    # Stages outside the class plan still take their pipeline place, not the end of the list.
    order = sorted(set(names) | set(spans), key=lambda s: (STAGE_ORDER.index(s) if s in STAGE_ORDER else len(STAGE_ORDER),
                                                          spans.get(s, [float("inf")])[0]))
    def normal(name):
        return stats.get(name) and [stats[name]["p50"], stats[name]["p90"]]
    ids = dict(zip(order, stage_ids(order, cls)))
    places = stage_places(job)
    def row(name, **value):
        # late: the high end of the normal range (p95), where a monitor starts checking in.
        return {"stage": name, "id": ids[name], **value, **({"where": places[name]} if name in places else {}),
                "normal": normal(name), "samples": stats.get(name, {}).get("n", 0),
                "late": stats.get(name, {}).get("p95") or (stats.get(name) and round(stats[name]["p90"] * 1.1))}
    def waited(start):
        # Time queued for a shared resource (a lease another job holds) is not this stage's
        # work, so it neither counts toward the slow check nor reads as a regression.
        seconds = 0.0
        current = job.get("resource_waiting") or {}
        if current.get("state") == "waiting" and current.get("since"):
            seconds += max(0.0, now - max(current["since"], start))
        last = job.get("last_resource_wait") or {}
        if last.get("since") and last["since"] >= start:
            seconds += last.get("elapsed_seconds") or 0
        return seconds
    finished, running, upcoming = [], [], []
    for name in order:
        if name not in spans:
            upcoming.append(row(name))
        elif spans[name][1] is None:
            wait = waited(spans[name][0])
            running.append(row(name, seconds=round(max(0.0, now - spans[name][0] - wait)),
                               **({"waited_seconds": round(wait)} if wait else {})))
        else:
            reused = [s for t in job.get("phase_timings") or [] if STAGE_OF.get(t.get("phase")) == name for s in t.get("reused_from") or []]
            finished.append(row(name, seconds=round(spans[name][1] - spans[name][0]), **({"reused_from": reused} if reused else {})))
    current = running[-1] if running else None
    elapsed = current["seconds"] if current else 0
    stat = stats.get(current["stage"]) if current else None
    lease = job.get("resource_waiting") or {}
    blocker = ("" if lease.get("reason") != "unresolved_phase" else
               ": " + ", ".join(f"job {o['job_id'][:8]} {o['phase']} {o['state']}" for o in lease.get("owners", [])[:3]))
    # A wait for an engine component another job holds is the compile slot: name who holds it (12-20: check
    # 99735dae sat 1311 s in admission behind b703ab48 and read as a silent dependency step).
    owners = lease.get("owners") or []
    slot = (lease.get("reason") == "component_busy" and str(lease.get("resource") or "").startswith("engine") and owners)
    if slot:
        holder = owners[0]
        blocker = (f" behind job {str(holder.get('job_id'))[:8]} ({holder.get('task_id') or 'no task'}, {holder.get('phase')})"
                   + (f" and {len(owners) - 1} more" if len(owners) > 1 else "") + f", {round(lease.get('elapsed_seconds') or 0)} s so far")
    if lease.get("resource") == "sidekick" and owners:
        blocker = f" behind job {str(owners[0].get('job_id'))[:8]} (a check), {round(lease.get('elapsed_seconds') or 0)} s so far"
    verdict = (("waiting for compile slot" + blocker) if lease.get("state") == "waiting" and slot
               else f"waiting for {'the sidekick' if lease.get('resource') == 'sidekick' else lease.get('resource') or 'a shared resource'}{blocker}" if lease.get("state") == "waiting"
               else "no baseline" if stat is None else "on track" if elapsed <= stat["p50"]
               else "on track, slower than median" if elapsed <= stat["p90"] else "slow, past p90")
    low = sum(max(0, (stats.get(r["stage"]) or {}).get("p50", 0) - r["seconds"]) for r in running) + sum((stats.get(u["stage"]) or {}).get("p50", 0) for u in upcoming)
    high = sum(max(0, (stats.get(r["stage"]) or {}).get("p90", 0) - r["seconds"]) for r in running) + sum((stats.get(u["stage"]) or {}).get("p90", 0) for u in upcoming)
    if job.get("status") not in {"queued", "running"}:
        low = high = 0
    stage_name = current["stage"] if current else ("queued" if not finished else finished[-1]["stage"])
    failed = [] if job.get("status") in {"queued", "running", "completed"} else list(dict.fromkeys(
        name for t in job.get("phase_timings") or [] for name in t.get("failed_tests") or []))[:20]
    return {**({"failed_tests": failed} if failed else {}),
            "job_id": job.get("job_id"), "status": job.get("status"), "class": cls, "class_provisional": not known,
            "stage": stage_name, "stage_index": order.index(stage_name) + 1 if stage_name in order else len(finished) + 1,
            "stage_count": len(order), "stage_seconds": round(elapsed), "stage_normal": normal(stage_name),
            "stage_id": ids.get(stage_name),
            "verdict": verdict, "finished_stages": finished, "running_stages": running, "upcoming_stages": upcoming,
            "job_seconds": round(now - started), "job_normal": plan["wall"] and [plan["wall"]["p50"], plan["wall"]["p90"]],
            "remaining_seconds": [round(low), round(high)],
            # Seconds since the live step last reported output or progress (a stall reading).
            "idle_seconds": idle_seconds(job, now),
            # Early work is waited for just before the UI checks stage.
            "background": early_work(job, now, ids.get("UI build and tests"))}


STALL_SECONDS = 900  # buildctl monitor's stall threshold


def idle_seconds(job, now):
    """Seconds since a running job last showed activity: command output, progress or heartbeat, a phase
    change, or a host step ending. Between commands this keeps counting, so a runner that never issues
    its next command reads as stalled; declared waits and running host steps read 0."""
    if job.get("status") != "running" or scheduler_module.merge_quiet(job):
        return 0
    if any((job.get(key) or {}).get("state") == "waiting" for key in ("resource_waiting", "publication_wait", "review_wait")):
        return 0
    timings = job.get("phase_timings") or []
    if any(HOST_STAGE.get(t.get("phase")) and t.get("seconds") is None and t.get("started_at") for t in timings):
        return 0
    observed = job.get("execution_observation") or {}
    last = max([observed.get(k) or 0 for k in ("last_output_at", "last_progress_at", "heartbeat_at")] +
               [e.get("at") or 0 for e in observed.get("events") or []] +
               [e.get("at") or 0 for e in job.get("phase_history") or []] +
               [(t.get("started_at") or 0) + (t.get("seconds") or 0) for t in timings])
    return round(max(0, now - last)) if last else 0


# Progress detail (Builds page card, buildctl): every recipe-level step of a job as its own row,
# what a running job is waiting on, totals, merge, check and failure facts. Built from fields the
# job record already holds; step baselines are recomputed only when the completed-job count
# changes (beside stage_baselines), so a progress read never scans other receipts.
DEPLOY_STEP_PHASES = ("capturing_rollback", "stopping_loop", "stopping_api", "renaming_api", "creating_api", "starting_api",
                      "renaming_loop", "creating_loop", "starting_loop", "checking_api", "checking_loop", "indexing_source",
                      "switching_ui", "checking_ui", "promoting_checkout", "installing_broker", "deploying_host_service")
STEP_PLAN_JOBS = 30  # completed jobs per class that set a class's step order and ranges
# History phases that are not steps: whole-job containers, queue states and the container swap that the
# timed recreate_* step already covers.
HISTORY_SKIP = {"waiting", "building_api", "checking_source", "queued_check", "admitted", "batched_waiting",
                "rebuilding_after_merge", "activating_api", "activating_loop"}


def step_name(phase, recipe, target=None):
    """The plain name of one execution step from its phase and recipe."""
    recipe = recipe or ""
    if phase == "dependency":
        return "dependency fetch" if "fetch" in recipe else "offline dependency check"
    if phase == "compile_test":
        return "core-features check" if recipe in BESIDE_RECIPES or recipe.endswith(":core-v1") else "test build"
    if phase == "engine_metadata":
        return "linker proof" if "mold-proof" in recipe else "metadata"
    if phase == "package":
        return (str(target or "") + " image build").strip() if target else "image build"
    names = {"test": "tests", "compile_release": "optimized compile", "compile_linked": "linked compile",
             "linked_smoke": "linked smoke test", "live_smoke": "live smoke test", "packaging_api": "API packaging",
             "packaging_loop": "loop packaging", "image_build_api": "API image build", "image_build_loop": "loop image build",
             "early_rollback_save": "rollback save", "early_ui_tests": "early page tests", "rollback_export": "rollback save (deploy)",
             "preparing_plugins": "plugin build", "plugin_compile": "plugin compile", "preparing_ui": "UI build",
             "frontend_tests": "UI tests", "fmt": "format check", "ui_test": "UI tests", "building_loop": "loop build",
             "waiting_publication": "wait for the publication slot", "recreate_api": "deploy: recreate api",
             "recreate_loop": "deploy: recreate loop", "syncing_browser": "deploy: sync browser", "syncing_worker": "deploy: sync worker",
             "checking_candidate_images": "deploy: check candidate images", "checking_runtime_mounts": "deploy: check runtime mounts",
             "creating_candidates": "deploy: create candidates"}
    if phase in names:
        return names[phase]
    if phase in DEPLOY_STEP_PHASES:
        return "deploy: " + phase.replace("_", " ")
    return str(phase or "step").replace("_", " ")


def job_steps(job, now):
    """[{name, phase, recipe, start, end, state, where, ...}] for one job, oldest first; no baselines yet."""
    terminal = job.get("status") not in {"queued", "running"}
    history = [e for e in job.get("execution_history") or [] if e.get("started_at")]
    used = set()
    def local_start(phase, recipe):
        # Timings without a start take it from the matching local execution step, in order.
        for i, e in enumerate(history):
            if i not in used and e.get("phase") == phase and (e.get("recipe") or "") == (recipe or ""):
                used.add(i)
                return e
        return None
    rows = []
    for t in job.get("phase_timings") or []:
        phase, recipe = t.get("phase"), t.get("recipe")
        step = None if t.get("started_at") else local_start(phase, recipe)
        start = t.get("started_at") or (step or {}).get("started_at")
        seconds = t.get("seconds")
        outcome = t.get("outcome") or "completed"
        state = ("done" if outcome == "completed" else "failed" if outcome in {"failed", "error"} else
                 "running" if outcome == "running" and not terminal else "skipped" if outcome == "skipped" else
                 "failed" if outcome == "running" else outcome)
        if seconds is None and state == "done":
            state = "running" if not terminal else "failed"
        rows.append({"name": step_name(phase, recipe, (step or {}).get("target")), "phase": phase, "recipe": recipe,
                     "start": start, "end": None if start is None or seconds is None else start + seconds,
                     "seconds": seconds, "state": state, "where": t.get("where") or "server",
                     "reused": bool(t.get("reused_from"))})
    if not terminal:
        seen = {(r["phase"], r["recipe"]) for r in rows if r["state"] == "running"}
        live = job.get("execution_observation") or {}
        for a in job.get("active_phases") or []:
            if (a.get("phase"), a.get("recipe")) in seen or not a.get("started_at"):
                continue
            seen.add((a.get("phase"), a.get("recipe")))
            rows.append({"name": step_name(a.get("phase"), a.get("recipe"), live.get("target") if live.get("recipe") == a.get("recipe") else None),
                         "phase": a.get("phase"), "recipe": a.get("recipe"), "start": a["started_at"], "end": None,
                         "seconds": None, "state": "running", "where": a.get("where") or "server", "reused": False})
        if live.get("phase") and live.get("state") == "executing" and (live.get("phase"), live.get("recipe")) not in seen:
            start = live.get("started_at") or now - (live.get("elapsed_seconds") or 0)
            rows.append({"name": step_name(live["phase"], live.get("recipe"), live.get("target")), "phase": live["phase"],
                         "recipe": live.get("recipe"), "start": start, "end": None, "seconds": None, "state": "running",
                         "where": "server", "reused": False})
    # Job phases without a timed step of their own (plugin and UI preparation, publication waits, older
    # deployment records) come from the phase history; phases that also left a timing row are not repeated.
    timed = {t.get("phase") for t in job.get("phase_timings") or []}
    marks = sorted((e.get("at"), e.get("phase")) for e in job.get("phase_history") or [] if e.get("at"))
    for i, (at, phase) in enumerate(marks):
        if phase in timed or phase in HISTORY_SKIP or phase in STAGE_SKIP:
            continue
        end = marks[i + 1][0] if i + 1 < len(marks) else (job.get("finished_at") if terminal else None)
        state = "done" if end is not None else "running"
        if terminal and job.get("status") != "completed" and i + 1 == len(marks):
            state = "failed"
        rows.append({"name": step_name(phase, None), "phase": phase, "recipe": None, "start": at, "end": end,
                     "seconds": None if end is None else end - at, "state": state, "where": "server", "reused": False})
    rows.sort(key=lambda r: (r["start"] is None, r["start"] or 0))
    return rows


def step_class(job, cls=None):
    """The job's class (job_progress's live class when given), with a check's kind added: a dependency check
    and a full test check run different steps."""
    return str(cls or job_class(job) or "") + ("/" + str(job.get("check_task")) if job.get("operation") == "check" else "")


def step_baselines(jobs):
    """{class: {"order": [names], "stats": {name: {p50, p90, n}}}} from each class's newest completed jobs."""
    def pct(values, q):
        values = sorted(values)
        return round(values[min(len(values) - 1, int(round(q * (len(values) - 1))))])
    plans = {}
    for job in sorted(jobs, key=lambda j: j.get("finished_at") or 0, reverse=True):
        if job.get("status") != "completed" or not job.get("finished_at") or not job.get("started_at"):
            continue
        plan = plans.setdefault(step_class(job), {"jobs": 0, "seen": {}, "first": {}, "seconds": {}})
        if plan["jobs"] >= STEP_PLAN_JOBS:
            continue
        plan["jobs"] += 1
        for row in job_steps(job, job["finished_at"]):
            name = row["name"]
            plan["seen"][name] = plan["seen"].get(name, 0) + 1
            if row["start"] is not None:
                plan["first"].setdefault(name, []).append(row["start"] - job["started_at"])
            if row["seconds"] is not None and row["state"] == "done":
                plan["seconds"].setdefault(name, []).append(max(0, row["seconds"]))
    out = {}
    for name, plan in plans.items():
        usual = [s for s, n in plan["seen"].items() if n * 5 >= plan["jobs"]]
        order = sorted(usual, key=lambda s: pct(plan["first"].get(s) or [10 ** 9], .5))
        out[name] = {"order": order, "stats": {s: {"p50": pct(v, .5), "p90": pct(v, .9), "n": len(v)}
                                               for s, v in plan["seconds"].items() if v}}
    return out


def last_output_line(observation, phase, limit=160):
    """The live step's last meaningful output line: a "Compiling" line when the tail has one."""
    lines = [line.strip() for e in (observation.get("events") or [])[-6:] if e.get("phase") == phase
             for line in str(e.get("text") or "").splitlines() if line.strip()]
    for line in reversed(lines):
        if line.startswith(("Compiling ", "Running ", "Building ", "test ", "Finished ", "Downloaded ", "Fresh ")):
            return line[:limit]
    meaningful = [line for line in lines if not line.startswith(("|", "-->", "=", "^")) and not set(line) <= set("|^ -")]
    return meaningful[-1][:limit] if meaningful else None


def progress_detail(job, jobs, plans, now, session_of=lambda task_id: None, clean=lambda text: text, cls=None):
    """The `detail` block of a progress read: steps, waiting, totals, merge, check, failure and re-queue facts.

    `jobs` maps job id to record (only the job's merge partners are looked up); `plans` is step_baselines();
    `session_of(task_id)` names a task's session; `clean(text)` scrubs output text before it leaves; `cls` is
    job_progress's class, which already counts a running job's compile before its timing row exists."""
    now = job.get("finished_at") or now
    plan = plans.get(step_class(job, cls), {"order": [], "stats": {}})
    stats = plan["stats"]
    rows = job_steps(job, now)
    observation = job.get("execution_observation") or {}
    steps = []
    for row in rows:
        seconds = row["seconds"] if row["seconds"] is not None else (now - row["start"] if row["start"] else None)
        stat = stats.get(row["name"])
        step = {"name": row["name"], "phase": row["phase"], "state": row["state"], "where": row["where"],
                "seconds": None if seconds is None else round(max(0, seconds)),
                "normal": stat and [stat["p50"], stat["p90"]], "samples": (stat or {}).get("n", 0)}
        if row["reused"]:
            step["reused"] = True
        if row["state"] == "running" and observation.get("phase") == row["phase"] and observation.get("recipe") == row["recipe"]:
            last = max([observation.get(k) or 0 for k in ("last_output_at", "last_progress_at")] + [row["start"] or 0])
            step["idle_seconds"] = round(max(0, now - last))
            line = last_output_line(observation, row["phase"])
            if line:
                step["last_line"] = clean(line)
            progress = observation.get("test_progress") or {}
            if progress.get("availability") == "available" or progress.get("completed"):
                step["tests"] = {"done": progress.get("completed", 0), "failed": progress.get("failed", 0),
                                 **({"current": clean(str(progress["active"]))[:120]} if progress.get("active") else {})}
        steps.append(step)
    # Rows that run at the same time share a number and take letters (3a, 3b).
    spans, group, number, end = [], [], 0, None
    for step, row in zip(steps, rows):
        if row["start"] is None:
            continue
        stop = row["end"] if row["end"] is not None else float("inf")
        if end is None or row["start"] >= end:
            if group:
                spans.append(group)
            group, end = [], stop
        else:
            end = max(end, stop)
        group.append(step)
    if group:
        spans.append(group)
    for number, group in enumerate(spans, 1):
        for i, step in enumerate(group):
            step["id"] = str(number) + ("abcdefghijklmnop"[i] if len(group) > 1 and i < 16 else "")
    # A step held for a shared resource lease has not started: it shows as a waiting row, not as work.
    lease = job.get("resource_waiting") or {}
    if job.get("status") == "running" and lease.get("state") == "waiting" and lease.get("phase"):
        name = step_name(lease["phase"], None)
        stat = stats.get(name)
        steps.append({"name": name, "phase": lease["phase"], "state": "waiting", "seconds": None,
                      "waited_seconds": round(max(0, now - lease["since"])) if lease.get("since") else None,
                      "normal": stat and [stat["p50"], stat["p90"]], "samples": (stat or {}).get("n", 0)})
    # Steps this job's class usually runs that have not started yet.
    started = {s["name"] for s in steps}
    if job.get("status") in {"queued", "running"}:
        for name in plan["order"]:
            if name not in started:
                stat = stats.get(name)
                steps.append({"name": name, "state": "upcoming", "seconds": None,
                              "normal": stat and [stat["p50"], stat["p90"]], "samples": (stat or {}).get("n", 0)})
    detail = {"steps": steps}
    # What a running job waits on: a shared resource lease, publication or review, or its merged build.
    waiting = None
    if job.get("status") == "running":
        for key, kind in (("resource_waiting", "resource"), ("publication_wait", "publication"), ("review_wait", "review")):
            wait = job.get(key) or {}
            if wait.get("state") != "waiting":
                continue
            owner = (wait.get("owners") or [{}])[0]
            label = ("Waiting for " + str(wait.get("resource") or "a shared resource") + " ("
                     + str(wait.get("reason") or "busy").replace("_", " ") + ")") if kind == "resource" else "Waiting for " + kind
            waiting = {"kind": kind, "label": label,
                       "seconds": round(max(0, now - wait["since"])) if wait.get("since") else None}
            if owner.get("job_id"):
                waiting["behind"] = {"job_id": owner["job_id"], "task_id": owner.get("task_id"),
                                     "session": session_of(owner.get("task_id")), "phase": owner.get("phase")}
            break
        if waiting is None and scheduler_module.merge_quiet(job):
            group = (job.get("merge") or {}).get("group")
            waiting = {"kind": "merge", "label": "Building inside merged build " + str(group or "")[:8], "seconds": None}
    detail["waiting"] = waiting
    if job.get("status") == "queued" and str(job.get("reason") or "").startswith("broker restarted"):
        detail["requeued"] = [{"at": job.get("status_updated_at"), "reason": job["reason"]}]
    queue = job.get("admission_wait_seconds")
    if queue is None and job.get("started_at") and job.get("created_at"):
        queue = job["started_at"] - job["created_at"]
    done = sorted((s for s in steps if s.get("seconds") and s["state"] in {"done", "running", "failed"}),
                  key=lambda s: -s["seconds"])
    detail["totals"] = {"queue_seconds": None if queue is None else round(queue),
                        "slowest": [{"name": s["name"], "seconds": s["seconds"]} for s in done[:3]]}
    # The last finished wait for a shared resource (a compile slot another job held) is not work either.
    last = job.get("last_resource_wait") or {}
    if last.get("elapsed_seconds") and last.get("state") != "waiting":
        owner = (last.get("owners") or [{}])[0]
        detail["totals"]["resource_wait"] = {"resource": last.get("resource"), "seconds": round(last["elapsed_seconds"]),
                                             "phase": last.get("phase"), "behind_job": owner.get("job_id"),
                                             "behind_task": owner.get("task_id")}
    # Merged builds: a group lists its members and the check that admitted each; a member names its group.
    def route(member):
        evidence = member.get("check_evidence") or {}
        return ("finish --if-checked: " + str(evidence.get("check_task") or "check") + " job " + str(evidence.get("job_id") or "")[:8]
                if isinstance(evidence, dict) and evidence.get("status") == "passed" else "unchecked")
    group = job if job.get("merge_members") else jobs.get((job.get("merge") or {}).get("group") or "")
    if group is not None and group.get("merge_members"):
        members = [jobs.get(i) or {"job_id": i} for i in group["merge_members"]]
        detail["merge"] = {"group": group.get("job_id"), "role": "group" if group is job else "member",
                           "members": [{"job_id": m.get("job_id"), "task_id": m.get("task_id"), "route": route(m),
                                        "status": m.get("status")} for m in members]}
    if job.get("operation") == "check":
        kind = job.get("check_task")
        ui = job.get("ui_test_result") or {}
        evidence = (job.get("check_source") != "published" and not job.get("probe")
                    and (kind == "test" or (kind == "ui_test" and not ui.get("partial") and not ui.get("probe"))))
        remote = any(t.get("where") == "sidekick" for t in job.get("phase_timings") or [])
        detail["check"] = {"kind": kind, "profile": job.get("feature_profile"),
                           "threads": (CONFIG.get("scheduler") or {}).get("test_threads", executor_module.TEST_THREADS) if kind in {"test", "python_test"}
                           else (CONFIG.get("scheduler") or {}).get("cargo_build_jobs", int(executor_module.CARGO_BUILD_JOBS)),
                           "where": "sidekick" if remote else "server", "counts_as_evidence": evidence}
    if job.get("status") in {"failed", "stale", "cancelled", "uncertain", "interrupted"}:
        failing = next((s["name"] for s in steps if s["state"] == "failed"), None) or next(
            (s["name"] for s in reversed(steps) if s["state"] != "upcoming"), None)
        retries = job.get("step_retries") or []
        detail["failure"] = {"step": failing,
                             "first_error": clean(failure_summary(str(job.get("reason") or ""), 240)) if job.get("reason") else None,
                             "broker_fault_retried": ("; ".join("%s attempt %s (%s)" % (r.get("step"), r.get("attempt"), r.get("fault"))
                                                                for r in retries[-3:]) if retries else None)}
    return detail

def container_mounts(runner, ids, batch=32):
    """Read only container mounts in bounded batches; full inspect bodies exceed the payload cap."""
    rows = []
    for start in range(0, len(ids), batch):
        body = runner.command(["docker", "inspect", "--format", "{{json .Mounts}}", *ids[start:start + batch]],
            timeout=10, private_raw=True)
        for line in body.splitlines():
            if line.strip():
                rows.extend(json.loads(line))
    return [Path(row["Source"]).resolve() for row in rows if isinstance(row, dict) and row.get("Source")]


TERMINAL_JOB_STATUS = {"completed", "cancelled"}
PINNED_JOB = "4f605f3b-4444-4447-a511-3a9d4b9677df"


def terminal_scratch_jobs(jobs, work, now=None, failed_after=86400):
    """Return terminal jobs whose rebuildable scratch is unreferenced and unpinned.

    A failed job counts once it finished failed_after seconds ago, past any same-task retry.
    A finished job whose task the registry has since trimmed has no item and counts too."""
    now = time.time() if now is None else now
    retained = {PINNED_JOB}
    completed = sorted((job for job in jobs.values() if job.get("status") == "completed"),
        key=lambda job: job.get("created_at", 0), reverse=True)[:2]
    retained.update(job.get("job_id", "") for job in completed)
    for job in jobs.values():
        resume = job.get("packaging_resume") or {}
        proof = job.get("legacy_image_proof") or (job.get("lineage") or {}).get("legacy_image_proof") or {}
        for source in (resume.get("source_job_id"), proof.get("source_job_id")):
            while isinstance(source, str) and source and source not in retained:
                retained.add(source)
                source = ((jobs.get(source) or {}).get("packaging_resume") or {}).get("source_job_id")
    output = []
    for job_id, job in jobs.items():
        expired_failure = job.get("status") == "failed" and now - job.get("finished_at", now) >= failed_after
        if (job.get("status") not in TERMINAL_JOB_STATUS and not expired_failure) or job_id in retained:
            continue
        item = next((value for value in work.values() if value.get("job_id") == job_id
            or (job.get("task_id") and value.get("task_id") == job.get("task_id"))), {})
        if item.get("status") == "open":
            continue
        notice = item.get("leftover_notice") or {}
        if notice and notice.get("reviewed_at") is None:
            continue
        output.append((job_id, item))
    return sorted(output, key=lambda pair: pair[0])


class Broker:
    """Authenticate callers and durably coordinate isolated source, releases, recovery and ownership."""

    @property
    def audit(self):
        """The audit store, opened on first use so the broker starts before audit.py is installed."""
        if self._audit is None:
            with self._audit_lock:
                if self._audit is None:
                    self._audit = LockedAudit(audit_sibling().AuditStore(self.work_dir / "audit.sqlite"), self._audit_lock)
        return self._audit

    def __init__(self, state=STATE, runner=None, recover=True):
        self.state = Path(state)
        if self.state.is_symlink():
            raise ValueError("symlink job state forbidden")
        self.state.mkdir(parents=True, exist_ok=True, mode=0o700)
        os.chmod(self.state, 0o700)
        self.lease = os.open(self.state / "broker.lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
        try:
            fcntl.flock(self.lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            os.close(self.lease)
            raise ValueError("development build broker already running")
        self.runner = runner or Runner()
        self.lock = BrokerLock()
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=CONFIG.get("scheduler",{}).get("max_phases",4)if CONFIG.get("scheduler",{}).get("mode")=="enforce"else 1,thread_name_prefix="job-runner")
        self.ui_pool = concurrent.futures.ThreadPoolExecutor(max_workers=1,thread_name_prefix="ui-runner")
        self.deploy_lock = threading.RLock()
        self.active_ui = None
        self.jobs = {}
        self.job_cancellations = {}
        self.queue_index = {}
        self.requests = {}
        self.active = None
        self.active_jobs=set()
        self.check_runs={}
        self.stopping = False
        self.maintenance_file=self.state/"coordination/maintenance.json"
        self.workspace_leases={}
        self.work_dir = self.state / "coordination"
        if self.work_dir.is_symlink():
            raise ValueError("symlink coordination state forbidden")
        self.work_dir.mkdir(mode=0o700, exist_ok=True)
        self.work_path = self.work_dir / "items.json"
        if self.work_path.is_symlink():
            raise ValueError("symlink coordination receipt forbidden")
        saved = json.loads(self.work_path.read_text()) if self.work_path.exists() else {}
        if not isinstance(saved, dict) or len(saved) > 1000:
            raise ValueError("invalid coordination registry")
        self.work = WorkTable(saved)
        self.performance = performance.Performance(self)
        self.production = production.Production(self, self.state, CONFIG["checkout_root"], executor_module.RUST, release)
        self.scheduler=scheduler_module.Scheduler(self,CONFIG)
        # Steward event log (docs/broker-steward.md); root-run scripts leave their events in the spool folder.
        self.event_spool=self.work_dir/"events-spool"
        self._job_seen=None
        self._event_lock=threading.Lock()
        try:
            self.events=scheduler_module.ownership.EventLog(self.work_dir/"events.sqlite")
            if self.event_spool.is_symlink():raise PermissionError("Event spool symlink")
            self.event_spool.mkdir(mode=0o700,exist_ok=True)
        except Exception as error:  # noqa: BLE001 - the broker runs without its event log rather than not at all
            self.events=None
            print("Steward event log unavailable: "+type(error).__name__,flush=True)
        self._audit = None
        self._audit_lock = threading.RLock()
        # mark_not_installed compares it with a host-only release's creation time.
        self.broker_started_at = time.time()
        self.resources=resource_module.Resources(self.state,self.runner,CONFIG.get("scheduler",{}))
        self.runner.resources=self.resources
        self.runner.retention_enabled=CONFIG.get("scheduler",{}).get("task_aware_cleanup",False)
        self.runner.observation_lock=self.lock
        self.runner.resource_progress=self._resource_progress
        self.runner.executor=executor_module.Executor(self.runner,self.resources,CONFIG)
        self.package_cache=packaging_cache_module.PackagingCache(self,CONFIG,release.entries,context_digest)
        self.runner.package_cache=self.package_cache
        self.resources.start()
        self.publication_targets=TARGETS
        self.local_workspace=LOCAL_WORKSPACE
        self.ui_publication=ui_publication_module.UIPublication(self,release,context_digest,CONTEXT,ASSET_ROOT,ui_policy_module,scrub=lambda text:scrub(text,self.runner.secrets))
        self.work_activity = {key: self._work_content(item) for key, item in self.work.items()}
        for path in sorted(self.state.glob("*.json")):
            if path==self.maintenance_file:continue
            if path.is_symlink():
                raise ValueError("symlink receipt forbidden")
            job = json.loads(path.read_text())
            if not re.fullmatch(r"[0-9a-f-]{36}", job.get("job_id", "")):
                raise ValueError("invalid durable job")
            self.jobs[job["job_id"]] = job
            self.requests[job["request_key"]] = job["job_id"]
        # Seed what the event log has seen, so a restart logs only the changes recovery makes, not every old job.
        self._job_seen={job_id:scheduler_module.ownership.job_snapshot(job)for job_id,job in self.jobs.items()}
        # A stopped job's leftover recovery_required row blocks every admission; clear the ones whose containers are gone (issue 325).
        for job in list(self.jobs.values()):
            if job.get("status")in("cancelled","failed","completed","stale")and not job.get("effects_started"):
                try:self.resources.reconcile_stopped(job)
                except Exception as error:broker_log(f"job {job['job_id']} orphan phase cleanup deferred: {type(error).__name__}")
        self.log_event("broker_restart",detail={"jobs":len(self.jobs),"queued":sum(j.get("status")=="queued"for j in self.jobs.values())})
        if recover:
            adopted = sorted((job for job in self.jobs.values()
                              if job.get("operator_adopted_at")),
                             key=lambda row: row.get("finished_at", 0))
            if adopted:
                latest = adopted[-1]
                superseded = any(job["status"] == "completed" and job.get("effects_started")
                                 and job.get("finished_at", 0) > latest.get("finished_at", 0)
                                 for job in self.jobs.values())
                if not superseded and not self._runtime_release_matches(latest):
                    latest.pop("operator_adopted_at", None)
                    self._save(latest)
        if recover:
            for job in self.jobs.values():
                if job.get("check_task") == "merge_precheck" and job["status"] in ("queued", "running"):
                    job.update(status="cancelled", phase="finished", finished_at=time.time(),
                               reason="broker restarted; an ahead-of-time check is never replayed")
                    self._save(job)
                    continue
                if job.get("merge_members") and job["status"] in ("queued", "running") and not job.get("effects_started"):
                    # A merged build never replays: its members rebuild from their own drafts (_merge_sweep).
                    job.update(status="interrupted", finished_at=time.time(),
                               reason="broker restarted before the merged build changed anything; its members rebuild")
                    self._save(job)
                    continue
                # A queued job that never started did nothing, so it stays queued across a restart
                # (a broker install's drain) and starts again; one asked to cancel is still cancelled.
                if job["status"] == "queued" and not job.get("cancel_request") and scheduler_module.never_started(job):
                    continue
                # A check has no live effect: once its old containers are gone it is queued again and
                # _start_next rebuilds it from the draft, so a broker install never waits for one.
                if (job["status"] == "running" and job.get("operation") == "check" and not job.get("effects_started")
                        and not job.get("cancel_request") and self._remove_job_containers(job["job_id"])
                        and self._clear_check_scratch(job["job_id"])):
                    # Its containers are gone, so its fenced phase row is dead; left in place it blocked
                    # the requeued check's own admission (issue 325).
                    self.resources.release_dead(job["job_id"], "Check requeued after a broker restart; its containers were removed")
                    # requeued_after_restart: it may still hold the sidekick from its first run (executor.free_own_hold).
                    job.update(status="queued", phase="queued_check", reason="broker restarted; check queued again", requeued_after_restart=True)
                    self._save(job)
                    continue
                if (job["status"] == "running" and job.get("phase") == "batched_waiting"
                        and scheduler_module.merge_member(job) and (job.get("merge") or {}).get("group") in self.jobs):
                    continue  # waits in a merged build: settled from the group's own outcome (_merge_sweep)
                if job["status"] in ("queued", "running") and not (
                        job.get("isolated") and job["status"] == "queued"):
                    # A restart never repeats a build or external mutation.
                    job["status"] = ("uncertain" if job.get("effects_started") or job["operation"] == "deploy"
                                     else "cancelled" if job.get("cancel_request") or scheduler_module.never_started(job)
                                     else "interrupted")
                    job["reason"] = ("broker restarted before the job started; nothing ran, finish again"
                                     if job["status"] == "cancelled" and scheduler_module.never_started(job)
                                     else "broker restarted before any deployment effect; nothing went live, "
                                          "reopen the task to finish again or abandon it"
                                     if job["status"] == "interrupted"
                                     else "broker restarted; no automatic replay")
                    if job["status"] == "uncertain" and self._reconcile(job):
                        job["status"] = "completed"
                        job["reason"] = "recovered matching healthy deployment"
                    self._save(job)
        if recover:
            for job in self.jobs.values():
                if job.get("batch_members") and job["status"] not in ("queued", "running"):
                    self._mirror_batch(job)
            self.scheduler.migrate_legacy()
            self._start_next()
            self._watch_parked()

    scheduler_entries=staticmethod(lambda blob:release.entries(blob,context_digest))
    scheduler_extract=staticmethod(lambda root,blob:release.extract(root,blob,context_digest))
    scheduler_digest=staticmethod(lambda blob:context_digest(blob)[0])
    scheduler_task_snapshot=staticmethod(lambda root:release.snapshot(root,TASK_CONTEXT,context_digest))
    def scheduler_preserve_inspection(self,blob,tree):
        """Copy only previously authorized read-only inspection snapshots into the new private generation."""
        if not tree.exists():return blob
        current=release.entries(blob,context_digest)
        previous=release.entries(release.snapshot(tree,TASK_CONTEXT,context_digest),context_digest)
        current.update({name:value for name,value in previous.items()if release.inspection_path(name)})
        return release.archive(current,context_digest)
    def scheduler_verify_health(self):
        """Completion validates actual retained consumers, not only a past successful job flag."""
        for name in TARGETS:
            current=self.runner.inspect(name)
            if not self.runner.healthy(name,current["Image"]):raise ValueError("Current consumer unhealthy")

    def _resource_progress(self,job):
        """Publish bounded phase admission details under normal durable job serialization."""
        with self.lock:self._save(job)

    def _save(self, job):
        job["status_updated_at"] = time.time()
        path = self.state / (job["job_id"] + ".json")
        # Phase threads can save the same job at once: each save writes its own temporary file, or
        # the first rename would take the other's file and fail it (job left uncertain).
        temporary = self.state / (job["job_id"] + ".tmp-" + uuid.uuid4().hex)
        for attempt in range(8):
            # An overlapping phase thread may add a key mid-serialization; retry the snapshot.
            try:
                data = canonical(job)
                break
            except RuntimeError:
                if attempt == 7:
                    raise
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        try:
            with os.fdopen(fd, "wb") as stream:
                stream.write(data)
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary, path)
        except BaseException:
            temporary.unlink(missing_ok=True)
            raise
        directory = os.open(self.state, os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
        # Called on the class so a bare broker without the event log (tests, tools) still saves.
        Broker._job_event(self, job)

    @staticmethod
    def event_owner(item):
        """The task label and owning session an event names for a task item; empty without one."""
        if not item:return {}
        fields={"task":item.get("task_id"),"session_name":task_session(item),
                "session_id":(item.get("provenance")or{}).get("session_id")or item.get("workspace")}
        return {k:v for k,v in fields.items()if v}

    def log_event(self,kind,item=None,job=None,detail=None,**names):
        """Append one steward event naming the task and its owning session; never raises, returns the event id or None."""
        if getattr(self,"events",None)is None:return None
        try:
            if item is None and job is not None:item=self.work.get(job.get("ownership_id"))
            fields={**self.event_owner(item),**{k:v for k,v in names.items()if k in {"task","session_name","session_id"}and v}}
            if job is not None:
                fields.setdefault("task",job.get("task_id"));fields.setdefault("session_id",job.get("workspace"))
            return self.events.record(kind,job=job.get("job_id")if job else None,detail=detail,**fields)
        except Exception:  # noqa: BLE001 - evidence only
            return None

    def _job_event(self,job):
        """Log what a saved job changed: created, queued (and behind what), stage start and end, terminal, revoked."""
        if getattr(self,"_job_seen",None)is None:return
        try:
            with self._event_lock:
                previous=self._job_seen.get(job["job_id"])
                events,current=scheduler_module.ownership.job_events(previous,job)
                self._job_seen[job["job_id"]]=current
            for kind,detail in events:self.log_event(kind,job=job,detail=detail)
            # A release that ended (or an uncertain one cleared) may unblock other tasks; tell them off the save path.
            if previous and previous[0]!=current[0] and current[0] in {"completed","failed","cancelled"}and job.get("task_id")and job.get("operation")!="check":
                notice=threading.Thread(target=self._notify_unblocked,args=(job,previous[0]=="uncertain"),daemon=True)
                self._notices=[t for t in self.__dict__.get("_notices",[])if t.is_alive()]+[notice];notice.start()
        except Exception:  # noqa: BLE001 - a save never fails on its event
            pass

    def steward_tick(self):
        """Once a minute: record the installer and timer events left in the spool folder, age out old events, then
        check the detector rules and update incidents."""
        if getattr(self,"events",None)is None:return 0
        def owner(detail):
            tree=detail.get("tree")
            # The installer refused over another task's uncommitted install: note that task's board.
            holder=detail.get("holder_task")
            if isinstance(holder,str)and holder:
                try:self.scheduler.board.call({"action":"post","author":"broker","verified":True,"to_task":holder,
                    "text":("A broker install of tree %s was refused because your uncommitted install is live; finish your release so it commits, "
                            "or abandon the task, to let it proceed."%(str(tree)[:12]))[:1000]})
                except Exception:pass
            return self.event_owner(self.work.get(tree)if isinstance(tree,str)else None)
        count=self.events.ingest(self.event_spool,resolve=owner)
        self.events.prune()
        self.steward_detect()
        return count

    def steward_policy(self):
        """Detector thresholds: the scheduler JSON steward section over the built-in defaults."""
        policy=CONFIG.get("scheduler",{}).get("steward")
        return {**scheduler_module.ownership.STEWARD_DEFAULTS,**(policy if isinstance(policy,dict)else{})}

    def steward_job(self,job,now):
        """The parts of a job the detector reads, with its task's owning session and how long it has shown no progress."""
        owner=self.event_owner(self.work.get(job.get("ownership_id")))
        return {"job_id":job["job_id"],"task":owner.get("task")or job.get("task_id"),"session_name":owner.get("session_name"),
                "session_id":owner.get("session_id")or job.get("workspace"),"status":job.get("status"),"phase":job.get("phase"),
                "waiting_reason":job.get("waiting_reason"),"queued_since":job.get("queued_at")or job.get("created_at"),
                "revoked":bool(job.get("revoked")),"revoked_at":job.get("revoked_at")or job.get("status_updated_at"),
                "revoke_reason":job.get("revoke_reason"),"idle_seconds":idle_seconds(job,now),"operation":job.get("operation"),
                "finished_at":job.get("finished_at")or job.get("status_updated_at"),"inputs_sha256":job.get("inputs_sha256")}

    _detect_lock=threading.Lock()
    # Checks the steward detector rules against open jobs and recent events and updates incidents.
    def steward_detect(self,now=None):
        """Run the detector once (each minute and after an app-reported event); never raises. Returns ids opened or reopened."""
        if getattr(self,"events",None)is None:return []
        own=scheduler_module.ownership
        try:
            with self._detect_lock:
                now=time.time()if now is None else now
                with self.lock:
                    live={i.get("task_id")for k,i in self.work.items()if i.get("task_id")and self.scheduler.live(k)}
                    busy=(self.active is not None or getattr(self,"active_ui",None)is not None
                          or any(j.get("status")=="running"for j in self.jobs.values()))
                    jobs=[self.steward_job(j,now)for j in self.jobs.values()
                          if j.get("status")in{"queued","running"}or(j.get("revoked")and j.get("status")not in own.TERMINAL_JOB)
                          or self.steward_dropped(j)]
                policy=self.steward_policy()
                found=own.detect(now,policy,jobs,self.events.recent(now-own.STEWARD_SCAN_SECONDS),
                                 self.events.recent(now-7*86400,kinds=("timer_heartbeat",)),live,busy,STALL_SECONDS)
                try:found.update(self._uncertain_incidents(now))
                except Exception:pass  # noqa: BLE001 - the queue-hold incident is advisory; the other rules stand
                try:found.update(self._helper_incidents(now))
                except Exception:pass  # noqa: BLE001 - advisory, like the others
                return self.events.sync_incidents(found,now,policy["reopen_window_seconds"])
        except Exception:  # noqa: BLE001 - detection is advisory; no broker path may fail on it
            return []

    STEWARD_ACTIONS={"note_owner","record","resubmit_check","kick_queue","link_fix"}
    # Actions that change broker state, each allowed only on an open incident of its own rule.
    STEWARD_ACTION_RULES={"resubmit_check":"check_dropped","kick_queue":"queued_idle"}
    # Check job fields a resubmitted check keeps; status, timing, log and results start fresh.
    RESUBMIT_FIELDS=("task_id","user_id","workspace","operation","check_task","check_timeout","check_signature","inputs_sha256",
        "access_fingerprint","summary","compiler_memory_cap","test_filter","feature_profile","lint_paths","changed_paths",
        "ui_test_selection","python_test_selection","check_source","ownership_id","test_group","test_repeat","test_run_timeout")

    def check_key(self,job):
        """The work key of the task a job belongs to."""
        return job.get("ownership_id")or hashlib.sha256(canonical([job.get("user_id"),job.get("workspace"),job.get("task_id")])).hexdigest()

    # Whether a broker restart cut off this check and it is still its open task's latest check (the check_dropped rule).
    def steward_dropped(self,job):
        if job.get("operation")!="check"or not scheduler_module.unstarted_interruption(job):return False
        key=self.check_key(job);item=self.work.get(key)
        return bool(item and item.get("status")=="open"and item.get("mode")=="isolated"
                    and item.get("last_check_job_id")==job["job_id"]and self.scheduler.live(key))

    def steward_inputs(self,key):
        """The current input digest of a task's draft."""
        return context_digest(release.snapshot(self.work_dir/"trees"/key,TASK_CONTEXT,context_digest))[0]

    # Queues a fresh copy of a check a broker restart cut off, only on the task's unchanged inputs (steward resubmit_check).
    def steward_resubmit_check(self,job_id):
        with self.lock:
            old=self.jobs.get(job_id)
            if not old or not self.steward_dropped(old):raise ValueError("The incident's check is no longer its task's latest dropped check")
            key=self.check_key(old);item=self.work[key]
            if any(j.get("status")in{"queued","running"}and self.check_key(j)==key for j in self.jobs.values()):
                raise ValueError("The task already has pending execution")
            if self.steward_inputs(key)!=old.get("inputs_sha256"):
                raise ValueError("The task changed since the check; use note_owner so its owner runs the check again")
            new=str(uuid.uuid4());now=time.time()
            job={k:old[k]for k in self.RESUBMIT_FIELDS if k in old}
            job.update(job_id=new,request_key="steward-"+new,status="queued",phase="queued_check",created_at=now,started_at=None,
                       images={},log="",phase_history=[],resubmitted_from=old["job_id"])
            if job.get("ownership_id"):
                value=self.scheduler.store.get(key);job.update(ownership_epoch=value["epoch"],source_generation=value["generation"])
            self.jobs[new]=job;self._save(job)
            item["last_check_job_id"]=new;self._save_work()
            # The normal queue path rebuilds the check from the task draft, as it does for a check queued across a restart.
            self._start_next()
            return {"job_id":new,"resubmitted_from":old["job_id"],"status":job["status"]}

    # Runs the scheduler once for a job queued while the broker is idle (steward kick_queue) and reports where the job stands.
    def steward_kick_queue(self,job_id):
        with self.lock:
            job=self.jobs.get(job_id)
            if not job or job.get("status")!="queued":raise ValueError("The incident's job is no longer queued")
            self._start_next()
            return {"job_id":job_id,"status":job.get("status"),**({"waiting_reason":job["waiting_reason"]}if job.get("waiting_reason")else{})}

    def steward_action(self,trusted,workspace,args):
        """An administrator (the Steward agent) records what it did about an incident. note_owner posts a board note on the
        blocked task (or target_task_id); resubmit_check queues a restart-dropped check again and notes its owner; kick_queue
        runs the scheduler for a job queued while idle; link_fix ties the incident to the fix task named by target_task_id.
        Every call logs a steward_action event naming the incident."""
        if not self.administrator(trusted):raise PermissionError("Administrator steward action required")
        if set(args)-{"incident_id","action","reason","target_task_id"}:
            raise ValueError("steward_action takes incident_id, action, reason and optional target_task_id")
        if args.get("action")not in self.STEWARD_ACTIONS:raise ValueError("action is note_owner, record, resubmit_check, kick_queue or link_fix")
        reason=args.get("reason")
        if not isinstance(reason,str)or not 1<=len(reason.strip())<=500:raise ValueError("reason is 1 to 500 characters")
        reason=reason.strip();incident_id=args.get("incident_id")
        if type(incident_id)is not int or incident_id<1:raise ValueError("incident_id is an incident number from broker_incidents")
        if "target_task_id"in args and(not isinstance(args["target_task_id"],str)or not 1<=len(args["target_task_id"])<=80):
            raise ValueError("target_task_id is a task label")
        if getattr(self,"events",None)is None:raise ValueError("Steward event log unavailable")
        incident=self.events.incident(incident_id)
        if incident is None:raise ValueError("Unknown incident")
        target=args.get("target_task_id",incident["task"]);note_id=None;job=None
        notify=args["action"]in{"note_owner","resubmit_check"}
        if args["action"]=="link_fix":
            if "target_task_id"not in args:raise ValueError("link_fix needs target_task_id: the fix task's label")
            with self.lock:known=any(i.get("task_id")==target for i in self.work.values())
            if not known:raise ValueError("Unknown target task")
            self.events.link_fix(incident_id,target)
        if notify:
            if not target:raise ValueError(args["action"]+" needs an incident with a task, or target_task_id")
            with self.lock:known=any(i.get("task_id")==target for i in self.work.values())
            if not known:raise ValueError("Unknown target task")
        rule=self.STEWARD_ACTION_RULES.get(args["action"])
        if rule:
            if incident["rule"]!=rule:raise ValueError("%s acts only on a %s incident"%(args["action"],rule))
            if incident["state"]!="open":raise ValueError("The incident is closed")
            act=self.steward_resubmit_check if args["action"]=="resubmit_check"else self.steward_kick_queue
            job=act((incident.get("detail")or{}).get("job"))
        text=reason if job is None else "%s (job %s, now %s)"%(reason,job["job_id"],job["status"])
        if notify:
            note=self.scheduler.board.call({"action":"post","author":"broker","verified":True,"to_task":target,
                "text":("Broker steward, incident %d (%s): %s"%(incident_id,incident["rule"],text))[:1000]})
            note_id=note.get("id")if isinstance(note,dict)else None
        event=self.log_event("steward_action",detail={"incident_id":incident_id,"rule":incident["rule"],"action":args["action"],
            "reason":reason,"target_task":target,"note_id":note_id,"job":job},task=incident["task"],session_name=session_name(trusted),session_id=workspace)
        self.events.note_action(incident_id,"%s: %s"%(args["action"],text[:300]),workspace,event)
        return {"recorded":event is not None,"event_id":event,**({"note_id":note_id}if note_id else{}),**({"job":job}if job else{})}

    # Fills each incident's fix task state and the commit of that task's latest completed release.
    def steward_fixes(self,incidents):
        with self.lock:
            for incident in incidents:
                task=incident.get("fix_task")
                if not task:continue
                item=next((i for i in self.work.values()if i.get("task_id")==task),None)
                done=[j for j in self.jobs.values()if j.get("task_id")==task and j.get("operation")!="check"and j.get("status")=="completed"]
                last=max(done,key=lambda j:(j.get("finished_at")or j.get("created_at")or 0),default=None)
                incident["fix_task_state"]=item.get("status")if item else None
                incident["fix_commit"]=((last.get("rebuild_closeout")or{}).get("commit")or last.get("commit"))if last else None
        return incidents

    def steward_card(self):
        """The Builds page Steward card data, or None without an event log."""
        if getattr(self,"events",None)is None:return None
        try:
            card=self.events.steward_card()
            self.steward_fixes(card["open"]+card["recent_closed"])
            return card
        except Exception:  # noqa: BLE001 - the card is advisory
            return None

    STEWARD_APP_KINDS={"approval_opened","approval_decided","turn_needs_input","provider_error_stop"}
    def steward_request(self,name,trusted,workspace,args):
        """broker_events: administrators page the event log. steward_event: the app reports a chat event of the caller's own
        session; turn and provider-error events are kept only while that session owns an open task."""
        if name=="broker_events":
            if not self.administrator(trusted):raise PermissionError("Administrator event log read required")
            if set(args)-{"since","kind","task_id","job_id","session_id","limit","offset"}:
                raise ValueError("broker_events takes since, kind, task_id, job_id, session_id, limit and offset")
            if self.events is None:raise ValueError("Steward event log unavailable")
            return self.events.read(since=args.get("since"),kind=args.get("kind"),task=args.get("task_id"),job=args.get("job_id"),
                                    session_id=args.get("session_id"),limit=args.get("limit",50),offset=args.get("offset",0))
        if name=="broker_incidents":
            if not self.administrator(trusted):raise PermissionError("Administrator incident read required")
            if set(args)-{"state","since","limit","offset","rule","task_id"}:
                raise ValueError("broker_incidents takes state, since, limit, offset, rule and task_id")
            if self.events is None:raise ValueError("Steward event log unavailable")
            page=self.events.incidents(state=args.get("state","open"),since=args.get("since"),limit=args.get("limit",50),
                                       offset=args.get("offset",0),rule=args.get("rule"),task=args.get("task_id"))
            self.steward_fixes(page["incidents"])
            return page
        if name=="steward_action":return self.steward_action(trusted,workspace,args)
        if set(args)-{"kind","detail"}or args.get("kind")not in self.STEWARD_APP_KINDS:
            raise ValueError("steward_event takes kind ("+", ".join(sorted(self.STEWARD_APP_KINDS))+") and optional detail")
        detail=args.get("detail",{})
        if not isinstance(detail,dict)or len(canonical(detail))>4096:raise ValueError("steward_event detail is an object of at most 4 KB")
        with self.lock:
            owned=[i for k,i in self.work.items()if i.get("workspace")==workspace and i.get("user_id")==trusted["user_id"]and self.scheduler.live(k)]
        if not owned and args["kind"]in {"turn_needs_input","provider_error_stop"}:return {"recorded":False}
        item=max(owned,key=lambda i:i.get("last_activity_at")or 0)if owned else None
        event=self.log_event(args["kind"],item=item,detail={**detail,"open_tasks":[i.get("task_id")for i in owned][:10]},
                             session_name=session_name(trusted),session_id=workspace)
        if event is not None:self.steward_detect()
        return {"recorded":event is not None,**({"id":event}if event is not None else{})}

    @staticmethod
    def _work_content(item):
        return canonical({key: value for key, value in item.items()
            if key not in {"last_activity_at", "leftover_notice"}})

    def _save_work(self):
        for key, item in self.work.items():
            content = self._work_content(item)
            if self.work_activity.get(key) != content:
                item["last_activity_at"] = time.time()
                item.pop("leftover_notice", None)
                self.work_activity[key] = content
        temporary = self.work_dir / "items.tmp"
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "wb") as stream:
            stream.write(canonical(self.work))
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, self.work_path)
        directory = os.open(self.work_dir, os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)


    def _leftover_policy(self):
        """Operator-owned timing policy; never accept model-supplied timing."""
        path = self.work_dir / "leftover-notice-policy.json"
        if not path.exists() and not path.is_symlink():
            return {"stale_after_seconds": 86400}
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > 4096:
            raise ValueError("Leftover notice policy unavailable")
        value = json.loads(path.read_text())
        seconds = value.get("stale_after_seconds") if isinstance(value, dict) else None
        if (not isinstance(value, dict) or set(value) != {"stale_after_seconds"} or isinstance(seconds, bool)
                or not isinstance(seconds, int) or not 60 <= seconds <= 30 * 86400):
            raise ValueError("Invalid leftover notice policy")
        return value

    def _leftover_state(self, item, policy, now):
        if item.get("status") == "abandoned":
            return None
        job = self.jobs.get(item.get("job_id"), {})
        if item.get("status") == "open":
            last = item.get("last_activity_at", item.get("created_at", now))
            if now - last < policy["stale_after_seconds"]:
                return None
            return "stale_open", int(last)
        # The owning session may reopen or retry within the failure grace window,
        # as an operator would; only an outcome left unhandled after it is noticed.
        finished = job.get("finished_at", job.get("created_at", now))
        if (item.get("status") == "closed"
                and job.get("status") in {"failed", "interrupted", "uncertain", "stale"}
                and not job.get("operator_adopted_at")
                and now - finished >= self.scheduler.failure_grace):
            return job["status"], int(finished)
        return None

    def _reconcile_leftover_state(self, now=None):
        # Canonical broker receipts own notice revisions. No session database,
        # model invocation, source deletion or automatic release is involved.
        now = time.time() if now is None else now
        policy = self._leftover_policy()
        changed = False
        for key, item in self.work.items():
            state = self._leftover_state(item, policy, now)
            old = item.get("leftover_notice")
            if state is None:
                if old:
                    item.pop("leftover_notice", None)
                    changed = True
                continue
            status, since = state
            identity = hashlib.sha256(canonical([key, status, since,
                item.get("job_id"), item.get("last_activity_at", item.get("created_at")),
                policy["stale_after_seconds"]])).hexdigest()
            if old and old.get("id") == identity:
                continue
            task_id = item["task_id"]
            message = (f"Task {task_id} is inactive and retains unfinished work. "
                "Investigate its edits; abandon it only after preserving unique work."
                if status == "stale_open" else
                f"Task {task_id} has a {status} build. Investigate the retained work and "
                "reconcile its outcome before clearing it.")
            item["leftover_notice"] = {"id": identity, "task_id": task_id,
                "job_id": item.get("job_id"), "status": status, "since": since,
                "observed_at": int(now), "notification": message,
                "retained_bytes": None}
            changed = True
        if changed:
            self._save_work()
        return policy

    def _leftover_views(self, trusted=None, workspace=None, administrator=False):
        rows = []
        for item in self.work.values():
            notice = item.get("leftover_notice")
            if not notice or notice.get("reviewed_at") is not None:
                continue
            if not administrator and not self._owned(item, trusted, workspace):
                continue
            row = dict(notice)
            row["summary"] = item.get("summary", "")[:200]
            row["origin"] = scheduler_module.operator_origin(item["user_id"], item.get("summary"))
            if administrator:
                row["user_id"] = item["user_id"]
                row["session_id"] = item["workspace"] if row["origin"] == "v3" else None
            rows.append(row)
        return sorted(rows, key=lambda row: (row["observed_at"], row["id"]), reverse=True)

    def _review_leftover(self, args, trusted, workspace):
        if set(args) != {"notice_id"} or not isinstance(args["notice_id"], str) or not re.fullmatch(r"[0-9a-f]{64}", args["notice_id"]):
            raise ValueError("Exact leftover notice identity required")
        self._incoming_lease(trusted)
        self._reconcile_leftover_state()
        administrator = self.administrator(trusted)
        for item in self.work.values():
            notice = item.get("leftover_notice", {})
            if notice.get("id") != args["notice_id"]:
                continue
            if not administrator and not self._owned(item, trusted, workspace):
                raise PermissionError("Leftover notice unavailable")
            if notice.get("reviewed_at") is None:
                notice["reviewed_at"] = int(time.time())
                self._save_work()
            # This acknowledges only this revision; artifacts and jobs are intact.
            return {"notice_id": notice["id"], "status": "reviewed"}
        raise ValueError("Leftover notice changed; refresh before reviewing")

    @timed("prune")
    def prune_check_caches(self, now=None):
        """Expire rebuildable outputs and terminal job scratch, never logs or job receipts."""
        now = time.time() if now is None else now
        def atomic_json(path, value):
            temporary = path.with_suffix(".tmp")
            with temporary.open("x") as output:
                json.dump(value, output)
                output.flush()
                os.fsync(output.fileno())
            os.replace(temporary, path)
        with self.lock:
            if self.stopping or self.active or self.active_ui or any(
                    j.get("status") in {"queued", "running", "needs_decision"}
                    for j in self.jobs.values()):
                return {"status": "deferred", "reason": "broker work active"}
            # External operator checks are outside our admission lock. Fail closed
            # on inventory errors; mounted cache directories are always pinned.
            processes = self.runner.command(["ps", "-eo", "comm="], timeout=5)
            if any(p.strip() in {"cargo", "rustc", "rustdoc", "buildx"}
                   for p in processes.splitlines()):
                return {"status": "deferred", "reason": "compiler active"}
            ids = self.runner.command(["docker", "ps", "-aq", "--filter", "name="+TARGETS[0]], timeout=5).split()
            mounts = [path for path in container_mounts(self.runner, ids)
                      if path != self.state.parent.resolve()]
            perf_mark("inventory")
            removed = []
            # The host terminal-artifact pruner shares this lock. Its task and
            # release retention remains independent from rebuildable cache expiry.
            with (self.state / ".v3-prune.lock").open("a") as pruning_lock:
                try:
                    fcntl.flock(pruning_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    return {"status": "deferred", "reason": "artifact pruning active"}
                candidates = []
                for base in (self.state / "checks", self.work_dir / "checks"):
                    if base.is_symlink() or not base.is_dir():
                        continue
                    for owner in sorted(base.iterdir()):
                        if owner.is_symlink() or not owner.is_dir():
                            continue
                        item = self.work.get(owner.name) or next((t for t in self.work.values()
                            if t.get("task_id") == owner.name), {})
                        for name in ("target", "cargo"):
                            candidates.append((owner / name, item, "rebuildable_check_cache"))
                checkout_target = self.state.parent / "target"
                if not checkout_target.is_symlink():
                    for name in ("debug", "release", "cargo-home", "session-naming-check/debug"):
                        candidates.append((checkout_target / name, {}, "rebuildable_checkout_cache"))
                policy = CONFIG.get("scheduler", {})
                for job_id, item in terminal_scratch_jobs(self.jobs, self.work, now,
                        policy.get("failed_scratch_retention_seconds", 86400)):
                    for area in ("execution", "checks"):
                        candidates.append((self.state / area / job_id, item, "terminal_job_scratch"))
                # Engine build folders outside seed_cache's receipt window are never read again.
                builds = self.state / "engine-component-builds"
                if builds.is_dir() and not builds.is_symlink():
                    keep = set()
                    for receipt in engine_components.selectable_receipts(ASSET_ROOT):
                        keep.add(json.loads(receipt.read_bytes()).get("input_key"))
                    for folder in sorted(builds.iterdir()):
                        if folder.name not in keep:
                            candidates.append((folder, {}, "unselectable_engine_build"))
                # Shared Cargo downloads: keep the two most recently used and any used lately.
                downloads = self.state / "cargo-dependencies"
                if downloads.is_dir() and not downloads.is_symlink():
                    def last_used(folder):
                        receipt = folder / "receipt.json"
                        return (receipt if receipt.is_file() and not receipt.is_symlink() else folder).lstat().st_mtime
                    sets = sorted((f for f in downloads.iterdir() if f.is_dir() and not f.is_symlink()),
                        key=last_used, reverse=True)
                    unused_after = policy.get("cargo_download_retention_seconds", 14 * 86400)
                    for folder in sets[2:]:
                        if now - last_used(folder) >= unused_after:
                            candidates.append((folder, {}, "unused_cargo_downloads"))
                # Superseded UI asset releases. Keep the current one, the one it replaced, any an
                # unfinished job could restore and the two newest.
                releases = ASSET_ROOT / "releases"
                if releases.is_dir() and not releases.is_symlink():
                    current = self.runner.current_asset_id()
                    keep = {current, (self.jobs.get(current) or {}).get("asset_previous")}
                    keep.update(j.get("asset_previous") for j in self.jobs.values()
                        if j.get("status") not in TERMINAL_JOB_STATUS)
                    folders = sorted((f for f in releases.iterdir() if f.is_dir() and not f.is_symlink()),
                        key=lambda f: f.stat().st_mtime, reverse=True)
                    keep.update(f.name for f in folders[:2])
                    for folder in folders:
                        if folder.name not in keep and (self.jobs.get(folder.name) or {}).get("status") in {"completed", "cancelled", "failed"}:
                            candidates.append((folder, {}, "superseded_ui_release"))
                for key, item in self.work.items():
                    if not self.scheduler.retention_allowed(key):
                        continue
                    clearance = item.get("retention_clearance", {})
                    job = self.jobs.get(item.get("job_id"), {})
                    if (not re.fullmatch(r"[a-f0-9]{64}", key) or item.get("status") != "closed"
                            or item.get("job_id") == "4f605f3b-4444-4447-a511-3a9d4b9677df"
                            or clearance.get("unique_work_preserved") is not True
                            or clearance.get("effects_reconciled") is not True
                            or now - clearance.get("at", now) < 7200
                            or clearance.get("job_digest") != hashlib.sha256(canonical(job)).hexdigest()):
                        continue
                    root = self.work_dir / "trees" / key
                    if root.is_symlink():
                        continue
                    if root.is_dir():
                        if context_digest(release.snapshot(root, TASK_CONTEXT, context_digest))[0] != clearance.get("source_digest"):
                            continue
                        candidates.append((root, item, "reconciled_task_source"))
                    elif not clearance.get("source_removed_at"):
                        continue
                    job_id = item.get("job_id", "")
                    if re.fullmatch(r"[0-9a-f-]{36}", job_id):
                        candidates.append((self.state / job_id, item, "reconciled_job_artifacts"))
                perf_mark("candidates")
                for cache, item, kind in candidates:
                    if kind in {"reconciled_task_source", "reconciled_job_artifacts"} and not self.scheduler.retention_allowed(item["key"]):
                        continue
                    if any(parent.is_symlink() for parent in (cache, *cache.parents)) or not cache.is_dir():
                        continue
                    resolved = cache.resolve()
                    # The API mounts all of ui-assets to switch releases live; that mount pins nothing
                    # by itself, the exact release mounts under it do.
                    pins = [m for m in mounts if m != ASSET_ROOT.resolve()] if kind == "superseded_ui_release" else mounts
                    if any(resolved == m or resolved in m.parents or m in resolved.parents for m in pins):
                        continue
                    if kind in {"terminal_job_scratch", "unselectable_engine_build", "unused_cargo_downloads", "superseded_ui_release"}:
                        # Nothing writes here again (selection or job status decided that); a stat replaces the walk.
                        job = self.jobs.get(cache.name) or {}
                        newest = max(cache.stat().st_mtime, job.get("finished_at", 0),
                            item.get("last_activity_at", 0))
                        entries = 1
                    else:
                        newest = max(cache.stat().st_mtime, item.get("last_activity_at", 0))
                        entries = 0
                        for directory, dirs, files in os.walk(cache, followlinks=False):
                            for entry in (*dirs, *files):
                                entries += 1
                                newest = max(newest, (Path(directory) / entry).lstat().st_mtime)
                            if entries > 100000 or now - newest < 7200:
                                break
                    if entries > 100000 or now - newest < 7200:
                        continue
                    # Recheck external activity immediately before deletion.
                    processes = self.runner.command(["ps", "-eo", "comm="], timeout=5)
                    if any(p.strip() in {"cargo", "rustc", "rustdoc", "buildx"} for p in processes.splitlines()):
                        return {"status": "deferred", "reason": "compiler started", "removed": removed}
                    current_ids = self.runner.command(["docker", "ps", "-aq", "--filter", "name="+TARGETS[0]], timeout=5).split()
                    current_mounts = [path for path in container_mounts(self.runner, current_ids)
                        if path != self.state.parent.resolve()]
                    if kind == "superseded_ui_release":
                        current_mounts = [m for m in current_mounts if m != ASSET_ROOT.resolve()]
                    if any(resolved == m or resolved in m.parents or m in resolved.parents for m in current_mounts):
                        continue
                    size = int(self.runner.command(["du", "-s", "-B1", "--one-file-system", "--", str(cache)], timeout=10).split()[0])
                    receipt = {"path": str(cache.relative_to(self.state.parent)), "bytes": size,
                               "expired_at": now, "idle_seconds": now - newest,
                               "kind": kind}
                    # Persist intent before effects; receipts remain even
                    # when interruption leaves a partially removed cache.
                    receipts = self.state / "cache-pruning"
                    receipts.mkdir(exist_ok=True)
                    receipt_path = receipts / (uuid.uuid4().hex + ".json")
                    atomic_json(receipt_path, dict(receipt, status="removing"))
                    shutil.rmtree(cache)
                    if kind == "reconciled_task_source":
                        item["retention_clearance"]["source_removed_at"] = now
                        self._save_work()
                    atomic_json(receipt_path, dict(receipt, status="removed"))
                    removed.append(receipt)
                    if len(removed) >= 4:
                        return {"status": "completed", "removed": removed}
            return {"status": "completed", "removed": removed}

    @timed("leftovers")
    def live_patterns(self):
        """Patterns from the published release's live-files.json; empty before the first one."""
        path = ASSET_ROOT / "current" / release.LIVE_MANIFEST
        try:
            with path.open("rb") as stream:
                body = stream.read(64 * 1024 + 1)
        except FileNotFoundError:
            return ()
        if len(body) > 64 * 1024:
            raise ValueError("live-files.json exceeds limit")
        return release.live_patterns({release.LIVE_MANIFEST: (0o644, body)})

    def commit_live_files(self):
        """Keep live files readable by the app, then commit their in-place edits."""
        patterns = self.live_patterns()
        release.expose_live(Path(CONFIG["checkout_root"]), patterns)
        published = ASSET_ROOT / "current" / "v3"
        def released(path):
            target = published / path
            return target.read_bytes() if target.is_file() and not target.is_symlink() else None
        return self.runner.commit_live(patterns, released=released)

    def live_file_write(self, args):
        """Replace or delete (`delete: true`) one listed live file for the app, only if it still
        has the caller's digest."""
        delete = args.get("delete") is True
        if set(args) - {"path", "content", "expected_sha256", "delete"} or not isinstance(args.get("path"), str) \
                or args.get("delete") not in (None, True) or ("content" in args) == delete \
                or not (delete or isinstance(args["content"], str) and len(args["content"].encode()) <= 4 * 1024 * 1024):
            raise ValueError("bounded live file path and content (or delete) required")
        expected = args.get("expected_sha256")
        if expected is not None and not (isinstance(expected, str) and re.fullmatch(r"[0-9a-f]{64}", expected)):
            raise ValueError("invalid expected digest")
        name = "v3/" + args["path"]
        if not release.is_live(name, self.live_patterns()):
            raise ValueError("not a live file")
        body = None if delete else args["content"].encode()
        if body is not None and name.endswith(".json"):
            try:
                json.loads(body)
            except ValueError:
                raise ValueError("live JSON file is invalid") from None
        with self.runner.git_lock:
            digest = release.write_live(Path(CONFIG["checkout_root"]), args["path"], body, expected)
            journal_authorship("live_file", [(args["path"], digest, False)], {"user_id": "live-config"})
            return {"sha256": digest}

    def checkout_write(self, args, trusted):
        """A File Manager change in the checkout (release.checkout_write), made by the broker as the
        checkout owner for the signed-in administrator the app names, and journaled (stream D2).
        Only the app's own socket identity reaches this: operator callers are refused
        this name before the broker sees it."""
        if trusted.get("administrator") is not True:
            raise PermissionError("An administrator's File Manager request is required")
        with self.runner.git_lock:
            result, changes = release.checkout_write(str(SOURCE), args)
            journal_authorship("file_manager", changes, {"user_id": trusted["user_id"],
                                                         "session_id": trusted["session_id"]},
                               action=args["action"])
        return result

    def checkout_git(self, args, trusted):
        """One File Manager Git action on the checkout, run by the app's own Git code in a one-shot
        container as the operator account (stream D3). `git` is the page's request; `repository`
        the connection (with its token) for fetch, pull, push and settings, passed on stdin only."""
        if trusted.get("administrator") is not True:
            raise PermissionError("An administrator's File Manager request is required")
        request, repository = args.get("git"), args.get("repository")
        if (set(args) - {"git", "repository"} or not isinstance(request, dict)
                or request.get("action") not in CHECKOUT_GIT_ACTIONS
                or repository is not None and not isinstance(repository, dict)):
            raise ValueError("Unsupported File Manager Git action")
        body = canonical({"arguments": request, "trusted": {} if repository is None else {"repository": repository}})
        if len(body) > 1024 * 1024:
            raise ValueError("File Manager Git request too large")
        api = self.runner.inspect(TARGETS[0])
        import pwd
        owner = pwd.getpwnam(CONFIG["source_owner"])
        argv = ["docker", "run", "--rm", "-i", "--name", "webagent-checkout-git-" + uuid.uuid4().hex[:12],
                "--user", f"{owner.pw_uid}:{owner.pw_gid}", "--group-add", str(SOURCE.stat().st_gid),
                "--network", api["HostConfig"].get("NetworkMode") or "bridge", "--read-only", "--cap-drop", "ALL",
                "--security-opt", "no-new-privileges:true", "--pids-limit", "256", "--memory", "1g", "--cpus", "2",
                "--tmpfs", "/tmp:rw,nosuid,nodev,size=64m", "--mount", "type=bind,src=" + str(SOURCE) + ",dst=/code",
                "--entrypoint", "/usr/local/bin/webagent-v3", api["Image"], "--checkout-git"]
        lock = contextlib.nullcontext() if request["action"] in CHECKOUT_GIT_READS else self.runner.git_lock
        secrets = [*self.runner.secrets, *_strings(repository)]
        with lock:
            try:
                done = subprocess.run(argv, input=body, capture_output=True, timeout=CHECKOUT_GIT_SECONDS)
            except subprocess.TimeoutExpired:
                return {"status": "error", "uncertain": request["action"] not in CHECKOUT_GIT_READS,
                        "output": "File Manager Git timed out; inspect the repository before retrying"}
        reply = done.stdout.strip().splitlines()[-1:] if len(done.stdout) <= 4 * 1024 * 1024 else []
        try:
            value = json.loads(reply[0]) if reply else None
        except ValueError:
            value = None
        if done.returncode != 0 or not isinstance(value, dict):
            return {"status": "error", "uncertain": request["action"] not in CHECKOUT_GIT_READS,
                    "output": "File Manager Git failed: " + scrub(done.stderr.decode("utf-8", "replace"), secrets)[-300:]}
        if request["action"] == "git_ignore" and value.get("status") == "success":
            repo = request.get("repo") if request.get("repo") not in (None, "__root__") else ""
            journal_authorship("file_manager", [((repo + "/" if repo else "") + ".gitignore", None, False)],
                               {"user_id": trusted["user_id"], "session_id": trusted["session_id"]}, action="git_ignore")
        return value

    def checkout_git_owner(self, args, trusted):
        """Operator: make the checkout's `.git` writable by the operator account only (stream D3,
        BUILD-10): files the worker owned are replaced by copies the operator owns, the group becomes
        the operator's own, group write, setgid and access lists are removed. Reading stays open.
        Run after the release that moves File Manager Git to `checkout_git`."""
        if not trusted.get("local_caller"):
            raise PermissionError("Operator action required")
        if set(args) != {"action"}:
            raise ValueError("No arguments")
        import pwd
        owner = pwd.getpwnam(CONFIG["source_owner"])
        git_dir = SOURCE / ".git"
        changed = {"replaced": [], "chgrp": 0, "chmod": 0}
        with self.runner.git_lock:
            for path in [git_dir, *git_dir.rglob("*")]:
                info = path.lstat()
                if stat.S_ISLNK(info.st_mode):
                    continue
                if info.st_uid != owner.pw_uid:
                    if not stat.S_ISREG(info.st_mode):
                        raise PermissionError("Not owned by the operator: " + str(path.relative_to(SOURCE)))
                    copy = path.with_name("." + path.name + ".owner-" + uuid.uuid4().hex[:8])
                    shutil.copy2(path, copy)
                    os.replace(copy, path)
                    changed["replaced"].append(str(path.relative_to(SOURCE)))
                    info = path.lstat()
                if info.st_gid != owner.pw_gid:
                    os.chown(path, -1, owner.pw_gid, follow_symlinks=False)
                    changed["chgrp"] += 1
                mode = stat.S_IMODE(info.st_mode) & ~(stat.S_IWGRP | stat.S_IWOTH | stat.S_ISGID)
                if mode != stat.S_IMODE(info.st_mode):
                    os.chmod(path, mode)
                    changed["chmod"] += 1
            try:
                acl_removed = subprocess.run(["setfacl", "-R", "-b", str(git_dir)], capture_output=True,
                                             timeout=120).returncode == 0
            except FileNotFoundError:
                # Without setfacl the access lists stay in place: report the removal as failed.
                acl_removed = False
            # Without the shared access lists the operator's Git writes private files (its umask);
            # reading stays open to every account (the worker's repository watch and agents' Git
            # history reads), so Git creates them readable and existing ones become readable.
            subprocess.run(["git", "-C", str(SOURCE), "config", "core.sharedRepository", "0644"],
                           check=True, capture_output=True, timeout=30)
            changed["readable"] = 0
            for path in [git_dir, *git_dir.rglob("*")]:
                info = path.lstat()
                if stat.S_ISLNK(info.st_mode):
                    continue
                wanted = stat.S_IROTH | (stat.S_IXOTH if stat.S_ISDIR(info.st_mode) else 0)
                if stat.S_IMODE(info.st_mode) & wanted != wanted:
                    os.chmod(path, stat.S_IMODE(info.st_mode) | wanted | (stat.S_IRGRP | (stat.S_IXGRP if stat.S_ISDIR(info.st_mode) else 0)))
                    changed["readable"] += 1
        if not acl_removed:
            # Removing the access lists is a security step: never report the action done without it.
            raise RuntimeError("checkout_git_owner: removing .git access lists failed (setfacl -R -b missing or "
                               "failed); other accounts may keep write access. Install setfacl (acl package) "
                               "and run checkout_git_owner again.")
        changed["acl_removed"] = True
        return {"status": "done", **changed}

    def authorship_adopt(self, args, trusted):
        """Operator: record that the operator changed `paths` by hand (e.g. over SSH) and why."""
        if not trusted.get("local_caller"):
            raise PermissionError("Operator adoption required")
        paths, reason = args.get("paths"), args.get("reason")
        if (set(args) != {"action", "paths", "reason"} or not isinstance(paths, list) or not 1 <= len(paths) <= 200
                or not isinstance(reason, str) or not 1 <= len(reason) <= 500):
            raise ValueError("paths (1-200) and a reason are required")
        for path in paths:
            if not isinstance(path, str) or not 1 <= len(path) <= 1024 or path.startswith("/") \
                    or any(part in ("", ".", "..") for part in path.split("/")):
                raise ValueError("checkout-relative paths required")
        journal_authorship("adopted", [(path, None, False) for path in paths],
                           {"user_id": trusted["user_id"]}, reason=reason)
        return {"status": "adopted", "paths": len(paths)}

    def authorship_report(self, own):
        """Changed tracked checkout paths (not this task's `own`) with no journal entry newer than
        their last commit; mode from scheduler.authorship_gate ("report" by default)."""
        mode = CONFIG["scheduler"].get("authorship_gate", "report")
        if mode == "off":
            return {"mode": mode}
        status = subprocess.run(["git", "-C", str(SOURCE), "status", "--porcelain=v1", "-z", "--untracked-files=no"],
                                capture_output=True, timeout=30, check=True).stdout.decode("utf-8", "replace")
        changed, fields = [], status.split("\0")
        index = 0
        while index < len(fields):
            entry = fields[index]
            index += 1
            if len(entry) < 4:
                continue
            if entry[0] in "RC":
                index += 1  # the rename's source path follows
            path = entry[3:]
            if path not in own:
                changed.append(path)
        files, trees = authorship_latest()
        missing = []
        for path in sorted(changed)[:200]:
            journaled = max([files.get(path, 0)] + [at for prefix, at in trees.items()
                                                    if path == prefix or path.startswith(prefix + "/")])
            if not journaled:
                missing.append(path)
                continue
            committed = subprocess.run(["git", "-C", str(SOURCE), "log", "-1", "--format=%ct", "--", path],
                                       capture_output=True, timeout=10).stdout.decode().strip()
            if committed.isdigit() and int(committed) > journaled:
                missing.append(path)
        return {"mode": mode, "changed": len(changed), "unjournaled": missing[:50], "count": len(missing)}

    def reconcile_leftovers(self):
        # Disk accounting occurs outside the broker lock with a bounded budget.
        # Delayed counts are accepted only for the same still-unreviewed notice.
        with self.lock:
            self._reconcile_leftover_state()
            pending = [(key, dict(item["leftover_notice"])) for key, item in self.work.items()
                if item.get("leftover_notice", {}).get("retained_bytes") is None
                and item.get("leftover_notice") and item["leftover_notice"].get("reviewed_at") is None]
        perf_mark("state")
        for key, notice in pending[:4]:
            if not re.fullmatch(r"[0-9a-f]{64}", key):
                continue
            if notice.get("job_id") and not re.fullmatch(r"[0-9a-f-]{36}", notice["job_id"]):
                continue
            paths = [self.work_dir / "trees" / key, self.state / "checks" / key]
            if notice.get("job_id"):
                paths.append(self.state / notice["job_id"])
            paths = [path for path in paths if path.is_dir() and not path.is_symlink()]
            try:
                output = self.runner.command(["du", "-s", "-B1", "--one-file-system", "--",
                    *(str(path) for path in paths)], timeout=2) if paths else ""
                size = sum(int(line.split()[0]) for line in output.splitlines())
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
                continue
            with self.lock:
                current = self.work.get(key, {}).get("leftover_notice", {})
                if current.get("id") == notice["id"] and current.get("reviewed_at") is None:
                    current["retained_bytes"] = size
                    self._save_work()

    def _open_work(self):
        return [item for item in self.work.values() if item["status"] == "open"]

    # When the same chat session's last released task closed, or None; abandoned or failed tasks do not count.
    def _last_released_task(self, item):
        session = (item.get("provenance") or {}).get("session_id")
        if not session:
            return None
        return max((other["finished_at"] for other in self.work.values()
                    if other is not item and other.get("status") == "closed"
                    and self.jobs.get(other.get("job_id") or "", {}).get("status") == "completed"
                    and (other.get("provenance") or {}).get("session_id") == session
                    and isinstance(other.get("finished_at"), (int, float))), default=None)

    def _auto_schedule(self, item, trusted, workspace):
        if item.get("job_id") or self._open_work() or (self.active is not None or self.active_ui is not None):
            return item.get("job_id")
        pending = sorted(key for key, value in self.work.items() if value["status"] == "closed" and not value.get("job_id"))
        request_id = "auto-" + hashlib.sha256(canonical(pending)).hexdigest()
        job = self.handle({"name": "administrator_auto_build_deploy", "arguments": {
            "request_id": request_id, "expected_inputs_sha256": item["inputs_sha256"]},
            "workspace": workspace, "trusted": trusted})
        for key in pending:
            self.work[key]["job_id"] = job["job_id"]
        self._save_work()
        return job["job_id"]

    def _current_release_blob(self):
        completed = sorted((job for job in self.jobs.values()
                            if job.get("isolated") and (job["status"] == "completed"
                            or job.get("operator_adopted_at"))),
                           key=lambda job: (job.get("finished_at", job["created_at"]), job["job_id"]))
        if completed:
            job = completed[-1]
            path = self.state / job["job_id"] / "candidate.tar"
            # Retention can remove a release's folder; an older release would be a stale base.
            if not path.is_file():
                return self.runner.snapshot()
            blob = path.read_bytes()
            if context_digest(blob)[0] != job["inputs_sha256"]:
                raise ValueError("durable release input mismatch")
            return blob
        return self.runner.snapshot()

    def _release_id(self):
        """The job whose candidate _current_release_blob serves, without reading it."""
        best = None
        for job in self.jobs.values():
            if job.get("isolated") and (job["status"] == "completed" or job.get("operator_adopted_at")):
                key = (job.get("finished_at", job["created_at"]), job["job_id"])
                best = key if best is None or key > best else best
        return best[1] if best else None

    def _published_release_identity(self):
        """The published release's job ID and commit when known, captured when a release is admitted."""
        best = None
        selected = None
        for job in self.jobs.values():
            if job.get("isolated") and (job["status"] == "completed" or job.get("operator_adopted_at")):
                key = (job.get("finished_at", job.get("created_at")), job["job_id"])
                if best is None or key > best:
                    best, selected = key, job
        if selected is None:
            return {}
        commit = (selected.get("rebuild_closeout") or {}).get("commit") or selected.get("commit")
        return {"job_id": selected["job_id"], **({"commit": commit} if commit else {})}

    # Queued patches (2026-11-23). A blocked source apply stores its patch on the waiting task. After
    # each release the broker dry-runs it against the new source and leaves a board note on the task
    # once it stops fitting; a new apply from the task replaces it without losing the queue place
    # (the queue orders tasks, not requests). At the grant the patch is moved onto the refreshed tree
    # when it still fits cleanly, else refused with the claims held and the paths named.
    def _queue_patch(self, item, request_id, digest, patch, paths, inputs, base, base_at):
        queued = item.get("queued_patch")
        if not (queued and queued["request_sha256"] == digest
                and queued["acquisition_revision"] == item.get("acquisition_revision")):
            # The same request stored again (its acquisition revision moved) keeps its last dry run, so a
            # "no longer fits" note is not posted twice for one release (12-20, root-split-1 apply-4).
            kept = (queued or {}).get("fit") if (queued or {}).get("request_sha256") == digest else None
            item["queued_patch"] = {
                "request_id": request_id, "request_sha256": digest, "patch": patch,
                "patch_sha256": hashlib.sha256(patch.encode()).hexdigest(), "paths": paths,
                "inputs_sha256": inputs, "acquisition_revision": item.get("acquisition_revision"),
                "base": base, "base_at": base_at, "stored_at": time.time(), **({"fit": kept} if kept else {})}
            try:
                self.queued_patch_fits(only=item)
            except Exception:  # noqa: BLE001 - the dry run is advice; never turn a queue reply into an error
                pass
            self._save_work()
        queued = item["queued_patch"]
        return {"request_id": queued["request_id"], "paths": queued["paths"], "fit": queued.get("fit")}

    def _release_files_root(self, blob, paths, folder):
        """Write only the named files of a source archive under folder/v3 for a checked dry run."""
        files = blob_files(blob, paths)
        source = Path(folder) / "v3"
        for path, (mode, body) in files.items():
            target = source / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(body)
            target.chmod(mode)
        source.mkdir(exist_ok=True)
        return source, files

    def queued_patch_fits(self, only=None):
        """Dry-run each stored queued patch against the current release once per release."""
        items = [only] if only else [i for i in self.work.values()
                                     if i.get("status") == "open" and i.get("queued_patch")]
        if not items:
            return
        key, blob = self._release_id(), None
        if key is None:
            blob = self.runner.snapshot()
            key = "checkout:" + context_digest(blob)[0]
        todo = [i for i in items if (i["queued_patch"].get("fit") or {}).get("release") != key]
        if not todo:
            return
        blob = blob or self._current_release_blob()
        scratch = self.work_dir / "queued-fit"
        scratch.mkdir(parents=True, exist_ok=True)
        for item in todo:
            queued, previous = item["queued_patch"], item["queued_patch"].get("fit")
            with tempfile.TemporaryDirectory(dir=scratch) as folder:
                try:
                    # The patch was made on the task's draft, so check it where the grant will apply it: on the
                    # draft moved onto this release (rebase_draft's merge). The bare published file lacks the
                    # task's earlier edits, so every release looked like a break (12-20, root-split-1).
                    target = self._refreshed_draft_blob(item, blob)
                    source, files = self._release_files_root(target, queued["paths"], folder)
                    changed, reasons = queued_patch_fit(source, queued["patch"], queued["paths"],
                                                        queued["base"], file_digests(files))
                    # Another task may have shipped the same change: then the patch is already published.
                    published = bool(reasons) and queued_patch_published(source, queued["patch"])
                except release.SourceConflict as conflict:
                    # The draft itself no longer merges onto this release: the grant's refresh would stop there too.
                    names = sorted({row["path"].removeprefix("v3/") for row in conflict.conflicts})
                    changed, published = names, False
                    reasons = {name: "your draft and this release changed the same lines" for name in names}
                except (ValueError, OSError) as error:
                    changed, reasons, published = [], {"(patch)": "dry run failed: " + str(error)[:160]}, False
            fit = {"release": key, "fits": not reasons, "changed": changed, "reasons": reasons, "at": time.time(),
                   **({"already_published": True} if published else {})}
            queued["fit"] = fit
            if published and not (previous or {}).get("already_published"):
                text = (f"Release {key[:8]} already contains your queued patch (request {queued['request_id']}): "
                        "nothing is left to apply. Do not resend it; abandon this task if it has no other work.")
                try:
                    self.scheduler.board.call({"action": "post", "author": "broker", "verified": True,
                                               "to_task": item["task_id"], "text": text})
                except ValueError:
                    pass  # Board away: the fit still comes back with every queued apply.
            elif reasons and not published and (previous is None or previous.get("fits")):
                where = "; ".join(f"{p} ({r})" for p, r in sorted(reasons.items()))[:450]
                text = (f"Release {key[:8]} changed files your queued patch (request {queued['request_id']}) needs, "
                        f"and it no longer fits: {where}. Send a corrected patch now with a new request_id "
                        "(same task and expected_inputs_sha256, made on the current published files): it replaces "
                        "the queued one and keeps your place. Otherwise your turn's apply is refused with the claims held.")[:1000]
                try:
                    self.scheduler.board.call({"action": "post", "author": "broker", "verified": True,
                                               "to_task": item["task_id"], "text": text})
                except ValueError:
                    pass  # Board away: the fit still comes back with every queued apply.
        self._save_work()

    def _refreshed_draft_blob(self, item, live):
        """The task's draft moved onto live source without writing it (rebase_draft's three-way merge), or live
        itself for a task without a private tree. Raises release.SourceConflict when the draft no longer merges."""
        if not item.get("workspace_path"):
            return live
        tree = Path(item["workspace_path"]).parent
        base = (tree / "baseline.tar").read_bytes()
        draft = release.snapshot(tree, TASK_CONTEXT, context_digest)
        merged, _ = release.candidate(base, draft, live, context_digest, allow_empty=True,
                                      checkout=self._checkout_live(), keep_deletes=True)
        return merged

    def _inspect_against_release(self, patch):
        """Check a replacement queued patch against the current release, not the waiting tree."""
        blob = self._current_release_blob()
        scratch = self.work_dir / "queued-fit"
        scratch.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as folder:
            source, files = self._release_files_root(blob, list(patch_sections(patch)), folder)
            paths, patch = inspect_source_patch_corrected(source, patch)
        return paths, patch, file_digests(files)

    def _base_commits(self, paths, since):
        """Checkout commits since the task's old base that touched these paths (bounded, best effort)."""
        checkout = getattr(self.runner, "source", None)
        if not paths or checkout is None:
            return []
        env = {"PATH": "/usr/bin:/bin", "HOME": "/tmp", "LANG": "C.UTF-8", "GIT_CONFIG_NOSYSTEM": "1",
               "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_OPTIONAL_LOCKS": "0"}
        try:
            result = subprocess.run(["git", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "log",
                                     "-n", "20", "--format=%h %s", f"--since=@{int(since)}", "--", *paths],
                                    cwd=checkout, env=env, capture_output=True, timeout=20)
        except (OSError, subprocess.SubprocessError):
            return []
        if result.returncode:
            return []
        return [line[:160] for line in result.stdout.decode("utf-8", "replace").splitlines()[:20]]

    # A task base behind a promoted release: the released files it likely reads.
    def _base_behind_report(self, live, base, task, changed, since=None):
        """Promoted releases since the task's base (finished after `since`) that changed files the task likely reads."""
        live_files = release.entries(live, context_digest)
        patterns = release.live_patterns(live_files)
        base_files = release.entries(base, context_digest)
        task_files = release.entries(task, context_digest)
        own = sorted(p for p in changed if p in task_files)
        own_names = {p.removeprefix("v3/") for p in own}
        folders = {p.rsplit("/", 1)[0] for p in own_names if "/" in p}
        hits = {}
        for path, entry in sorted(live_files.items()):
            # Live files: the base holds the checkout's bytes and admission merges against the checkout.
            if path in own or path.startswith("v3/data/") or release.inspection_path(path) or release.is_live(path, patterns):
                continue
            if base_files.get(path) == entry:
                continue
            name = path.removeprefix("v3/")
            folder = name.rsplit("/", 1)[0] if "/" in name else ""
            if folder and folder in folders:
                hits[path] = ("same_folder", None)
                continue
            # Only a full path or full filename counts as a reference; a bare name stem matched ordinary words.
            needles = {name.encode(), name.rsplit("/", 1)[-1].encode()}
            # Build-service source names nearly every app path and Markdown only mentions files, so neither counts as reading one.
            for source in (s for s in own if not s.startswith("v3/build-service/") and not s.endswith(".md")):
                body = task_files[source][1][:262144]
                if any(needle in body for needle in needles):
                    hits[path] = ("referenced_by_task_edit", source.removeprefix("v3/"))
                    break
        if not hits:
            return None
        releases = {}
        for job in self.jobs.values():
            if not self._job_promoted(job) or (since is not None and (job.get("finished_at") or 0) <= since):
                continue
            paths = sorted(p for p in job.get("changed_paths", []) if p in hits)
            if paths:
                releases[job["job_id"]] = {"job_id": job["job_id"], "task_id": job.get("task_id"),
                                           "finished_at": job.get("finished_at"),
                                           "paths": [p.removeprefix("v3/") for p in paths]}
        if since is not None:
            # Only files a release after the task began changed; others differ for reasons a new task would not fix.
            after = {p for row in releases.values() for p in row["paths"]}
            hits = {path: why for path, why in hits.items() if path.removeprefix("v3/") in after}
            if not hits:
                return None
        rows = []
        for path, (reason, source) in sorted(hits.items()):
            row = {"path": path.removeprefix("v3/"), "reason": reason}
            if source:
                row["referenced_by"] = source
            rows.append(row)
        ordered = sorted(releases.values(), key=lambda row: row["finished_at"] or 0)
        return {"status": "base_behind_release", "total": len(hits), "files": rows[:10],
                "releases_total": len(ordered), "releases": ordered[-5:],
                "guidance": ("This task's base is behind a promoted release that changed files it likely reads but did not edit. "
                             "Preflight/synchronization compares checkout vs deployed release, not this task's base. "
                             "Begin a new task from the current release and reapply this task's edits (or copy the changed files), "
                             "then run preflight/ui_test again. Do not finish this task assuming it includes those released changes.")}

    def _sync_report(self, live, candidate, changed, offset=0, base=None):
        return release.checkout_drift(live, self.runner.snapshot(), candidate,
                                      changed, context_digest, offset, base)

    def _other_task_row(self, item):
        """Read-only view of a task this caller does not own: status, owning session, latest job and its queue place."""
        job = self.jobs.get(item.get("job_id")) if isinstance(item.get("job_id"), str) else None
        row = {"task_id": item.get("task_id"), "status": item.get("status"), "summary": str(item.get("summary") or "")[:120],
               "session": self.scheduler.session(item.get("key")), "read_only": True}
        if job:
            row.update(job_id=job["job_id"], job_status=job.get("status"), phase=job.get("phase"))
            if job.get("status") == "queued": row["queue"] = self._queue_block(job)
            commit = release_commit(job)
            if commit: row["release_commit"] = commit
        return row

    def _notify_unblocked(self, job, was_uncertain):
        """#308/#292: a release ended or an uncertain one was cleared; post on the board of every task it was blocking.

        Blocked tasks: those whose broker install was refused over this task's install in the last day, and,
        when an uncertain release held the queue, every task with a queued job. Board notes wake their chats."""
        label = job.get("task_id")
        targets = {}
        try:
            for row in self.events.read(kind="install_refused", since=time.time() - 86400, limit=200)["events"]:
                d = row.get("detail") or {}
                if d.get("holder_task") == label or any(isinstance(h, dict) and h.get("task_id") == label for h in d.get("holders") or []):
                    if row.get("task"): targets[row["task"]] = "your broker install was refused over its install; install again now"
        except Exception:  # noqa: BLE001 - notification only
            pass
        if was_uncertain:
            for other in list(self.jobs.values()):
                if other.get("status") == "queued" and other.get("task_id"):
                    targets.setdefault(other["task_id"], "it held the release queue; your queued job can run now")
        open_tasks = {i.get("task_id") for i in self.work.values() if i.get("status") == "open"} | {
            j.get("task_id") for j in self.jobs.values() if j.get("status") == "queued"}
        how = "was cleared" if was_uncertain else ("committed" if job.get("status") == "completed" else "ended " + str(job.get("status")))
        for task, next_step in targets.items():
            if task == label or task not in open_tasks: continue
            text = ("Automatic: task %s's release %s %s: %s." % (label, job["job_id"][:8], how, next_step))[:1000]
            try: self.scheduler.board.call({"action": "post", "author": "broker", "verified": True, "to_task": task, "text": text})
            except Exception: pass  # noqa: BLE001

    def _task_lookup(self, task_id, trusted, workspace):
        """Resolve a task label or the 64-hex id that status/takeover_preview return.

        A key is accepted only when it names a registered work item; a label keeps the
        caller/workspace namespace, so one caller cannot select another's task by label.
        """
        if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
            raise ValueError("bounded task_id required")
        if re.fullmatch(r"[a-f0-9]{64}", task_id) and task_id in self.work:
            item = self.work[task_id]
            return item.get("key", task_id), item
        key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
        item = self.work.get(key)
        # A taken-over task is found under the taking chat's key; its draft folder keeps the task's own key.
        return (item.get("key", key) if item else key), item

    @staticmethod
    def _job_promoted(job):
        """A release is promoted only when it completed its publication, not a check or conflict."""
        return bool(job and job.get("status") == "completed"
                    and job.get("operation") not in {"check", "deploy"}
                    and job.get("checkout_promotion") != "conflicted"
                    and not job.get("operator_not_installed_at"))

    def _release_attempts(self, item, limit=10):
        """The task's own release attempts, bounded and content-free, newest last."""
        jobs = [job for job in self.jobs.values()
                if job.get("task_id") == item.get("task_id")
                and job.get("user_id") == item.get("user_id")
                and job.get("workspace") == item.get("workspace")]
        jobs.sort(key=lambda job: job.get("created_at") or 0)
        rows = []
        for job in jobs[-limit:]:
            row = {"job_id": job.get("job_id"), "status": job.get("status"), "phase": job.get("phase"),
                   "terminal": job.get("status") in {"completed", "failed", "cancelled", "stale",
                                                     "uncertain", "interrupted", "needs_decision"},
                   "effects_started": bool(job.get("effects_started")),
                   "promoted": self._job_promoted(job)}
            if job.get("reason"):
                row["reason"] = str(job["reason"])[:300]
            if isinstance(job.get("promotion_conflict"), dict):
                row["conflicts"] = job["promotion_conflict"].get("conflicts", [])[:5]
            rows.append(row)
        return rows

    @staticmethod
    def _overlay_test_files(base_blob, task_blob, changed_paths):
        """Overlay task-changed UI test files onto a published source blob (check-only probe)."""
        import io, tarfile
        def is_test(path):
            name = path.rsplit("/", 1)[-1]
            return ".test." in name or "/__fixtures__/" in f"/{path}/" or name.endswith("_test.mjs") or name.endswith("_test.js")
        wanted = [p for p in (changed_paths or []) if p.startswith(("v3/ui/","v3/web/","ui/")) and is_test(p)]
        if not wanted:
            raise ValueError("No changed UI test files to run against published source")
        task_entries = {name: (mode, body) for name, (mode, body) in release.entries(task_blob, context_digest).items() if name in wanted}
        missing = [p for p in wanted if p not in task_entries]
        if missing:
            raise ValueError("Changed test file missing from task snapshot: " + ", ".join(missing[:5]))
        base_entries = release.entries(base_blob, context_digest)
        merged = dict(base_entries)
        for name, entry in task_entries.items():
            merged[name] = entry
        out = io.BytesIO()
        with tarfile.open(fileobj=out, mode="w") as archive:
            for name in sorted(merged):
                mode, body = merged[name]
                info = tarfile.TarInfo(name)
                info.size = len(body)
                info.mode = mode
                info.uid = CONFIG["app_uid"]
                info.gid = CONFIG["app_gid"]
                info.uname = ""
                info.gname = ""
                archive.addfile(info, io.BytesIO(body))
        return out.getvalue(), wanted

    def _task_conflict_report(self, live, base, task, conflicts, changed, task_open=False):
        """A synchronization report that is truthful and actionable while a merge conflicts.

        It always carries a digest (so a stale decision is detectable) and names the
        actions that unblock the task instead of returning a bare path string."""
        try:
            report = dict(release.checkout_drift(live, self.runner.snapshot(), task,
                                                 changed, context_digest, 0, base))
        except Exception:
            report = {"total": 0, "affected": 0, "files": [], "offset": 0, "next_offset": None}
        report["status"] = "conflict"
        report["promoted"] = False
        report["promotion_conflicts"] = len(conflicts)
        report["conflicts"] = conflicts[:40]
        report["choices"] = []
        # A two-sided conflict cannot be merged or acknowledged away: the draft must be
        # re-applied onto current source, or dropped. Both actions exist and are named.
        # An open task fixes its draft in place; reopen applies only to a closed, failed task.
        report["can"] = {"synchronize": False, "proceed": False, "cancel": False,
                         "reopen": not task_open, "abandon": True}
        report["can"]["rebase"] = task_open
        report["unblock"] = "rebase" if task_open else "reopen"
        report["guidance"] = ("Live source and this task changed the same lines of the listed files. "
                              "Reopen first if the task is closed. Then run the rebase action naming each listed file in "
                              "take_live (the draft file becomes the live version; redo your change on it), keep_draft (you "
                              "already edited it to hold the live version plus your change) or revert (drop your change), "
                              "and finish again. Abandon drops the draft and frees its claims in one call.")
        if not report.get("digest"):
            report["digest"] = hashlib.sha256(canonical([report.get("files", []), report["conflicts"]])).hexdigest()
        return report

    def _with_checkout_live(self, files):
        """Give a task tree the checkout's live-file bytes; released copies are stale by design."""
        patterns = release.live_patterns(files)
        if patterns:
            checkout = release.entries(self.runner.snapshot(), context_digest)
            files.update({name: value for name, value in checkout.items() if release.is_live(name, patterns)})
        return files

    def _changed_settings(self, job, blob):
        """The release's changed live settings files (live files under config/) of an isolated release."""
        if not job.get("isolated"):
            return []
        patterns = release.live_patterns(release.entries(blob, context_digest))
        return [name for name in job.get("changed_paths", ()) if name.startswith("v3/config/") and release.is_live(name, patterns)]

    def _task_base(self, job):
        """The task's base snapshot for a job, which live-file checks compare the checkout with."""
        path = self.state / job["job_id"] / "base.tar"
        return path.read_bytes() if path.is_file() else None

    def _docs_index_candidate(self, blob, changed):
        """Regenerate docs/index.md in a release candidate from its documents."""
        entries = release.entries(blob, context_digest)
        updated = docs_index.regenerate(entries)
        if updated is None or updated == entries.get(docs_index.INDEX_PATH):
            return blob, changed
        entries[docs_index.INDEX_PATH] = updated
        return release.archive(entries, context_digest), sorted(set(changed) | {docs_index.INDEX_PATH})

    def _sync_job(self, job, live, candidate, changed):
        # Recheck at admission and before the first external effect. docs/index.md never
        # pauses a release: the broker rewrites it from the candidate's documents.
        changed = [path for path in changed if path != docs_index.INDEX_PATH]
        report = self._sync_report(live, candidate, changed, base=self._task_base(job))
        job["synchronization"] = report
        # Drift in files this release does not change never pauses it; the report still lists it.
        if report["affected"] and job.get("sync_ack_digest") != report["digest"]:
            job.update(status="needs_decision", phase="checking_checkout", synchronization_at=time.time(),
                       reason="Checkout differs from the deployed release in files this release changes; choose synchronize, proceed or cancel")
            self._save(job)
            return False
        return True

    def _can_start_parallel_ui(self):
        if self.scheduler.mode=="enforce":return False
        if self.active_ui is not None or self.active is None or self.stopping:
            return False
        active = self.jobs[self.active]
        return (active.get("isolated") and active["operation"] == "build_deploy" and
                active["status"] in ("queued", "running") and
                not active.get("effects_started") and
                active.get("phase") in ("admitted", "building_api", "building_loop") and
                self.runner.ui_hot_swappable())

    def _start_parallel_ui(self, job):
        if (not self._maintenance_allowed({"local_caller":job.get("user_id") in scheduler_module.LOCAL_OPERATORS},job)
                and not (job.get("operation") in HOT_OPERATIONS and self._drain_fast_lane_open())):return
        try:
            self._lease(job)
            folder = self.state / job["job_id"]
            base = (folder / "base.tar").read_bytes()
            task = (folder / "task.tar").read_bytes()
            live = self._current_release_blob()
            candidate, changed = release.candidate(base, task, live, context_digest, allow_empty=True)
            patterns = release.live_patterns(release.entries(candidate, context_digest))
            if not all(hot_source_path(path) or release.is_live(path, patterns) for path in changed):
                raise ValueError("parallel UI release contains non-UI source")
            candidate, changed = self._docs_index_candidate(candidate, changed)
            if not self._sync_job(job, live, candidate, changed):
                return
            digest, _ = context_digest(candidate)
            release_root = folder / "release"
            (folder / "candidate.tar").write_bytes(candidate)
            release.extract(release_root, candidate, context_digest)
            job.update(inputs_sha256=digest, base_inputs_sha256=context_digest(live)[0],
                       changed_paths=changed, release_root=str(release_root),
                       parallel_ui=True, phase="admitted")
            self._save(job)
            self.active_ui = job["job_id"]
            self.ui_pool.submit(self._run, job, candidate)
        except Exception as error:
            job.update(status="failed", phase="admission_failed",
                       reason=scrub(str(error), self.runner.secrets),
                       finished_at=time.time(), **failure_fields(error))
            self._record_admission_conflict(job, error)
            self._save(job)

    def _maybe_start_parallel_ui(self):
        if not self._can_start_parallel_ui():
            return
        for job in sorted(self.jobs.values(), key=lambda value: value["created_at"]):
            if job.get("isolated") and job["status"] == "queued" and job["operation"] in HOT_OPERATIONS:
                self._start_parallel_ui(job)
                return

    def _has_unresolved_release(self, current=None):
        return bool(self._unresolved_releases(current))

    # The publish refusal while an uncertain release holds the queue: names it and the reconcile calls that can work.
    def _unresolved_release_error(self, current=None):
        jobs = self._unresolved_releases(current)
        if not jobs:
            return None
        job = jobs[0]
        choices = "reconcile=adopt if its release is serving"
        if job.get("operation") in HOT_OPERATIONS:
            choices += ", or reconcile=mark_not_installed if its UI assets never went live"
        elif job.get("operation") == "host_service_deploy":
            choices += ", or reconcile=mark_not_installed if the running broker started before it"
        return ValueError("Reconcile uncertain publication first: release job %s ended uncertain; call build_work "
                          "action=reconcile job_id=%s with %s" % (job["job_id"], job["job_id"], choices))

    def _queue_hold(self, current=None, serving=False):
        """The uncertain release holding the whole queue, with what an agent needs to reconcile it.

        serving=True adds whether its release is the one running now (the adopt check, read-only)."""
        jobs = self._unresolved_releases(current)
        if not jobs:
            return None
        job = jobs[0]
        item = self.work.get(job.get("ownership_id")) or {}
        hold = {"job_id": job["job_id"], "task_id": item.get("task_id") or job.get("task_id"),
                "session": task_session(item), "operation": job.get("operation"),
                "finished_at": job.get("finished_at"), "reason": job.get("reason", ""),
                "hot": job.get("operation") in HOT_OPERATIONS,
                "waiting": sum(other["status"] == "queued" for other in self.jobs.values()),
                "next": str(self._unresolved_release_error(current))}
        if serving:
            hold["serving"] = self._runtime_release_matches(job)
        return hold

    def _hold_hint(self):
        """A refusal's pointer to the release actually holding the queue, or nothing."""
        hold = self._queue_hold()
        return "" if hold is None else "; the release holding the queue is job %s (%s)" % (
            hold["job_id"], hold["operation"])

    def _show_queue_hold(self):
        """Name the holding release on every queued job, and drop that reason once the hold clears."""
        hold = self._queue_hold()
        text = None if hold is None else (
            "queue held by uncertain release %s (task %s, session %s); %s"
            % (hold["job_id"], hold["task_id"], hold["session"], hold["next"]))
        for job in self.jobs.values():
            if job["status"] != "queued":
                continue
            current = job.get("waiting_reason")
            if text is not None and current != text:
                job["waiting_reason"] = text
                self._save(job)
            elif text is None and isinstance(current, str) and current.startswith("queue held by uncertain release"):
                job.pop("waiting_reason")
                self._save(job)
        return hold is not None

    def _unresolved_releases(self, current=None):
        """Uncertain releases that hold the whole queue until reconciled (adopted, marked not installed or retried)."""
        completed = [job.get("finished_at", 0) for job in self.jobs.values()
                     if job.get("isolated") and (job["status"] == "completed"
                     or job.get("operator_adopted_at"))
                     and job["operation"] in ("deploy", "build_deploy", "ui_deploy", "host_service_deploy", "plugin_deploy")
                     and job.get("effects_started")]
        latest = max(completed, default=0)
        return [job for job in self.jobs.values()
                if job["status"] == "uncertain"
                and not job.get("operator_adopted_at")
                and job.get("effects_started")
                and job.get("finished_at", job["created_at"]) >= latest
                and job["job_id"] != current]

    def wait_cycles(self, key):
        """Wait cycles through task key: its job is queued behind another task's job (or behind an uncertain
        release, which holds the queue) while that task, or another task of the same session (a fix for that
        release is often a separate task), waits for claims key holds, so neither can move."""
        item = self.work.get(key) or {}
        job = self.jobs.get(item.get("job_id")) or {}
        if job.get("status") != "queued":
            return []
        ahead = [other for other in self.jobs.values() if other is not job and other.get("check_task") != "merge_precheck"
                 and (other.get("status") == "running" or (
            other.get("status") == "queued" and (other.get("created_at") or 0) < (job.get("created_at") or 0)))]
        ahead += self._unresolved_releases(job["job_id"])
        store, overlap = self.scheduler.store, scheduler_module.ownership.scope_overlap
        cycles, seen = [], set()
        try:
            mine = store.get(key)
        except ValueError:
            return []
        with store.connect() as db:
            for other in ahead:
                holder = other.get("ownership_id")
                if not holder or holder == key:
                    continue
                session = task_session(self.work.get(holder))
                waiting = [holder] + [k for k, i in self.work.items() if session and k not in (holder, key) and task_session(i) == session]
                for other_key in waiting:
                    if other_key in seen:
                        continue
                    try:
                        theirs = store.get(other_key, db)
                    except ValueError:
                        continue
                    if theirs["state"] != "waiting" or not theirs["requested"]:
                        continue
                    if not any(b["task_id"] == key for b in store.blockers(theirs, theirs["requested"], db)):
                        continue
                    seen.add(other_key)
                    cycles.append(self._wait_cycle(item, mine, other, self.work.get(holder) or {}, self.work.get(other_key) or {}, theirs, overlap))
        return cycles

    @staticmethod
    def _wait_cycle(item, mine, holder_job, holder_item, waiter_item, theirs, overlap):
        """One wait cycle as data plus a sentence naming both sides and the ways out."""
        held = [s for s in mine["scopes"] if any(overlap(s, r) for r in theirs["requested"])][:6]
        mine_label, label, session = item.get("task_id"), holder_item.get("task_id"), task_session(holder_item)
        waiter = waiter_item.get("task_id")
        how = ("its uncertain release, which holds the queue until reconciled" if holder_job.get("status") == "uncertain"
               else "its job " + holder_job["job_id"][:8] + " (" + str(holder_job.get("status")) + ")")
        return {"task_id": label, "session": session, "job_id": holder_job["job_id"], "waiting_task_id": waiter,
                "job_status": holder_job.get("status"), "held": held,
                "text": f"Wait cycle: {mine_label} is queued behind {label} (session \"{session}\"), {how}, "
                        f"while {waiter} waits for claims {mine_label} holds ({', '.join(held) or 'its scopes'}). "
                        f"Neither can move until one gives way: {mine_label} can cancel its queued job and abandon "
                        f"or release its claims, or {label} can resolve its job without them. "
                        f"Agree which with a note on the other task (buildctl note)."}

    # Removes every container labelled with this job; False when docker could not confirm, so the job is not rerun.
    def _clear_check_scratch(self, job_id):
        """A requeued check runs again under its own job ID, and its source extract refuses an existing
        folder ('release snapshot already exists'), so the first run's scratch goes first. False (logged)
        leaves the check interrupted instead of requeued."""
        try:
            for area in ("checks", "execution"):
                path = self.state / area / job_id
                if path.is_symlink():
                    path.unlink()
                elif path.exists():
                    shutil.rmtree(path)
            return True
        except OSError as error:
            broker_log(f"job {job_id} scratch not cleared before requeue: {type(error).__name__}")
            return False

    def _remove_job_containers(self, job_id):
        try:
            found = subprocess.run(["docker", "ps", "-aq", "--filter", "label=webagent.job=" + job_id],
                                   capture_output=True, text=True, timeout=30)
            if found.returncode:
                return False
            names = found.stdout.split()
            return not names or subprocess.run(["docker", "rm", "-f", *names], capture_output=True, text=True,
                                               timeout=60).returncode == 0
        except (OSError, subprocess.SubprocessError):
            return False
    def _maintenance(self):
        if self.maintenance_file.is_symlink():raise PermissionError("Maintenance state replaced")
        try:return json.loads(self.maintenance_file.read_text())
        except FileNotFoundError:return {"drained":False,"task_id":None}
    def _drain_fast_lane_open(self):
        """While a broker install drains and still waits on a long job (a build or deploy), fast releases keep starting:
        the install waits for that job anyway. Once no long job runs nothing new starts, so the install is never
        held off by a stream of fast releases; it waits only for those already running (minutes)."""
        return self._maintenance().get("drained") and any(
            j.get("status") == "running" and j.get("operation") not in HOT_OPERATIONS | {"check"} for j in self.jobs.values())
    def _maintenance_allowed(self,trusted,args):
        state=self._maintenance()
        return not state["drained"] or (trusted.get("local_caller") is True and args.get("task_id")==state.get("task_id") and state.get("task_id") is not None)
    # Rebuilds a queued check's in-memory call after a broker restart, or cancels it with a reason when it cannot run.
    def _restore_queued_check(self, job):
        reason = None
        try:
            key = job.get("ownership_id") or hashlib.sha256(canonical([job["user_id"], job["workspace"], job.get("task_id")])).hexdigest()
            item = self.work.get(key)
            root = self.work_dir / "trees" / key
            if job.get("cancel_request") or job.get("revoke_reason"):
                reason = "check cancelled before it started: " + (job.get("revoke_reason") or "cancel requested")
            elif not item or item.get("mode") != "isolated" or item.get("status") != "open" or not root.is_dir():
                reason = "broker restarted before the check started and its task is no longer open; nothing ran"
            else:
                blob = release.snapshot(root, TASK_CONTEXT, context_digest)
                if context_digest(blob)[0] != job.get("inputs_sha256"):
                    reason = "broker restarted before the check started and the task changed since; nothing ran, run the check again"
        except Exception as error:
            reason = "broker restarted before the check started and it could not be rebuilt (%s); nothing ran, run the check again" % scrub(str(error), self.runner.secrets)[:200]
        if reason:
            job.update(status="cancelled", phase="finished", reason=reason, finished_at=time.time())
            self._save(job)
            return False
        task = job["check_task"]
        timeout = job.get("check_timeout") or max(60, int(job.get("lease_until", 0) - job.get("created_at", 0)) - 120)
        job["revoked"] = False
        # Keeps the queue lease it was given (QUEUED_CHECK_SECONDS for local callers); the run window starts at start.
        job["lease_until"] = max(job.get("lease_until", 0), time.time() + (900 if task == "ui_test" else timeout) + 120)
        event = self.job_cancellations.setdefault(job["job_id"], threading.Event())
        self.check_runs[job["job_id"]] = (job, item, root, blob, job["inputs_sha256"], task, timeout, event)
        self._save(job)
        return True

    def mark_abandoned(self, item):
        """Mark a task abandoned and take it out of the broker install queue at once, so the next install's turn
        starts. Every abandon route (owner/administrator abandon, sync-decision cancel, ownership transfer) uses this."""
        item.update(status="abandoned", finished_at=time.time())
        self._save_work()
        try: self._lifecycle().leave_install_queue(self.state, item.get("key") or "")
        except Exception as error: broker_log("install queue leave failed: " + type(error).__name__)  # noqa: BLE001
    def _lifecycle(self):
        """The installed lifecycle.py (install lineage, trial and rollback rules), loaded once."""
        if getattr(self,"_lifecycle_module",None) is None:
            spec=importlib.util.spec_from_file_location("lifecycle_install",_broker_module_file("lifecycle.py"))
            module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);self._lifecycle_module=module
        return self._lifecycle_module

    def _install_tasks(self, jobs):
        """Each task's (label, state) by tree, as lifecycle.task_states reads them: closed counts only once its release completed."""
        done={j.get("job_id") for j in jobs if j.get("status")=="completed"}
        return {k:(v.get("task_id"),"releasing" if v.get("status")=="closed" and v.get("job_id") not in done else v.get("status"))
                for k,v in list(self.work.items()) if isinstance(v,dict)}

    def _install_owner(self):
        """Tasks of the running broker's uncommitted installs, oldest first (lifecycle.install_chain): their
        host_service_deploy jobs go to the front of the queue, an earlier install's before a later one's. () otherwise.
        Called with the broker lock held: it reads the job and task maps directly."""
        try:
            lifecycle=self._lifecycle()
            chain=lifecycle.install_chain(lifecycle.read_lineage(CONFIG["install_root"]),Path(CONFIG["service_dir"]).name,
                                          self._install_tasks(list(self.jobs.values())))
            return tuple(owner[0] for _,owner in chain if owner[0])
        except (KeyError,OSError,ValueError,IndexError,AttributeError,TypeError):return ()

    @staticmethod
    def _start_order(value, first):
        """_start_next's queue order (also what a queued job is shown waiting behind): the release of a task whose
        broker install is live and uncommitted (first, from _install_owner), then hot UI operations, then age."""
        return (not (value.get("operation")=="host_service_deploy" and value.get("task_id") in first),
                value.get("operation") not in HOT_OPERATIONS, value["created_at"])

    def _retry_failed_first(self, job):
        """A retry of a failed release (R1, user approved 12-20): copy the tests the task's previous release failed
        into job["retry_failed_first"], so they run first and a still-broken retry fails within seconds; the full
        suite and the page tests still run in full afterwards. Only when that previous release failed."""
        if "retry_failed_first" in job or not job.get("task_id") or job.get("operation") not in RELEASE_OPERATIONS:
            return
        earlier = [j for j in self.jobs.values() if j is not job and j.get("task_id") == job["task_id"]
                   and j.get("operation") in RELEASE_OPERATIONS and (j.get("created_at") or 0) < (job.get("created_at") or 0)]
        last = max(earlier, key=lambda j: j.get("created_at") or 0, default=None)
        if last is None or last.get("status") != "failed":
            return
        names = [n for n in last.get("failing_tests") or [] if isinstance(n, str)]
        pages = list((last.get("ui_test_failure") or {}).get("files") or [])
        for entry in reversed(last.get("ui_verification_history") or []):
            if not pages and (entry.get("result") or {}).get("status") == "failed":
                pages = list(entry["result"].get("tests") or [])
        pages = [p for p in dict.fromkeys(pages + [n for n in names if re.fullmatch(r"v3/(?:ui|web)/\S+\.test\.[cm]?js", n)])
                 if isinstance(p, str) and re.fullmatch(r"v3/(?:ui|web)/\S+\.test\.[cm]?js", p)][:20]
        rust = [n for n in names if re.fullmatch(r"[A-Za-z0-9_:]{1,200}", n)][:20]
        if rust or pages:
            with self.lock:
                job["retry_failed_first"] = {"from_job": last["job_id"], "rust": rust, "ui": pages}
                self._save(job)

    def _repeat_step(self, job, step, work):
        """Run one release step with no deployment effect, repeating it (STEP_FAULT_ATTEMPTS in all, a pause
        between) when it fails on a broker or machine fault (STEP_FAULTS). A fault that persists fails the
        release naming the step; any other error, and cancellation, propagates at once. Each repeat is recorded
        in job["step_retries"]. Only steps before effects_started may use this."""
        for attempt in range(1, STEP_FAULT_ATTEMPTS + 1):
            try:
                return work()
            except PermissionError:
                raise
            except Exception as error:
                text = str(error)
                if job.get("effects_started") or not any(mark in text for mark in STEP_FAULTS):
                    raise
                if attempt == STEP_FAULT_ATTEMPTS:
                    raise RuntimeError("Release step %s failed %d times on a broker or machine fault: %s"
                                       % (step, attempt, text[:600])) from error
                with self.lock:
                    job.setdefault("step_retries", []).append({"step": step, "attempt": attempt, "at": time.time(),
                                                               "fault": scrub(text, self.runner.secrets)[:240]})
                    self._save(job)
                broker_log("release " + job["job_id"][:8] + " repeats step " + step + " after a fault")
                time.sleep(STEP_FAULT_PAUSE_SECONDS)

    def _install_watch_loop(self):
        while not self.stopping:
            try:self._install_watch()
            except Exception as error:broker_log("install watch failed: "+type(error).__name__+": "+str(error)[:200])
            time.sleep(INSTALL_WATCH_SECONDS)

    def _install_watch(self):
        """Ask the host helper to revert the running broker install when lifecycle.rollback_due finds an install of its
        chain broken or never released (build-service/README.md "Install trial, stacking and automatic rollback"): write
        the request once per running release and note the tasks. A request the helper already answered for this release
        (broker-rollback.done.json, reverted or not) is never repeated; the helper's note carries that outcome."""
        if not CONFIG.get("install_root"):return
        lifecycle=self._lifecycle();running=Path(CONFIG["service_dir"]).name
        lineage=lifecycle.read_lineage(CONFIG["install_root"])
        if not any(entry.get("release")==running for entry in lineage):return
        with self.lock:
            jobs=[dict(j) for j in self.jobs.values()]
            tasks=self._install_tasks(jobs)
        due=lifecycle.rollback_due(jobs,lineage,running,time.time(),lifecycle.install_safety(CONFIG.get("scheduler")),tasks)
        if not due:return
        path=self.state/lifecycle.ROLLBACK_REQUEST
        for earlier in (path,path.with_name(lifecycle.ROLLBACK_DONE)):
            try:old=json.loads(earlier.read_text()) if earlier.is_file() else None
            except (OSError,ValueError):old=None
            request=(old or {}).get("request",old) if earlier!=path else old
            if isinstance(request,dict) and request.get("release")==running:return
        temporary=path.with_suffix(".tmp");temporary.write_text(json.dumps({**due,"requested_at":time.time()}));os.replace(temporary,path)
        broker_log("broker install "+running[:12]+" will be reverted: "+due["why"][:300])
        for task,advice in (due.get("advice") or {}).items():
            if not task:continue
            text=("Automatic: broker install "+running[:8]+" (task "+str(due.get("task"))+") is being reverted to the release before it: "
                  +due["why"]+". Other sessions keep working. "+advice+" The host helper's next note says whether the revert worked.")
            try:self.scheduler.board.call({"action":"post","author":"broker","verified":True,"to_task":task,"text":text[:1000]})
            except Exception:pass  # noqa: BLE001 - a note is advice; the revert request stands

    def _build_dashboard(self, trusted, workspace):
        """The administrator Builds page answer, shared for READ_CACHE_SECONDS. Built outside the broker lock: one
        caller builds while the others wait for that answer, and only the reads of broker state below take the lock.
        Container state, the checkout drift report, Git status and resource figures need no broker state."""
        guard = self.__dict__.setdefault("_dashboard_guard", threading.Lock())
        with guard:
            cached = getattr(self, "_dashboard_cache", None)
            if cached and time.monotonic() - cached[0] < READ_CACHE_SECONDS:
                return json.loads(cached[1])
            with self.lock:
                tasks = {item.get("job_id"): item for item in self.work.values() if item.get("job_id")}
                by_task = {item.get("task_id"): item for item in self.work.values() if item.get("task_id")}
                jobs = []
                # Adopted releases remain addressable by ID but are no longer pending in the queue.
                recent = (job for job in self.jobs.values() if not job.get("operator_adopted_at"))
                ordered = sorted(recent, key=lambda row: row["created_at"], reverse=True)
                for job in [job for index, job in enumerate(ordered)
                            if index < DASHBOARD_JOBS or job["status"] in ("queued", "running", "needs_decision")]:
                    view = self._view(job, administrator=True)
                    # Keep compiler/cache artifacts on the per-job detail endpoint.
                    view = {key: value for key, value in view.items() if key in {"job_id", "operation", "status", "phase", "inputs_sha256", "created_at", "isolated", "synchronization", "cancellation", "queue_preflight", "reason", "log", "log_bytes", "log_truncated"}}
                    view["log"] = view["log"][-2048:]
                    view["task_id"] = tasks.get(job["job_id"], {}).get("task_id") or job.get("task_id")
                    summary = tasks.get(job["job_id"], {}).get("summary") or job.get("summary")
                    if job["operation"] in HOT_OPERATIONS:
                        summary = "Fast release · " + (summary or job["job_id"])
                    elif job.get("batch_parent") or job.get("batch_members"):
                        summary = "Shared build · " + (summary or job["job_id"])
                    elif scheduler_module.merge_member(job) and job["merge"].get("size", 0) > 1:
                        summary = "Merged with %d others · " % (job["merge"]["size"] - 1) + (summary or job["job_id"])
                    view["summary"] = summary
                    view["origin"] = scheduler_module.operator_origin(job["user_id"], summary)
                    # The owning session's name and ID from the task's provenance, for the card's session link.
                    # Every job of a task finds it by task ID, not only the task's latest job.
                    owner_item = (tasks.get(job["job_id"]) or by_task.get(view["task_id"])
                                  or self.work.get(job.get("ownership_id")) or {})
                    owner_provenance = owner_item.get("provenance") or {}
                    view["session_name"] = task_session(owner_item)
                    # A WebAgent task's workspace is its session ID; operator tasks have no chat to link.
                    view["session_id"] = owner_provenance.get("session_id") or (
                        owner_item.get("workspace") if owner_provenance.get("origin") == "webagent" else None)
                    view["started_at"] = job.get("started_at")
                    view["finished_at"] = job.get("finished_at")
                    view["phase_history"] = job.get("phase_history", [])[-32:]
                    if job["status"] == "queued" and job.get("waiting_reason"):
                        view["waiting_reason"] = job["waiting_reason"]
                    if job["operation"] in HOT_OPERATIONS:
                        legacy_tests = {"status": "not_required",
                            "summary": "Compatible assets/plugin; no core Rust build required"}
                    elif job["status"] == "completed" and job.get("images", {}).get("api"):
                        legacy_tests = {"status": "passed",
                            "summary": "Confirmed by successful tested API image; detailed test output was not retained"}
                    elif job["status"] in ("queued", "running"):
                        legacy_tests = {"status": "not_started"}
                    else:
                        legacy_tests = {"status": "unavailable",
                            "summary": "Structured test result was not recorded; inspect the failure reason"}
                    view["rust_tests"] = job.get("rust_tests") or legacy_tests
                    jobs.append(view)
                policy = self._reconcile_leftover_state()
                leftovers = self._leftover_views(administrator=True)
                live = self._current_release_blob()
                busy = self.active is not None or self.active_ui is not None
                queue_hold = self._queue_hold(serving=True)
                parked = self._parked_views()
                # Housekeeping runs on the broker's 60 s tick (scheduler_housekeeping), not on every page read.
                scheduler_rows = self.scheduler.list(trusted, workspace, True, housekeeping=False)
                steward = self.steward_card()
            containers = {}
            for role, target in zip(("api", "loop"), TARGETS):
                try:
                    state = self.runner.inspect(target)["State"]
                    containers[role] = {"state": state["Status"],
                                        "health": state.get("Health", {}).get("Status", "unknown")}
                except Exception:
                    containers[role] = {"state": "unavailable", "health": "unknown"}
            source_status_snapshot = scheduler_module.sibling("source_status").snapshot
            value = {"source_git": source_status_snapshot(CONFIG["checkout_root"]),
                     "leftovers": leftovers, "leftover_total": len(leftovers), "leftover_policy": policy,
                     "jobs": jobs, "busy": busy, "queue_hold": queue_hold, "parked": parked, "now": time.time(),
                     "containers": containers, "synchronization": self._sync_report(live, live, ()),
                     "scheduler": scheduler_rows, "resources": self.resources.snapshot(), "steward": steward}
            # Each caller gets its own copy, decoded from the cached JSON, so nobody shares or mutates the cache.
            self._dashboard_cache = (time.monotonic(), json.dumps(value))
            return value

    def scheduler_housekeeping(self):
        """The scheduler's housekeeping (orphans, settled claims, registry trim, board) on the broker's 60 s tick, under
        the broker lock; page reads such as the Builds dashboard no longer run it on every call."""
        with self.lock:
            self.scheduler.housekeeping()

    def _start_next(self):
        self.scheduler.housekeeping()
        self._precheck_ensure_watch()
        with self.lock:
            self._merge_sweep()
            try:
                self._precheck_apply()
            except Exception as error:  # noqa: BLE001 - an optional check never stops the queue
                broker_log("merge precheck apply failed: " + type(error).__name__)
        if (getattr(self,"_install_watcher",None) is None or not self._install_watcher.is_alive()) and CONFIG.get("install_root") \
                and (Path(CONFIG["install_root"])/"install-lineage.json").is_file():
            self._install_watcher=threading.Thread(target=self._install_watch_loop,name="install-watch",daemon=True);self._install_watcher.start()
        controlled=self.scheduler.mode=="enforce"
        if self.stopping or (not controlled and(self.active is not None or self.active_ui is not None)):
            return
        # An uncertain release holds only work with effects (releases, deploys); checks keep starting.
        held=bool(self._show_queue_hold())
        if controlled and len(self.active_jobs)>=CONFIG["scheduler"]["max_phases"]:return
        if RESUME_POSITION == "next" and not self._resume_parked(controlled):return
        # UI releases pass queued image builds, but never an active release. The release of the task whose broker
        # install is live and uncommitted goes first: until it commits, every other session runs on its untested bytes.
        chain=self._install_owner()
        first=set(chain)
        pending = sorted(self.jobs.values(), key=lambda value: self._start_order(value, first))
        # An install commits after the installs below it in the chain: while a lower one's release is queued or running, wait.
        releasing={j.get("task_id") for j in self.jobs.values() if j.get("operation")=="host_service_deploy" and j.get("status") in ("queued","running")}
        # Exclusive scopes wanted by an earlier queued job that could not start yet (queue order, refinement 7).
        reserved=set()
        for job in pending:
            if job["operation"]=="check"and job["status"]=="queued"and job["job_id"]not in self.check_runs and not self._restore_queued_check(job):continue
            # Checks keep starting while a broker install drains: a restart requeues a running one.
            if job["operation"]=="check"and job["status"]=="queued"and job["job_id"]in self.check_runs:
                # Opt-in test groups are optional work: admitted only while no release build runs.
                if job.get("check_task")=="test_group"and any(other.get("operation")in {"build","build_deploy"}and other.get("status")=="running"for other in self.jobs.values()):
                    job["waiting_reason"]="waits until no release build runs";continue
                if controlled and not self.scheduler.queue_eligible(job,[self.jobs[key]for key in self.active_jobs],reserved):continue
                call=self.check_runs.pop(job["job_id"])
                self.active_jobs.add(job["job_id"]);self.active=next(iter(self.active_jobs),None)
                job.update(status="running",phase="checking_source",started_at=time.time())
                job.setdefault("phase_history",[]).append({"phase":"checking_source","at":job["started_at"]})
                self._save(job);self.pool.submit(self._execute_check,*call)
                if not controlled:return
                if len(self.active_jobs)>=CONFIG["scheduler"]["max_phases"]:return
                continue
            if not job.get("isolated") or job["status"] != "queued":
                continue
            if job["job_id"]in self.active_jobs or held:continue
            below=chain[:chain.index(job.get("task_id"))] if job.get("operation")=="host_service_deploy" and job.get("task_id") in first else ()
            if releasing.intersection(below):
                job["waiting_reason"]="waits for the release of the broker install it went over ("+", ".join(t for t in below if t in releasing)+")";continue
            if controlled and not self.scheduler.queue_eligible(job,[self.jobs[key]for key in self.active_jobs],reserved):continue
            try:
                task_id=job.get("task_id") or next((v["task_id"] for v in self.work.values() if v.get("job_id")==job["job_id"]),None)
                if (not self._maintenance_allowed({"local_caller":job.get("user_id") in scheduler_module.LOCAL_OPERATORS},{"task_id":task_id})
                        and not (job["operation"] in HOT_OPERATIONS and self._drain_fast_lane_open())):continue
                self._lease(job)
                folder = self.state / job["job_id"]
                base = (folder / "base.tar").read_bytes()
                task = (folder / "task.tar").read_bytes()
                live = self._current_release_blob()
                resuming = job.pop("sync_resume", False) and (folder / "admitted_base.tar").is_file()
                if resuming:
                    base = (folder / "admitted_base.tar").read_bytes()
                    task = (folder / "candidate.tar").read_bytes()
                candidate, changed = release.candidate(base, task, live, context_digest, allow_empty=True,
                                                       checkout=self._checkout_live())
                candidate, changed = self._docs_index_candidate(candidate, changed)
                if not self._sync_job(job, live, candidate, changed):
                    continue
                members = [self.jobs[jid] for jid in job.get("batch_members", ())] if resuming else []
                if not controlled and not resuming and job["operation"] == "build_deploy" and not job["synchronization"]["total"]:
                    # Merge compatible queued work from the same caller before
                    # compiling. Each task retains its own durable job receipt.
                    for follower in pending:
                        if (follower["job_id"] == job["job_id"] or
                                follower["status"] != "queued" or
                                follower.get("operation") != "build_deploy"):
                            continue
                        if (follower.get("user_id") != job["user_id"] or
                                follower.get("workspace") != job["workspace"] or
                                follower.get("access_fingerprint") != job.get("access_fingerprint")):
                            break
                        if len(members) >= 7:
                            break
                        try:
                            self._lease(follower)
                            peer = self.state / follower["job_id"]
                            peer_base = (peer / "base.tar").read_bytes()
                            peer_task = (peer / "task.tar").read_bytes()
                            peer_candidate, peer_changed = release.candidate(peer_base, peer_task, live, context_digest)
                            if not self._sync_job(follower, live, peer_candidate, peer_changed):
                                continue
                            candidate, peer_changed = release.candidate(
                                peer_base, peer_task, candidate, context_digest)
                            changed = sorted(set(changed) | set(peer_changed))
                            members.append(follower)
                        except Exception as error:
                            follower.update(status="failed", phase="admission_failed",
                                reason=scrub(str(error), self.runner.secrets),
                                finished_at=time.time())
                            self._save(follower)
                if controlled and not resuming and scheduler_module.merge_eligible(job):
                    # Merged releases (README "Merged releases"): None builds this head alone, exactly as before.
                    group = self._merge_form(job, pending, live, changed, reserved)
                    if group is not None:
                        del base, task, live
                        self.active_jobs.add(group[0]["job_id"])
                        self.active = next(iter(self.active_jobs))
                        self.pool.submit(self._run, *group)
                        if len(self.active_jobs) >= CONFIG["scheduler"]["max_phases"]:
                            return
                        continue
                candidate, changed = self._docs_index_candidate(candidate, changed)
                digest, _ = context_digest(candidate)
                release_root = folder / "release"
                (folder / "candidate.tar").write_bytes(candidate)
                (folder / "admitted_base.tar").write_bytes(live)
                if release_root.exists() and context_digest(release.snapshot(release_root, CONTEXT, context_digest))[0] != digest and resuming:
                    release_root = folder / ("release-" + digest)
                if release_root.exists():
                    if context_digest(release.snapshot(release_root, CONTEXT, context_digest))[0] != digest:
                        raise ValueError("prepared release changed across broker restart")
                else:
                    release.extract(release_root, candidate, context_digest)
                job.update(inputs_sha256=digest, base_inputs_sha256=context_digest(live)[0],
                           changed_paths=changed, release_root=str(release_root),
                           batch_members=[member["job_id"] for member in members],
                           phase="admitted")
                for member in members:
                    peer = self.state / member["job_id"]
                    (peer / "candidate.tar").write_bytes(candidate)
                    member.update(inputs_sha256=digest, base_inputs_sha256=job["base_inputs_sha256"],
                                  batch_parent=job["job_id"], status="running",
                                  phase="batched_waiting")
                    self._save(member)
                self._save(job)
                self.active_jobs.add(job["job_id"])
                self.active=next(iter(self.active_jobs))
                # Source archives are durable before compiler admission; retain only the candidate passed to the worker.
                del base,task,live
                peer_base=peer_task=None
                self.pool.submit(self._run, job, candidate)
                if controlled:
                    if len(self.active_jobs)>=CONFIG["scheduler"]["max_phases"]:return
                    continue
                return
            except Exception as error:
                job.update(status="failed", phase="admission_failed",
                           reason=scrub(str(error), self.runner.secrets),
                           finished_at=time.time(), **failure_fields(error))
                self._record_admission_conflict(job, error)
                self._save(job)
        if RESUME_POSITION == "end":
            self._resume_parked(controlled)

    def _record_admission_conflict(self, job, error):
        """Store a structured, truthful conflict report instead of a stale 'synchronized' one."""
        if isinstance(error, release.SourceConflict):
            try:
                folder = self.state / job["job_id"]
                base = (folder / "base.tar").read_bytes()
                task = (folder / "task.tar").read_bytes()
                _, changed = release.candidate(base, task, base, context_digest, allow_empty=True)
                report = self._task_conflict_report(self._current_release_blob(), base, task,
                                                    error.conflicts, changed)
            except Exception:
                report = {"status": "conflict", "digest": None, "promoted": False,
                          "conflicts": error.conflicts,
                          "can": {"synchronize": False, "proceed": False, "cancel": False,
                                  "reopen": True, "abandon": True},
                          "unblock": "reopen",
                          "guidance": "The live source changed the same paths; reopen and re-apply, or abandon to free the claims."}
            job["promotion_conflict"] = report
            job["synchronization"] = report
            return
        sync = job.get("synchronization")
        if isinstance(sync, dict) and not job.get("effects_started"):
            sync["promoted"] = False
            if sync.get("status") == "synchronized":
                sync["status"] = "unpromoted"
                sync["guidance"] = ("This attempt failed before any deployment effect and promoted nothing; "
                                    "reopen or abandon the task before another release.")

    @staticmethod
    def _ui_test_id(value):
        """'web/x.test.mjs' or 'web/x.test.mjs::exact test name' -> (v3/ path, name or None)."""
        if not isinstance(value, str) or not 1 <= len(value) <= 600 or any(ord(c) < 32 for c in value):
            raise ValueError("UI test IDs are FILE or FILE::exact test name")
        path, _, name = value.partition("::")
        path = path if path.startswith("v3/") else "v3/" + path
        # A node test (.test.cjs) is picked as a whole file; it has no per-test name filter.
        if path.endswith(".test.cjs") and _:
            raise ValueError("A node test file runs whole: pick " + path.removeprefix("v3/") + " without ::name")
        if (not path.startswith(UI_SOURCE_PREFIXES) or ".." in Path(path).parts
                or not path.endswith((".mjs", ".js", ".test.cjs"))
                or (_ and not 1 <= len(name.strip()) <= 300)):
            raise ValueError("UI test IDs are FILE or FILE::exact test name under web/ or ui/: " + value)
        return path, (name.strip() if _ else None)

    def task_ui_waivers(self, job):
        """The waivers recorded on the job's task (README "Per-test UI waivers"); a list, possibly empty."""
        key = hashlib.sha256(canonical([job.get("user_id"), job.get("workspace"), job.get("task_id")])).hexdigest()
        with self.lock:
            return [dict(row) for row in (self.work.get(key) or {}).get("ui_waivers", ())]

    def set_ui_waivers(self, args, trusted, workspace):
        """Replace the open task's per-test UI waivers; an empty list clears them."""
        # The app adds a request_id to every call; waivers are idempotent, so it is accepted and unused.
        extra = set(args) - {"action", "task_id", "ui_waivers", "request_id"}
        if extra or not isinstance(args.get("ui_waivers"), list):
            raise ValueError("ui_waivers takes task_id and a ui_waivers list of {test, reason}"
                             + ("; unexpected: " + ", ".join(sorted(map(str, extra))) if extra else "; ui_waivers must be a list"))
        rows = []
        for row in args["ui_waivers"]:
            if not isinstance(row, dict) or set(row) != {"test", "reason"}:
                raise ValueError("Each waiver is {test: 'FILE::exact test name', reason}")
            path, name = self._ui_test_id(row["test"])
            reason = row["reason"].strip() if isinstance(row["reason"], str) else ""
            if name is None:
                raise ValueError("A waiver names one test: FILE::exact test name")
            if not 10 <= len(reason) <= 300 or any(ord(c) < 32 for c in reason):
                raise ValueError("Waiver reason of 10-300 characters required")
            rows.append({"test": path, "name": name, "reason": reason})
        if len(rows) > 8 or len({(r["test"], r["name"]) for r in rows}) != len(rows):
            raise ValueError("At most 8 distinct waived tests")
        with self.lock:
            self._incoming_lease(trusted)
            key = hashlib.sha256(canonical([trusted["user_id"], workspace, args.get("task_id")])).hexdigest()
            item = self.work.get(key)
            if item and self.scheduler.failed_release(item):
                raise ValueError("state closed_after_failed_release: " + failed_release_reopen(self.scheduler.store, item))
            if not item or item.get("mode") != "isolated" or item["status"] != "open":
                raise ValueError("Open isolated task required (task_id is the task label)")
            now = time.time()
            if rows:
                item["ui_waivers"] = [{**r, "set_at": now, "by": trusted["user_id"]} for r in rows]
            else:
                item.pop("ui_waivers", None)
            self._save_work()
            return {"task_id": item["task_id"], "ui_waivers": item.get("ui_waivers", []),
                    "note": ("Waived tests still run. A run whose only failures are these exact tests reports "
                             "status passed_with_waivers with each waiver's outcome; any other failure still fails. "
                             "Releases always run every selected fixture.")}

    def python_test_check(self, job, root, targets, timeout):
        """Run the named broker Python tests on the task's candidate in a locked container (no network, read-only,
        app user). Failures the published source has too are reported but do not fail the check: some suites
        need host access this container never has."""
        image = CONFIG.get("scheduler", {}).get("ui_test_image")
        if not isinstance(image, str) or not re.fullmatch(r"sha256:[a-f0-9]{64}", image):
            raise ValueError("Protected pinned test runtime required")
        def run(blob, names):
            scratch = STATE / "python-test-mounts"; scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
            if scratch.is_symlink(): raise ValueError("Python test mount directory symlink")
            mount = Path(tempfile.mkdtemp(dir=scratch)) / "tree"
            try:
                release.extract(mount, blob, context_digest)
                for path in [mount.parent, mount, *mount.rglob("*")]:
                    if not path.is_symlink(): path.chmod(0o755 if path.is_dir() else 0o644)
                try:
                    return self.runner.command(["docker", "run", "--rm", "--network", "none", "--init", "--read-only", "--cap-drop", "ALL",
                        "--security-opt", "no-new-privileges", "--user", str(CONFIG["app_uid"]) + ":" + str(CONFIG["app_gid"]),
                        "--memory", "1g", "--pids-limit", "256", "--cpus", "2", "--tmpfs", "/tmp:rw,size=512m,mode=1777",
                        "--env", "HOME=/tmp", "--env", "PYTHONDONTWRITEBYTECODE=1", "--env", "PYTHONUNBUFFERED=1",
                        "--mount", "type=bind,src=" + str(mount) + ",dst=/candidate,readonly", "--workdir", "/candidate/v3/tests",
                        "--entrypoint", "python3", image, "-B", "-c", PYTHON_TEST_WATCHDOG, str(PYTHON_TEST_LIMIT), *names], timeout=timeout), True
                except RuntimeError as error:
                    return getattr(error, "log", None) or str(error), False
            finally:
                shutil.rmtree(mount.parent, ignore_errors=True)
        candidate = release.snapshot(root, CONTEXT, context_digest)
        files = {"v3/tests/" + t.split(".")[0] + ".py" for t in targets}
        missing = sorted(f for f in files if not (root / f).is_file())
        if missing: raise ValueError("python_tests name files that do not exist: " + ", ".join(missing))
        def failures(text):
            return sorted(set(unittest_failures(text)) | ({hung_test(text)} - {None}))
        output, ok = run(candidate, targets)
        failed = failures(output)
        skipped = re.findall(r"^(\S+) \.\.\. skipped '?(.*?)'?$", output, re.M)
        skipped_tests = [{"name": name, "reason": reason or "skipped"} for name, reason in skipped]
        ran = re.findall(r"^Ran (\d+) tests?", output, re.M)
        if not ok and not failed: raise RuntimeError("Python tests did not run: " + output[-1500:])
        known = []
        if failed:
            published = self._current_release_blob(); live = release.entries(published, context_digest)
            existing = [t for t in targets if "v3/tests/" + t.split(".")[0] + ".py" in live]
            known = sorted(set(failed) & set(failures(run(published, existing)[0]))) if existing else []
        new = sorted(set(failed) - set(known))
        blocks = unittest_failure_blocks(output)
        job["python_test_result"] = {"status": "failed" if new else "passed", "tests": targets, "ran": int(ran[-1]) if ran else 0,
                                     "new_failures": new, "failing_on_published_too": known,
                                     "skipped_tests": skipped_tests,
                                     "published_failure_errors": {n: blocks[n][-300:] for n in known if n in blocks}}
        summary = "Python tests: ran %s; %d new failure(s)%s%s" % (ran[-1] if ran else "?", len(new),
                  "; skipped %d" % len(skipped_tests) if skipped_tests else "",
                  "; also failing on published source (not caused by this task): " + ", ".join(known) if known else "")
        if new:
            error = RuntimeError(summary + ": " + ", ".join(new) + "\n" + python_failure_report(output, new, known)); error.failed_tests = new
            raise error
        return summary

    def _accept_ui_failure(self, args, trusted, workspace, agent=False):
        """Pass only the exact twice-failed UI fixtures of one paused pre-effect release.

        The local operator may accept any of them; the job's own agent (agent=True) only test files
        whose folder its change did not touch, since a change there may be what broke them."""
        files, reason = args["accept_ui_failure"], args["reason"]
        if not isinstance(files, list) or not files or not all(isinstance(f, str) for f in files) or len(set(files)) != len(files):
            raise ValueError("Exact failing UI test files required")
        reason = reason.strip() if isinstance(reason, str) else ""
        if not 10 <= len(reason) <= 300 or any(ord(c) < 32 for c in reason):
            raise ValueError("Reason of 10-300 characters required")
        deadline, fingerprint = self._incoming_lease(trusted)
        with self.lock:
            job = self.jobs.get(args["job_id"]) if isinstance(args["job_id"], str) else None
            failure = (job or {}).get("ui_test_failure")
            if (not job or job.get("operation") not in ("build_deploy", "ui_deploy") or job.get("status") != "needs_decision"
                    or job.get("phase") != "awaiting_ui_test_decision" or not failure or job.get("effects_started")):
                raise ValueError("Job is not paused on a UI test decision")
            if not self._owned(job, trusted, workspace) or job.get("revoked") or job.get("access_fingerprint") != fingerprint:
                raise PermissionError("Deployment authorization changed")
            if failure.get("inputs_sha256") != job.get("inputs_sha256"):
                raise ValueError("UI test failure record is stale")
            if sorted(files) != sorted(failure["files"]):
                raise ValueError("Accepted files must exactly equal the failing files: " + ", ".join(failure["files"]))
            if agent:
                changed = [p.removeprefix("v3/") for p in job.get("changed_paths", ())]
                for name in (f.removeprefix("v3/") for f in files):
                    folder = name.rpartition("/")[0] + "/"
                    if any(p == name or (p.startswith(folder) and "/" not in p[len(folder):]) for p in changed):
                        raise PermissionError("Your change touched " + folder + ", the folder of " + name
                                              + "; fix the failure, or ask the operator to accept it")
            job["ui_test_override"] = {"files": sorted(files), "reason": reason, "accepted_at": time.time(), "by": trusted["user_id"] if agent else scheduler_module.LOCAL_OPERATOR, "self_accepted": agent,
                                       "inputs_sha256": job["inputs_sha256"], "history": self.ui_publication.history(sorted(files))}
            # Same durable requeue as a synchronization "proceed": the candidate is rebased onto the live
            # base, so any changed input yields a new inputs_sha256 and the override no longer applies.
            job.update(status="queued", phase="waiting", lease_until=deadline, sync_resume=True,
                       reason=("Agent" if agent else "Operator") + " accepted the UI test failure; resuming publication")
            self._save(job)
            self._start_next()
            return {"job_id": job["job_id"], "status": job["status"], "ui_test_override": job["ui_test_override"]}

    def _cancel_job(self, args, trusted, workspace):
        if set(args) != {"job_id", "request_id", "expected_job_ids"} or not isinstance(args["job_id"], str) or not re.fullmatch(r"[0-9a-f-]{36}", args["job_id"]):
            raise ValueError("cancel requires a valid job_id and stable request_id")
        if not isinstance(args["request_id"], str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,80}", args["request_id"]):
            raise ValueError("stable cancellation request_id required")
        self._incoming_lease(trusted)
        job = self.jobs.get(args["job_id"])
        dashboard = self.administrator(trusted)
        if job is None:
            return {"job": None}
        if not dashboard and not self._owned(job, trusted, workspace):
            raise PermissionError("build cancellation denied")
        parent = self.jobs.get(job.get("batch_parent"), job)
        affected = [parent["job_id"], *parent.get("batch_members", [])]
        group = (self.jobs.get((job.get("merge") or {}).get("group"))
                 if job["status"] == "running" and job.get("phase") == "batched_waiting" else None)
        if group is not None and group.get("effects_started"):
            raise ValueError("Cancel refused: the merged build this release is in has started deployment; "
                             "it ends like any release past that point")
        expected = args["expected_job_ids"]
        if not isinstance(expected, list) or not 1 <= len(expected) <= 8 or any(not isinstance(value, str) for value in expected):
            raise ValueError("bounded expected job IDs required")
        if parent["status"] in ("queued", "running", "needs_decision", "preparing_retry", "parked") and not parent.get("cancel_request") and sorted(expected) != sorted(affected):
            raise ValueError("Build batch changed; refresh affected jobs before requesting stop")
        # A merged candidate is one tested unit: cancellation stops all members.
        if not parent.get("cancel_request") and parent["status"] in ("queued", "running", "needs_decision", "preparing_retry", "parked"):
            parent["cancel_request"] = {"request_id": args["request_id"],
                "requested_by": trusted["user_id"], "requested_at": time.time(),
                "affected_job_ids": affected}
            parent["revoked"] = True
            active = parent["job_id"]in self.active_jobs or parent["job_id"]==self.active_ui or parent["status"]=="running"
            if not active:
                parent.update(status="cancelled", reason="queued job cancelled before execution",
                              finished_at=time.time())
            self._save(parent)  # Persist intent before signalling execution.
            if not active:self.check_runs.pop(parent["job_id"],None)
            for member_id in parent.get("batch_members", []):
                member = self.jobs[member_id]
                member["cancel_request"] = parent["cancel_request"]
                member["revoked"] = True
                self._save(member)
            if active:
                self.job_cancellations.setdefault(parent["job_id"], threading.Event()).set()
                if group is not None and group["status"] in ("queued", "running"):
                    # Stops the merged build before any effect; the others rebuild without this release.
                    self.job_cancellations.setdefault(group["job_id"], threading.Event()).set()
            else:
                self._mirror_batch(parent)
                self._start_next()
        view = self._view(job)
        compact = {key: view[key] for key in ("job_id", "operation", "status", "phase", "progress_note",
                                               "reason", "cancellation", "failure_line", "failing_tests") if key in view}
        disposition = ("stop_requested" if parent["status"] in ("queued", "running") else parent["status"])
        return {"job_id": job["job_id"], "job": compact, "affected_job_ids": affected,
                "disposition": disposition, "status": compact.get("status"),
                "next": "Wait for the job's end or notice; inspect build_work status with job_id for detail."}

    def _queue_changes(self, job):
        folder = self.state / job["job_id"]
        paths = [folder / name for name in ("base.tar", "task.tar")]
        stamp = tuple((p.stat().st_size, p.stat().st_mtime_ns) for p in paths)
        cached = self.queue_index.get(job["job_id"])
        if cached and cached[0] == stamp:
            return cached[1]
        # Retain only fingerprints, never source bodies, in the read cache.
        base, task = [release.entries(p.read_bytes(), context_digest) for p in paths]
        changed = {name: ((base[name][0], hashlib.sha256(base[name][1]).hexdigest()) if name in base else None,
                          (task[name][0], hashlib.sha256(task[name][1]).hexdigest()) if name in task else None)
                   for name in sorted(set(base) | set(task)) if base.get(name) != task.get(name)}
        if len(self.queue_index) >= 64:
            self.queue_index.pop(next(iter(self.queue_index)))
        self.queue_index[job["job_id"]] = (stamp, changed)
        return changed

    def _decision_parked(self, job):
        """A release paused on a decision past install_safety.decision_hold_seconds (lifecycle.decision_parked): it has
        given up its queue place, so queue views no longer put it ahead of anyone."""
        if job.get("status") != "needs_decision":
            return False
        lifecycle = self._lifecycle()
        return lifecycle.decision_parked(job, time.time(), lifecycle.install_safety(CONFIG.get("scheduler"))["decision_hold_seconds"])

    def _queue_preflight(self, job, administrator=False):
        pending = ("queued", "running", "needs_decision")
        if not job.get("isolated") or job["status"] not in pending:
            return None
        peers = sorted((peer for peer in self.jobs.values()
                        if peer["job_id"] != job["job_id"] and peer.get("isolated")
                        and peer["status"] in pending and not peer.get("batch_parent") and not self._decision_parked(peer)
                        and (administrator or (peer["user_id"], peer["workspace"]) ==
                             (job["user_id"], job["workspace"]))),
                       key=lambda peer: (peer.get("operation") not in HOT_OPERATIONS, peer["created_at"], peer["job_id"]))
        report = {"checked_at": time.time(), "peers": [], "peer_count": len(peers),
                  "truncated": False, "advisory": True}
        try:
            own = self._queue_changes(job)
        except (OSError, ValueError, KeyError, tarfile.TarError):
            return report | {"status": "unavailable"}
        conflicts = 0
        for peer in peers[:16]:
            item = {"job_id": peer["job_id"]}
            try:
                other = self._queue_changes(peer)
                overlap = sorted(set(own) & set(other))
                first, second = (own, other) if (
                    job.get("operation") not in HOT_OPERATIONS, job["created_at"], job["job_id"]) <= (
                    peer.get("operation") not in HOT_OPERATIONS, peer["created_at"], peer["job_id"]) else (other, own)
                bad = [name for name in overlap if first[name][1] not in second[name]]
                conflicts += bool(bad)
                same_caller = (job["user_id"], job["workspace"], job.get("access_fingerprint")) == (
                    peer["user_id"], peer["workspace"], peer.get("access_fingerprint"))
                reason = ("Conflicting edits" if bad else
                          "Different caller or authorization" if not same_caller else
                          "Build already started" if job["status"] == "running" or peer["status"] == "running" else
                          "Source decision pending" if "needs_decision" in (job["status"], peer["status"]) else
                           "Fast releases run separately" if job["operation"] != "build_deploy" or peer["operation"] != "build_deploy" else
                          "Compatible changes; may share a build")
                item.update(reason=reason, compatible=not bad,
                            shared_build_eligible=reason == "Compatible changes; may share a build",
                            overlap_count=len(overlap), conflict_count=len(bad),
                            paths=(bad or overlap)[:3], paths_truncated=len(bad or overlap) > 3)
            except (OSError, ValueError, KeyError, tarfile.TarError):
                item.update(reason="Queued source unavailable", compatible=None, shared_build_eligible=False)
            # Dashboard/tool responses remain bounded even with a large queue.
            if len(canonical(report | {"peers": report["peers"] + [item]})) > 1472:
                report["truncated"] = True
                break
            report["peers"].append(item)
        report["truncated"] |= len(report["peers"]) < len(peers)
        report["status"] = "conflicts" if conflicts else "checked"
        return report

    def _queue_block(self, job):
        """Why a queued job is waiting and which jobs are ahead of it."""
        def order(value):
            return (value.get("operation") not in HOT_OPERATIONS, value.get("created_at") or 0, value.get("job_id") or "")
        # An ahead-of-time merge check holds nothing and never runs ahead of a queued job.
        pending = sorted((value for value in self.jobs.values()
                          if value.get("status") in {"queued", "running", "needs_decision"}
                          and value.get("check_task") != "merge_precheck"
                          and (value is job or not self._decision_parked(value))), key=order)
        position = next((index + 1 for index, value in enumerate(pending) if value is job), 1)
        ahead = []
        for other in pending[:position - 1][:8]:
            same_caller = (other.get("user_id"), other.get("workspace")) == (job.get("user_id"), job.get("workspace"))
            item = {"job_id": other["job_id"][:8], "operation": other.get("operation"),
                    "phase": other.get("phase"), "status": other.get("status"),
                    "running_seconds": int(max(0, time.time() - (other.get("started_at") or other.get("created_at") or time.time())))}
            if same_caller and other.get("task_id"): item["task_id"] = other["task_id"]
            ahead.append(item)
        maintenance = self._maintenance()
        hold = self._queue_hold()
        if maintenance.get("drained") and job.get("operation") != "check":
            owner = next((v for v in self.work.values() if v.get("task_id") == maintenance.get("task_id")), None)
            session = self.scheduler.session(owner.get("key")) if owner else None
            blocker = {"kind": "drain", "task_id": maintenance.get("task_id"), "session": session,
                       "detail": "broker maintenance drain for task %s's broker install (session %s)%s" % (
                           maintenance.get("task_id"), session or "unknown",
                           "; fast releases start while a long job runs" if job.get("operation") in HOT_OPERATIONS else "")}
        elif hold is not None:
            blocker = {"kind": "uncertain_release", "job_id": hold.get("job_id"), "task_id": hold.get("task_id")}
        elif job.get("waiting_reason"):
            blocker = {"kind": "waiting_reason", "detail": job["waiting_reason"]}
        elif (running := next((other for other in pending[:position - 1] if other.get("status") == "running"
                               and other.get("operation") not in HOT_OPERATIONS), None)) is not None:
            # Name the running job's own operation; another caller's task stays unnamed, as in jobs_ahead.
            operation = running.get("operation") or "job"
            label = {"check": "check", "build": "release build", "build_deploy": "release build"}.get(operation, operation.replace("_", " "))
            same_caller = (running.get("user_id"), running.get("workspace")) == (job.get("user_id"), job.get("workspace"))
            owner = running.get("task_id") if same_caller and running.get("task_id") else "another task"
            blocker = {"kind": "running_job", "operation": operation, "job_id": (running.get("job_id") or "")[:8],
                       "detail": f"running {label} for {owner}"}
        elif job.get("operation") in HOT_OPERATIONS and any(
                other.get("status") in {"queued", "running"} and other is not job for other in pending):
            blocker = {"kind": "fast_release_queue", "detail": "earlier queued release"}
        else:
            blocker = {"kind": "queue_order", "detail": "waiting for an earlier job"}
        return {"position": position, "total_pending": len(pending), "blocker": blocker,
                "jobs_ahead": ahead, "progress_note": progress_note(job)}

    def _view(self, job, administrator=False, log_cursor=None, detail=None, offset=0):
        live = job.get("execution_observation", {})
        live_tail = "".join(event["text"] for event in live.get("events", [])) if live.get("state") in {"executing", "paused"} else ""
        raw = scrub(job.get("log", "") + live_tail, self.runner.secrets).encode("utf-8") if log_cursor is None else b""
        tail = bounded_text(raw, PUBLIC_LOG)
        view = {key: job[key] for key in ("job_id", "operation", "status", "phase", "inputs_sha256", "created_at", "images", "rollback", "changed_paths", "tool_name", "access_fingerprint", "isolated", "batch_parent", "batch_members", "synchronization", "sync_ack_digest", "maintenance", "consumer_adoption", "consumer_before", "plugin_artifacts", "resource_waiting", "engine_execution_modes", "engine_artifacts", "compiler_memory_cap", "compiler_cap_outcomes", "compiler_recipe", "compiler_runtime", "linker_proof", "test_filter", "feature_profile", "linked_stable", "optimized_mode_equivalence", "package_memory_cap", "package_cap_outcomes", "package_failures", "publication_policy_version", "preparation", "dependency_bases", "dependency_refresh", "packaging_preflight", "packaging_resume", "compiler_checkpoint", "dependency_cache", "check_task", "test_group", "test_repeat", "test_run_timeout", "test_group_result", "runtime_preflight", "verification_cache", "focused_verification", "sidekick", "test_reuse", "rust_test_rerun", "rust_test_base", "phase_timings", "active_verification", "publication_wait", "publication_wait_history", "last_resource_wait", "broker_install", "browser_sync", "ui_test_failure", "ui_test_override", "ui_test_selection", "ui_test_result", "python_test_selection", "python_test_result", "early_work", "finished_at", "rebuild_closeout", "merge", "merge_members", "merge_round", "host_helper") if key in job}
        if isinstance(view.get("compiler_runtime"),dict):
            # The installed package lists run to tens of kilobytes and push the failure fields out of a reader's view.
            view["compiler_runtime"]={key:value for key,value in view["compiler_runtime"].items() if key not in ("before_packages","after_packages")}
        for key in ("publication_wait","resource_waiting"):
            if view.get(key,{}).get("state","waiting")=="waiting"and view.get(key,{}).get("since"):
                view[key]={**view[key],"elapsed_seconds":round(max(0,time.time()-view[key]["since"]),3)}
        for key in ("failure_kind", "failing_tests", "failure_line"):
            if job.get(key):
                view[key] = scrub(job[key], self.runner.secrets) if isinstance(job[key], str) else [scrub(name, self.runner.secrets) for name in job[key]]
        if "reason" in job:
            # Compiler failures are at the end of a bounded build transcript.
            reason = scrub(job["reason"], self.runner.secrets).encode("utf-8")[-4096:].decode("utf-8", "ignore")
            # Test failures are named early in the transcript and cut from its tail, so lead
            # with them: chat notices quote only the first few hundred characters.
            if view.get("failing_tests"):
                reason = "failing tests: " + ", ".join(view["failing_tests"]) + (". " + view["failure_line"] if view.get("failure_line") else "") + "\n" + reason
            elif view.get("failure_line"):
                # A compile error sits among warnings in the transcript tail: lead with the error line itself.
                reason = "error: " + view["failure_line"] + "\n" + reason
            view["reason"] = reason
        # A failed release's end names the exact reopen call, so its notice needs no status read first.
        task = next((i for i in getattr(self, "work", {}).values() if i.get("job_id") == job["job_id"]), None)
        if job.get("phase") == "superseded":
            # A replaced check deployed nothing and leaves its task open: no reopen.
            view["next_step"] = ("This check was replaced by newer check " + str(job.get("superseded_by")) +
                                 " on the same task; nothing was deployed and the task stays open. Wait for that check's notice.")
        elif task is not None and job.get("operation") != "check" and self.scheduler.failed_release(task):
            view["next_step"] = failed_release_reopen(self.scheduler.store, task)
        elif job.get("phase") == "awaiting_ui_test_decision" and job.get("status") == "needs_decision" and job.get("ui_test_failure"):
            view["next_step"] = ui_decision_next(job)
        elif job.get("status") == "completed" and job.get("audit_id"):
            step = self._audit_evidence_next(job)
            if step:
                view["next_step"] = step
        if job.get("status") == "needs_decision" and isinstance(job.get("synchronization"), dict):
            # A paused drift report was taken earlier; decide recomputes it and refuses a
            # stale digest. Name when it was taken instead of presenting it as current.
            view["paused_decision"] = {
                "taken_at": job.get("synchronization_at"),
                "may_be_stale": True,
                "current_digest_needed": job["synchronization"].get("digest"),
                "next": "Send build_work action=decide sync_decision=proceed with expected_sync_digest; "
                        "a stale digest returns the freshly computed report rather than resuming."}
        # Flaky tests stay visible: a test that passed only on its re-run, with how often that happened lately.
        rerun = rerun_report(job, self.jobs.values())
        if rerun:
            view["passed_on_rerun"] = rerun
        preflight = self._queue_preflight(job, administrator) if log_cursor is None else None
        if preflight is not None:
            view["queue_preflight"] = preflight
        view["progress_note"] = progress_note(job)
        if job.get("status") == "queued":
            view["queue"] = self._queue_block(job)
        parent = self.jobs.get(job.get("batch_parent"), job)
        pending = parent["status"] in ("queued", "running", "needs_decision")
        view["cancellation"] = {"available": pending and not parent.get("cancel_request"),
            "mode": "deployment_stop" if parent.get("effects_started") else
                    "queued" if parent["status"] in ("queued", "needs_decision") and parent["job_id"] not in (self.active, self.active_ui) else "build_stop",
            "requested": bool(parent.get("cancel_request")),
            "affected_job_ids": [parent["job_id"], *parent.get("batch_members", [])]}
        if parent.get("cancel_request"):
            view["cancellation"]["requested_at"] = parent["cancel_request"]["requested_at"]
        now = time.time()
        view["response_generated_at"] = now
        view["status_updated_at"] = job.get("status_updated_at")
        observation = job.get("execution_observation")
        if observation:
            observation = json.loads(json.dumps(observation))
            events = observation.pop("events", [])
            end = observation.get("next_cursor", 0)
            first = events[0]["cursor"] if events else end + 1
            cursor = 0 if log_cursor is None else log_cursor
            reset = cursor > end
            observation["log_read"] = {"after": cursor, "next_cursor": end, "first_cursor": first,
                "gap": reset or cursor < first - 1, "cursor_ahead": reset,
                "events": [event for event in events if reset or event["cursor"] > cursor],
                "cursor_scope": "job; durable across restart; gaps require explicit reader acknowledgment"}
            if log_cursor is None:
                observation["log_read"] = {"next_cursor": end, "first_cursor": first,
                    "incremental_read_available": True, "request_log_cursor": True}
            heartbeat = observation.get("heartbeat_at")
            observation["heartbeat_age_seconds"] = max(0, now-heartbeat) if heartbeat else None
            observation["stale"] = heartbeat is None or now-heartbeat > 10
            observation["silence_warning"] = (job["status"] == "running" and observation.get("state") == "executing" and
                now-(observation.get("last_output_at") or observation.get("started_at", now)) > 60)
            sample = observation.get("resources", {}).get("sampled_at")
            if sample and now-sample > 10:
                observation["resources_status"] = "stale"
            observation["command_state"] = observation.get("state")
            if job["status"] not in {"queued", "running", "needs_decision"}:
                observation["state"] = "terminal"
            elif job.get("resource_waiting", {}).get("state") == "waiting":
                observation["state"] = "resource_waiting"
            elif observation.get("state") == "terminal":
                observation["state"] = "between_commands"
            active_test = observation.get("test_progress", {}).get("active")
            if active_test:
                active_test["long_running"] = active_test["observed_seconds"] >= 60
            if view.get("active_verification"):
                observation["is_current_phase"] = observation.get("verification_id") == view["active_verification"]["id"]
            view["execution_observation"] = observation
        else:
            view["execution_observation"] = {"reporting": "unavailable", "state":
                "resource_waiting" if job.get("resource_waiting", {}).get("state") == "waiting" else job["status"]}
        current = view.get("active_verification")
        if current:
            view["phase"] = current["phase"]
        view["execution_state"] = ("terminal" if job["status"] not in {"running", "queued", "needs_decision"}
            else "resource_waiting" if job.get("resource_waiting", {}).get("state") == "waiting"
            else "paused" if job["status"] == "needs_decision"
            else "queued" if job["status"] == "queued"
            else view["execution_observation"].get("state", "unavailable") if observation and (not current or observation.get("verification_id") == current["id"])
            else "preparing" if current else "unavailable")
        view["execution_history"] = job.get("execution_history", [])[-1:] if administrator else job.get("execution_history", [])
        view["task_id"] = job.get("task_id")
        view["phase_history"] = job.get("phase_history", [])[-32:]
        # Readers see a compact view: lead with what a finished job means (state, commit,
        # stages, failing tests), replace the long lists with counts, and page them on request
        # with detail=. The whole record stays on the job and in the full view.
        closeout = job.get("rebuild_closeout") or {}
        summary = {"status": job.get("status"), "phase": job.get("phase"),
                   **({"commit": closeout["commit"]} if closeout.get("commit") else {}),
                   **({"closeout": closeout["status"]} if closeout.get("status") else {}),
                   "stages": [stage_summary(t) for t in job.get("phase_timings") or [] if t.get("seconds") is not None][-12:],
                   **({"failing_tests": view["failing_tests"]} if view.get("failing_tests") else {})}
        heavy = ("preparation", "plugin_artifacts", "engine_artifacts", "compiler_runtime", "phase_timings")
        view = {"summary": summary, **{k: v for k, v in view.items() if k not in heavy}, **{k: view[k] for k in heavy if k in view}}
        if detail == "record":
            # The full record as JSON text, paged like the log, so no field is out of reach.
            text = json.dumps(view | {"log": tail}, ensure_ascii=False, default=str)
            if type(offset) is not int or offset < 0:
                raise ValueError("Invalid detail offset")
            start = min(offset, len(text))
            end = min(start + DETAIL_PAGE_BYTES, len(text))
            return {"job_id": job.get("job_id"), "status": job.get("status"), "detail": "record",
                    "total": len(text), "offset": start, "next_offset": end if end < len(text) else None,
                    "record": text[start:end]}
        if detail not in (None, "full"):
            return self.detail_page(job, detail, offset)
        if detail == "full":
            return view | ({"log": tail, "log_truncated": len(raw) > PUBLIC_LOG, "log_bytes": len(raw)} if log_cursor is None else {"legacy_log_omitted": True})
        # Compact default: counts replace the long lists, which `detail` pages on request.
        preparation = dict(view.pop("preparation", None) or {})
        required = list(preparation.pop("required_tests", None) or [])
        stale = list(preparation.get("stale_attempts") or [])
        if stale:
            preparation["stale_attempts"] = stale[-3:]
            preparation["stale_attempts_total"] = len(stale)
        if preparation:
            view["preparation"] = preparation
        plugin = view.pop("plugin_artifacts", None) or []
        engine = view.pop("engine_artifacts", None) or []
        phases = view.get("phase_timings") or []
        view["phase_timings"] = phases[-COMPACT_PHASES:]
        view["counts"] = {"required_tests": len(required), "plugin_artifacts": len(plugin),
                          "engine_artifacts": len(engine), "phase_timings": len(phases),
                          "log_bytes": len(raw) if log_cursor is None else len(job.get("log", ""))}
        view["detail_sections"] = {"sections": list(DETAIL_SECTIONS), "page_entries": DETAIL_PAGE,
                                   "note": "One section per call: detail=<section> with offset; the Builds page has the whole report."}
        return view | ({"log": bounded_text(raw, LOG_EXCERPT), "log_truncated": len(raw) > LOG_EXCERPT,
                        "log_bytes": len(raw)} if log_cursor is None else {"legacy_log_omitted": True})

    def detail_page(self, job, section, offset=0):
        """One page of a job's long lists: required tests, artifacts, preparation fields or phase timings."""
        if section not in DETAIL_SECTIONS:
            raise ValueError("detail must be one of " + ", ".join(DETAIL_SECTIONS))
        if type(offset) is not int or offset < 0:
            raise ValueError("Invalid detail offset")
        preparation = job.get("preparation") or {}
        if section == "tests":
            rows = list(preparation.get("required_tests") or [])
        elif section == "preparation":
            rows = [{"field": field, "value": value} for field, value in preparation.items() if field != "required_tests"]
        elif section == "phases":
            # Timings hold only finished stages, so the job's current or failed stage comes last.
            rows = list(job.get("phase_timings") or [])
            rows.append({"phase": job.get("phase"), "outcome": job.get("status"),
                        "reason": job.get("reason") or job.get("waiting_reason"), "current": True})
        elif section == "log":
            raw = scrub(job.get("log", ""), self.runner.secrets)
            # Page the stored log in chunks so the full transcript is reachable.
            chunk = DETAIL_PAGE_BYTES
            start = min(offset, len(raw))
            end = min(start + chunk, len(raw))
            return {"job_id": job.get("job_id"), "status": job.get("status"), "detail": "log",
                    "total": len(raw), "offset": start, "next_offset": end if end < len(raw) else None,
                    "log": raw[start:end], "log_bytes": len(raw)}
        else:
            rows = [{"kind": "plugin", **(row if isinstance(row, dict) else {"artifact": row})}
                    for row in job.get("plugin_artifacts") or []]
            engine = job.get("engine_artifacts") or []
            for key, row in (engine.items() if isinstance(engine, dict) else ((None, row) for row in engine)):
                rows.append({"kind": "engine", **(row if isinstance(row, dict) else {"artifact": row}),
                             **({"id": key} if key is not None else {})})
        start = min(offset, len(rows))
        page = []
        for row in rows[start:start + DETAIL_PAGE]:
            if page and len(json.dumps([*page, row], ensure_ascii=False).encode("utf-8")) > DETAIL_PAGE_BYTES:
                break
            page.append(row)
        end = start + len(page)
        return {"job_id": job.get("job_id"), "status": job.get("status"), "reason": job.get("reason"),
                "failure_line": job.get("failure_line"), "detail": section, "total": len(rows),
                "offset": start, "next_offset": end if end < len(rows) else None, "entries": page}

    def _rust_test_result(self, job):
        if job.get("rust_tests"):
            return job["rust_tests"]
        if job["operation"] in HOT_OPERATIONS:
            return {"status": "not_required",
                    "summary": "Compatible assets/plugin; no core Rust build required"}
        if job["status"] == "completed" and job.get("images", {}).get("api"):
            return {"status": "passed",
                    "summary": "Confirmed by successful tested API image; detailed test output was not retained"}
        if job["status"] in ("queued", "running"):
            return {"status": "not_started"}
        return {"status": "unavailable",
                "summary": "Structured test result was not recorded; inspect the failure reason"}

    def _lease(self, job):
        if self.scheduler.mode=="enforce"and job.get("ownership_id"):self.scheduler.assert_job(job)
        if job.get("revoked"):
            raise PermissionError("%s; no automatic replay" % job.get("revoke_reason", "host job authorization revoked"))
        if job.get("lease_until", 0) <= time.time():
            raise PermissionError("host job authorization expired; no automatic replay")

    def _batch_lease(self, job):
        if job.get("merge_members"):
            return self._merge_lease(job)
        self._lease(job)
        for member_id in job.get("batch_members", []):
            self._lease(self.jobs[member_id])

    def _merge_settings(self):
        """The scheduler settings, read at each decision from the installed settings file, so switching
        scheduler.merge_queued_releases or merge_precheck needs no install. None when the file is unreadable."""
        try:
            return (_config_module.load()["scheduler"] if os.environ.get("WEBAGENT_BUILD_CONFIG")
                    else CONFIG.get("scheduler", {}))
        except Exception as error:  # noqa: BLE001 - merging is optional; the head builds alone
            broker_log("merge settings unreadable, merging off: " + type(error).__name__)
            return None

    def _merge_policy(self):
        """(on, max_members) from the live settings; an unreadable file reads as off."""
        settings = self._merge_settings()
        return (False, 1) if settings is None else scheduler_module.merge_policy(settings)

    def _merge_session(self, job):
        """The owning chat a release counts against for the per-session limit of one merged build."""
        item = self.work.get(job.get("ownership_id")) or {}
        return (item.get("provenance") or {}).get("session_id") or task_session(item) or job.get("workspace")

    def _merge_form(self, head, pending, live, head_changed, reserved):
        """Form a merged build headed by head from releases queued right now (README "Merged releases").

        Returns (group, candidate) with the group record saved and its members waiting quietly, or None so the
        head builds alone exactly as before. Nothing is changed on any job until the group is fully prepared."""
        on, size = self._merge_policy()
        if not on or self.task_ui_waivers(head):
            return None
        try:
            checkout = self._checkout_live()
            light = scheduler_module.merge_light_size(self._merge_settings() or {})
            members, prepared = self._merge_selection(head, pending, live, size, head_changed, reserved, light)
            if len(members) < 2:
                return None
            # An ahead-of-time check's verdict for exactly this set (or a passing half after a split) decides it.
            members, precheck = self._precheck_choose(members, live)
            if len(members) < 2:
                return None
            merged, union, base_entries = self._merge_candidate(members, live, checkout)
            digest, _ = context_digest(merged)
            identity = str(uuid.uuid4())
            folder = self.state / identity
            folder.mkdir(mode=0o700)
            (folder / "base.tar").write_bytes(release.archive(base_entries, context_digest))
            (folder / "task.tar").write_bytes(merged)
            (folder / "candidate.tar").write_bytes(merged)
            (folder / "admitted_base.tar").write_bytes(live)
            release.extract(folder / "release", merged, context_digest)
        except Exception as error:  # noqa: BLE001 - merging is optional; the head builds alone
            broker_log("merge not formed: " + type(error).__name__ + ": " + scrub(str(error), self.runner.secrets)[:200])
            return None
        return self._merge_record(head, members, prepared, identity, folder, merged, union, digest, live, precheck)

    def _merge_selection(self, head, pending, live, size, head_changed=None, reserved=None, light=1):
        """(members, prepared): the head and the queued releases that would join it now (scheduler.merge_select).
        reserved None (an ahead-of-time check while the slot is busy) skips the queue-token check only."""
        checkout = self._checkout_live()
        active = [self.jobs[key] for key in self.active_jobs] if reserved is not None else []
        prepared = {} if head_changed is None else {head["job_id"]: (list(head_changed), head.get("synchronization"))}
        def admit(job):
            # The same per-job checks the job's own admission makes: queue order, drain, lease and authority.
            try:
                # A release with its own UI waivers builds alone: a merged build's UI tests honour none.
                return (job.get("publication_policy_version", 0) == head.get("publication_policy_version", 0)
                        and not self.task_ui_waivers(job)
                        and (reserved is None or self.scheduler.queue_eligible(job, active, set(reserved)))
                        and self._maintenance_allowed({"local_caller": job.get("user_id") in scheduler_module.LOCAL_OPERATORS},
                                                      {"task_id": job.get("task_id")})
                        and self._lease(job) is None)
            except (ValueError, PermissionError):
                return False

        def paths_of(job):
            if job["job_id"] not in prepared:
                try:
                    folder = self.state / job["job_id"]
                    base = (folder / "base.tar").read_bytes()
                    candidate, changed = release.candidate(base, (folder / "task.tar").read_bytes(), live, context_digest,
                                                           allow_empty=True, checkout=checkout)
                    candidate, changed = self._docs_index_candidate(candidate, changed)
                    report = self._sync_report(live, candidate, [p for p in changed if p != docs_index.INDEX_PATH], base=base)
                except Exception:  # noqa: BLE001 - a draft that does not fit now is admitted alone at its own turn
                    return None
                # Joining never pauses a release: one that needs a decision gets it at its own turn.
                prepared[job["job_id"]] = (changed, report) if not report["affected"] else ([], None)
            return [p for p in prepared[job["job_id"]][0] if p != docs_index.INDEX_PATH]

        queued = [job for job in pending if job.get("status") == "queued" and job["job_id"] not in self.active_jobs]
        return scheduler_module.merge_select(head, queued, size, self._merge_session, paths_of, admit, light), prepared

    def _merge_candidate(self, members, live, checkout):
        """(merged, union, base_entries): the re-merge a release makes anyway, each member's draft in queue order
        onto live source; base_entries hold, for each member's own paths, the bytes that member started from."""
        merged, union, base_entries = live, set(), release.entries(live, context_digest)
        for member in members:
            folder = self.state / member["job_id"]
            own_base = (folder / "base.tar").read_bytes()
            merged, paths = release.candidate(own_base, (folder / "task.tar").read_bytes(), merged, context_digest,
                                              allow_empty=True, checkout=checkout)
            union.update(paths)
            # The group's base holds, for each member's own paths, the bytes that member started from, so
            # promotion's live-file checks compare each path with its own task's base as a single release does.
            own = release.entries(own_base, context_digest)
            for path in paths:
                if path in own:
                    base_entries[path] = own[path]
                else:
                    base_entries.pop(path, None)
        merged, union = self._docs_index_candidate(merged, sorted(union))
        return merged, union, base_entries

    def _merge_record(self, head, members, prepared, identity, folder, merged, union, digest, live, precheck=None):
        """Save the group record and move its members to their quiet wait; returns (group, candidate)."""
        caps = {key: max(values) for key in ("compiler_memory_cap", "package_memory_cap")
                if (values := [m[key] for m in members if type(m.get(key)) is int])}
        group = {"job_id": identity, "request_key": "merge-group-" + identity, "operation": "build_deploy", "isolated": True,
                 "status": "queued", "phase": "admitted", "created_at": time.time(),
                 "user_id": scheduler_module.MERGE_GROUP_OWNER, "workspace": scheduler_module.MERGE_GROUP_OWNER,
                 "task_id": None, "tool_name": "build_work", "summary": "Merged build of %d releases" % len(members),
                 "merge_members": [m["job_id"] for m in members], "merge_cohort": scheduler_module.merge_cohort(head),
                 "merge_round": max((m.get("merge") or {}).get("round", 0) for m in members),
                 "lease_until": min(m.get("lease_until", 0) for m in members), "access_fingerprint": "0" * 64, "revoked": False,
                 "inputs_sha256": digest, "base_inputs_sha256": context_digest(live)[0], "changed_paths": union,
                 "release_root": str(folder / "release"), "images": {}, "log": "",
                 "publication_policy_version": head.get("publication_policy_version", 0), **caps,
                 **({"merge_precheck": precheck} if precheck else {}),
                 "merge_route": "compile" if any(scheduler_module.merge_route(m) == "compile" for m in members) else "test"}
        for member in members:
            changed, report = prepared[member["job_id"]]
            member.update(status="running", phase="batched_waiting", changed_paths=list(changed),
                          merge=dict(member.get("merge") or {}, group=identity, size=len(members),
                                     route=scheduler_module.merge_route(member)))
            if report is not None:
                member["synchronization"] = report
            member.pop("waiting_reason", None)
            self._save(member)
        self.jobs[identity] = group
        self.requests[group["request_key"]] = identity
        self._save(group)
        self._merge_count(group["merge_route"], groups=1)
        broker_log("merged build " + identity[:8] + " of %d releases (%s route)" % (len(members), group["merge_route"]))
        return group, merged

    # Ahead-of-time check of the next merged source (README "Merged releases", design-merge-precheck): while a
    # build holds the slot, the set that would start next is checked on the sidekick only, on top of the running
    # build's own candidate (the source that is live once it lands). Verdicts live in memory, keyed by that base and
    # the exact set; one applies only when live source equals its base. Stale or inconclusive verdicts never apply.
    PRECHECK_SECONDS = 30
    PRECHECK_VERDICTS = 32

    def _precheck_key(self, base_digest, members):
        return hashlib.sha256(canonical([base_digest, [[m["job_id"], m.get("inputs_sha256") or ""] for m in members]])).hexdigest()

    def _precheck_verdict(self, live, members):
        return (self.__dict__.get("_precheck_verdicts") or {}).get(self._precheck_key(context_digest(live)[0], members))

    def _precheck_choose(self, members, live):
        """(members, precheck job id): the set itself when its check passed on this live source; after an
        unattributed failure ("split") the first half that passed, so it starts alone and the rest wait; otherwise
        the set as without a check."""
        if not self.__dict__.get("_precheck_verdicts"):
            return list(members), None
        digest, sub = context_digest(live)[0], list(members)
        while True:
            verdict = (self._precheck_verdicts.get(self._precheck_key(digest, sub)) or {})
            if verdict.get("status") == "passed":
                return sub, verdict.get("job_id")
            if verdict.get("status") != "split" or len(sub) < 2:
                return list(members), None
            sub = scheduler_module.merge_split(sub)[0]

    def _precheck_apply(self):
        """Apply a pinned failure found on a predicted base only once that base is live (the build it was checked on
        top of landed); drop verdicts whose base can no longer become live. Caller holds self.lock."""
        verdicts = self.__dict__.get("_precheck_verdicts") or {}
        if not any(v.get("pending") for v in verdicts.values()):
            return
        digest = context_digest(self._current_release_blob())[0]
        for key, verdict in list(verdicts.items()):
            if not verdict.get("pending"):
                continue
            if verdict["base"] == digest:
                verdict["pending"] = False
                member = self.jobs.get(verdict["pinned"]) or {}
                if member.get("status") == "queued" and (member.get("inputs_sha256") or "") == verdict["inputs"]:
                    self._merge_fail_member(member, verdict["reason"], verdict["fields"], verdict["excerpt"],
                                            merge_precheck={"job_id": verdict["job_id"], "base_job": verdict["base_job"]})
            elif (self.jobs.get(verdict["base_job"]) or {}).get("status") not in ("queued", "running"):
                verdicts.pop(key)  # its base build failed, or live moved past it: it never applies

    def _precheck_cancel(self, reason):
        running = self.__dict__.get("_precheck_running")
        if running and not running["event"].is_set():
            if running.get("job") is not None:
                running["job"]["precheck_cancel_reason"] = reason
            running["event"].set()

    def _precheck_watch(self):
        # Waits on its own Event, never time.sleep: nothing patched on this module's clock reaches this thread.
        pause = threading.Event()
        while not self.stopping:
            try:
                self._precheck_tick()
            except Exception as error:  # noqa: BLE001 - an optional check never stops the broker
                broker_log("merge precheck tick failed: " + type(error).__name__ + ": " + str(error)[:200])
            for _ in range(self.PRECHECK_SECONDS):
                if self.stopping or not self.__dict__.get("_precheck_watching"):
                    return
                pause.wait(1)

    def _precheck_ensure_watch(self):
        """Start the ahead-of-time check's watcher only while scheduler.merge_precheck is on (read live, at most every
        PRECHECK_SECONDS from _start_next); it stops itself once the setting is off. No thread exists while it is off."""
        if self.stopping:
            return
        thread = self.__dict__.get("_precheck_thread")
        if thread is not None and thread.is_alive():
            return
        now = time.monotonic()
        if now - self.__dict__.get("_precheck_checked_at", -self.PRECHECK_SECONDS) < self.PRECHECK_SECONDS:
            return
        self._precheck_checked_at = now
        settings = self._merge_settings() or {}
        if settings.get("merge_precheck") is not True or not scheduler_module.merge_policy(settings)[0]:
            self._precheck_watching = False
            return
        self._precheck_watching = True
        self._precheck_thread = threading.Thread(target=self._precheck_watch, name="merge-precheck-watch", daemon=True)
        self._precheck_thread.start()

    def _precheck_tick(self):
        """Start (or replace) the ahead-of-time check of the set that would start next. Returns its key, or None.
        Under the broker lock only cheap reads: the set is recomputed outside it, and only when the running build
        or the queued releases changed. Nothing is recorded and nothing runs here until the sidekick is claimed."""
        settings = self._merge_settings() or {}
        on, size = scheduler_module.merge_policy(settings)
        executor = getattr(self.runner, "executor", None)
        with self.lock:
            if (not on or settings.get("merge_precheck") is not True or self.stopping or executor is None
                    or self.scheduler.mode != "enforce"):
                self._precheck_cancel("merge_precheck is off")
                if not on or settings.get("merge_precheck") is not True:
                    self._precheck_watching = False
                return None
            build = next((self.jobs[key] for key in self.active_jobs
                          if (self.jobs.get(key) or {}).get("operation") == "build_deploy"), None)
            if build is None:
                return None  # the slot is free: the next start decides exactly as without this check
            # The running build claims the sidekick for its own test half first; until it has (or will never), wait.
            claim = (build.get("sidekick") or {}).get("decision")
            if claim == "started" or (claim is None and executor.sidekick(build) is not None):
                return None
            first = set(self._install_owner())
            pending = sorted(self.jobs.values(), key=lambda value: self._start_order(value, first))
            head = next((job for job in pending if job.get("status") == "queued" and job.get("isolated")
                         and job.get("operation") == "build_deploy" and job["job_id"] not in self.active_jobs), None)
            if head is None or not scheduler_module.merge_eligible(head):
                return None
            # A new verdict (a split sends the next check to the older half) also changes what to check.
            signature = (build["job_id"], build.get("inputs_sha256"), size, len(self.__dict__.get("_precheck_verdicts") or {}),
                         self.__dict__.get("_precheck_version", 0),
                         tuple((job["job_id"], job.get("inputs_sha256"), job.get("status")) for job in pending
                               if job.get("operation") == "build_deploy" and job.get("status") == "queued"))
            cached = self.__dict__.get("_precheck_cache")
            target = cached[1] if cached and cached[0] == signature else None
        if target is None:
            if self.task_ui_waivers(head):
                return None
            base = (self.state / build["job_id"] / "candidate.tar").read_bytes()
            base_digest = context_digest(base)[0]
            members, _ = self._merge_selection(head, pending, base, size, light=scheduler_module.merge_light_size(settings))
            if not members:
                return None
            # After an unattributed failure ("split"), the older half is checked next.
            verdicts = self.__dict__.get("_precheck_verdicts") or {}
            while len(members) > 1 and (verdicts.get(self._precheck_key(base_digest, members)) or {}).get("status") == "split":
                members = scheduler_module.merge_split(members)[0]
            target = ([m["job_id"] for m in members], self._precheck_key(base_digest, members), base_digest, build["job_id"])
            with self.lock:
                self._precheck_cache = (signature, target)
        member_ids, key, base_digest, build_id = target
        with self.lock:
            if key in (self.__dict__.get("_precheck_verdicts") or {}):
                return None
            running = self.__dict__.get("_precheck_running")
            if running and running["key"] == key and not running["event"].is_set():
                return None
            self._precheck_cancel("the set that would start next changed")
            event = threading.Event()
            self._precheck_running = {"key": key, "job": None, "event": event}
        threading.Thread(target=self._precheck_run, args=(member_ids, key, base_digest, build_id, event),
                         name="merge-precheck", daemon=True).start()
        return key

    def _precheck_run(self, member_ids, key, base_digest, build_id, event):
        """Claim the sidekick first; only then record the check and do any work here (dependency step)."""
        identity = str(uuid.uuid4())
        executor = self.runner.executor
        job = {"job_id": identity}
        settings, state, claimed, outcome, error, merged = None, {}, False, "cancelled", None, None
        try:
            settings = executor.sidekick(job)
            if not settings:
                raise executor_module.SidekickDeclined("sidekick off or not configured")
            executor.sidekick_claim(job, settings, state)
            claimed = True
            with self.lock:
                running = self.__dict__.get("_precheck_running")
                build = self.jobs.get(build_id) or {}
                if (event.is_set() or not running or running["event"] is not event
                        or build.get("status") != "running" or build_id not in self.active_jobs):
                    raise PermissionError("the set or the running build changed while the sidekick was claimed")
                members = [self.jobs[member_id] for member_id in member_ids]
                now = time.time()
                job.update({"request_key": "merge-precheck-" + identity, "operation": "check",
                            "check_task": "merge_precheck", "status": "running", "phase": "merge_precheck",
                            "created_at": now, "started_at": now, "user_id": scheduler_module.MERGE_GROUP_OWNER,
                            "workspace": scheduler_module.MERGE_GROUP_OWNER, "task_id": None, "isolated": False,
                            "images": {}, "log": "", "lease_until": now + 3600, "access_fingerprint": "0" * 64,
                            "revoked": False,
                            "summary": "Ahead-of-time check of the next build (%d release%s) on top of build %s"
                                       % (len(members), "s" * (len(members) > 1), build_id[:8]),
                            "merge_precheck": {"key": key, "members": member_ids, "base_sha256": base_digest,
                                               "base_job": build_id}})
                self.jobs[identity] = job
                self.requests[job["request_key"]] = identity
                self.job_cancellations[identity] = event
                running["job"] = job
                self._save(job)
            base = (self.state / build_id / "candidate.tar").read_bytes()
            merged, _, _ = self._merge_candidate(members, base, self._checkout_live())
            if hasattr(self.runner, "job_context"):
                self.runner.job_context.job, self.runner.job_context.event = job, event
            claimed = False  # the executor releases the sidekick from here on
            job["log"] = scrub(executor.merge_precheck(job, merged, lambda path, blob: release.extract(path, blob, context_digest),
                                                       settings, state), self.runner.secrets)[-MAX_LOG:]
            outcome = "passed"
        except PermissionError as caught:
            outcome, error = "cancelled", caught
        except executor_module.SidekickDeclined as caught:
            outcome, error = "skipped", caught
        except executor_module.PrecheckInconclusive as caught:
            outcome, error = "inconclusive", caught
        except Exception as caught:  # noqa: BLE001 - judged below on its own evidence
            outcome, error = "failed", caught
        finally:
            if claimed:
                executor.sidekick_release(settings, job, "cancelled")
            if hasattr(self.runner, "job_context"):
                self.runner.job_context.job = self.runner.job_context.event = None
        with self.lock:
            running = self.__dict__.get("_precheck_running")
            if running and running["event"] is event:
                self._precheck_running = None
            if "status" not in job:
                return  # never recorded: the sidekick could not take it, or the set moved first
            self._precheck_finish(job, member_ids, key, outcome, error, merged, base_digest, build_id)

    def _precheck_finish(self, job, member_ids, key, outcome, error, merged, base_digest, build_id):
        """Store the verdict for its base and set. A pinned failure waits (pending) until that base is live and is
        applied then (_precheck_apply); it is dropped if the base build fails. Caller holds self.lock."""
        self.job_cancellations.pop(job["job_id"], None)
        live_digest = context_digest(self._current_release_blob())[0]
        build = self.jobs.get(build_id) or {}
        members = [self.jobs.get(member_id) for member_id in member_ids]
        base_live = live_digest == base_digest or (build.get("status") == "running" and build.get("inputs_sha256") == base_digest)
        current = (base_live and not self.stopping and all(m is not None and m.get("status") == "queued" for m in members)
                   and self._precheck_key(base_digest, members) == key)
        reason = scrub(str(error or ""), self.runner.secrets)[:2000]
        verdict, pinned, fields = None, None, {}
        if outcome == "failed":
            fields = {k: (scrub(v, self.runner.secrets) if isinstance(v, str) else v) for k, v in failure_fields(error).items()}
            kind = fields.get("failure_kind")
            if kind in ("compile", "test"):
                try:
                    crates = scheduler_module.merge_crates(release.entries(merged, context_digest))
                    text = str(error) + "\n" + (getattr(error, "log", None) or "")
                    step = (job.get("sidekick") or {}).get("failed_step") if kind == "test" else None
                    failed = scheduler_module.merge_failed_packages(text, step, crates)
                    own = {m["job_id"]: [p for p in m.get("changed_paths") or self._merge_own_paths(m) if p != docs_index.INDEX_PATH]
                           for m in members if m is not None}
                    pinned = member_ids[0] if len(member_ids) == 1 else scheduler_module.merge_attribute(failed, own, crates)
                    excerpt = scrub(scheduler_module.merge_excerpt(text, kind, failed, crates), self.runner.secrets)
                except Exception as attribution:  # noqa: BLE001 - an unattributed failure is split instead
                    broker_log("merge precheck attribution failed: " + type(attribution).__name__ + ": " + str(attribution)[:200])
                    pinned = None
                verdict = {"status": "failed"} if pinned else {"status": "split"}
            else:
                outcome, verdict = "inconclusive", {"status": "inconclusive"}
        elif outcome == "passed":
            verdict = {"status": "passed"}
        elif outcome == "inconclusive":
            verdict = {"status": "inconclusive"}
        if verdict is not None and current:
            verdicts = self.__dict__.setdefault("_precheck_verdicts", {})
            verdict.update(job_id=job["job_id"], base=base_digest, base_job=build_id)
            if pinned:
                size = len(member_ids)
                on_top = "on top of build %s" % build_id[:8]
                verdict.update(pending=True, pinned=pinned, inputs=self.jobs[pinned].get("inputs_sha256") or "",
                               fields=fields, excerpt=excerpt,
                               reason=(("Failed the ahead-of-time check of the next merged build of %d releases (%s, before "
                                        "it started); the %s failure is in this change's own crates: " % (size, on_top, fields["failure_kind"]))
                                       if size > 1 else "Failed the ahead-of-time check (%s, before it started; %s): "
                                       % (on_top, fields["failure_kind"])) + (fields.get("failure_line") or fields["failure_kind"]))
            verdicts[key] = verdict
            self._precheck_version = self.__dict__.get("_precheck_version", 0) + 1
            while len(verdicts) > self.PRECHECK_VERDICTS:
                verdicts.pop(next(iter(verdicts)))
            self._precheck_apply()
        status = ("completed" if outcome in ("passed", "inconclusive") else "failed" if outcome == "failed" else "cancelled")
        job.update(status=status, phase="finished", finished_at=time.time(),
                   reason=("passed" if outcome == "passed" else outcome + (": " + reason if reason else ""))
                   + ("" if current or outcome in ("cancelled", "skipped") else "; stale (the base or the set changed), not applied"),
                   **({"precheck_verdict": {k: verdict[k] for k in ("status", "pinned", "pending") if k in verdict},
                       "precheck_pinned": pinned} if verdict else {}), **fields)
        self._save(job)

    def _merge_fail_member(self, member, reason, fields, excerpt, **extra):
        """One member's own failure, from a merged build or its ahead-of-time check: only its own reason, failing tests
        and share of the output. A plain failed release for its task: reopen, fix and finish again as usual."""
        kind = fields.get("failure_kind")
        member.update(status="failed", reason=reason, failure_kind=kind, failure_line=fields.get("failure_line") or "",
                      failing_tests=list(fields.get("failing_tests") or []) if kind == "test" else [],
                      log=excerpt, finished_at=time.time(), **extra)
        self._save(member)

    def _merge_own_paths(self, member):
        """A queued release's own changed paths against its own base (its record may not list them yet)."""
        folder = self.state / member["job_id"]
        _, changed = release.candidate((folder / "base.tar").read_bytes(), (folder / "task.tar").read_bytes(),
                                       (folder / "base.tar").read_bytes(), context_digest, allow_empty=True)
        return changed

    def _merge_count(self, route, **added):
        """Per-route counters of merged builds (groups, failed, extra_builds) in coordination/merge-stats.json, so the
        lighter route's limit (merge_light_max_members) can be raised on evidence. A group counts on the "compile"
        route when any member was admitted on a compile check. Best effort: a counter never fails a build."""
        path = self.state / "coordination" / "merge-stats.json"
        try:
            with self.lock:
                stats = json.loads(path.read_text()) if path.is_file() else {}
                row = stats.setdefault(route, {"groups": 0, "failed": 0, "extra_builds": 0})
                for key, value in added.items():
                    row[key] = row.get(key, 0) + value
                stats["updated_at"] = time.time()
                path.parent.mkdir(parents=True, exist_ok=True)
                temporary = path.with_name(".merge-stats-%s.json" % uuid.uuid4().hex)
                temporary.write_text(json.dumps(stats, sort_keys=True))
                os.replace(temporary, path)
        except (OSError, ValueError) as error:
            broker_log("merge stats not written: " + type(error).__name__)

    def _merge_waiting(self, group):
        """The members still waiting in this merged build, in queue order."""
        return [self.jobs[key] for key in group.get("merge_members", ()) if key in self.jobs
                and (self.jobs[key].get("merge") or {}).get("group") == group["job_id"]
                and ((self.jobs[key].get("status"), self.jobs[key].get("phase")) == ("running", "batched_waiting")
                     or self.jobs[key].get("status") == "uncertain")]

    def _merge_lease(self, group):
        """A merged build runs only while every member's own lease and task authority hold; the group's own
        lease follows the shortest member lease."""
        if group.get("revoked"):
            raise PermissionError("%s; no automatic replay" % group.get("revoke_reason", "merged build stopped"))
        lost = []
        for key in group["merge_members"]:
            member = self.jobs.get(key)
            if member is None or (member.get("merge") or {}).get("group") != group["job_id"]:
                lost.append(key)
                continue
            try:
                self._lease(member)
            except (PermissionError, ValueError):
                lost.append(key)
        if lost:
            raise scheduler_module.MergeMemberLost(lost)
        group["lease_until"] = min(self.jobs[key]["lease_until"] for key in group["merge_members"])

    def _merge_sync(self, group, blob):
        """Each member's own synchronization check before the first effect. A member that now needs its own
        decision pauses on its own record; the build stops before any effect and the rest rebuild without it."""
        live = self._current_release_blob()
        paused = [key for key in group["merge_members"]
                  if not self._sync_job(self.jobs[key], live, blob, self.jobs[key].get("changed_paths", ()))]
        if paused:
            raise scheduler_module.MergeRegroup(paused, "a member of the merged build paused for its own synchronization decision")

    def _merge_requeue(self, member, cohort, round_, alone=False):
        """Back to its own queue place, quietly: no notice until its own completion or its own failure."""
        # The settled group no longer names it: only cohort, round and alone travel to its next build.
        state = {key: value for key, value in member["merge"].items() if key not in ("group", "size")}
        state.update(cohort=cohort, round=round_)
        if alone:
            state["alone"] = True
        member.update(status="queued", phase="rebuilding_after_merge", merge=state)
        self._save(member)

    def _merge_failed(self, group, error):
        """A merged build that stopped before any deployment effect: settle each member on its own evidence.

        A member that left by its own action ends on its own; a failure pinned on one member fails only that member,
        with only its own share of the output; everyone else returns to the queue silently to rebuild together
        (pinned), in halves (not pinned) or as a retry (not a compile or test failure). After MERGE_MAX_ROUNDS the
        rest build alone. Caller holds self.lock."""
        waiting = [m for m in self._merge_waiting(group) if m["status"] == "running"]
        if not waiting:
            return
        now, identity, size = time.time(), group["job_id"], len(group["merge_members"])
        cohort, round_ = group.get("merge_cohort"), group.get("merge_round", 0)
        if group.get("cancel_request"):
            for member in waiting:
                member.update(status="cancelled", reason="the merged build this change was in was stopped by an administrator; "
                              "nothing went live", finished_at=now)
                self._save(member)
            return
        rest = []
        for member in waiting:
            try:
                self._lease(member)
                rest.append(member)
            except (PermissionError, ValueError) as lost:
                member.update(status="cancelled", reason=scrub(str(lost), self.runner.secrets)
                              + "; it left a merged build before any deployment effect", finished_at=now)
                self._save(member)
        if (len(rest) < len(waiting) or isinstance(error, (PermissionError, scheduler_module.MergeRegroup))
                or self.stopping):
            # Nothing against the others: they rebuild together, without the members that left.
            for member in rest:
                self._merge_requeue(member, cohort, round_)
            return
        route = group.get("merge_route", "test")
        kind = group.get("failure_kind")
        pinned, failed, crates = None, set(), {}
        text = str(error) + "\n" + (getattr(error, "log", None) or "")
        if kind in ("compile", "test"):
            try:
                crates = scheduler_module.merge_crates(release.entries((self.state / identity / "candidate.tar").read_bytes(), context_digest))
                step = (group.get("sidekick") or {}).get("failed_step") or (group.get("test_rerun") or {}).get("failed_step")
                failed = scheduler_module.merge_failed_packages(text, step if kind == "test" else None, crates)
                own = {m["job_id"]: [p for p in m.get("changed_paths", ()) if p != docs_index.INDEX_PATH] for m in rest}
                pinned = scheduler_module.merge_attribute(failed, own, crates)
            except Exception as attribution:  # noqa: BLE001 - an unattributed failure is bisected instead
                broker_log("merge attribution failed: " + type(attribution).__name__)
                pinned = None
        nxt = round_ + 1
        alone = nxt >= scheduler_module.MERGE_MAX_ROUNDS
        if pinned is not None:
            member = self.jobs[pinned]
            excerpt = scrub(scheduler_module.merge_excerpt(text, kind, failed, crates), self.runner.secrets)
            self._merge_fail_member(member, ("Failed in a merged build of %d releases; the %s failure is in %s, which "
                                    "this change alone changed or feeds: %s") % (size, kind, ", ".join(sorted(failed)),
                                    group.get("failure_line") or kind),
                                    {"failure_kind": kind, "failure_line": group.get("failure_line") or "",
                                     "failing_tests": group.get("failing_tests") or []}, excerpt)
            others = [other for other in rest if other is not member]
            for other in others:
                self._merge_requeue(other, identity + ":rest", nxt, alone)
            # Extra builds this failure causes: the rest together once, or each alone past the round limit.
            self._merge_count(route, failed=1, extra_builds=(len(others) if alone else 1) if others else 0)
        elif kind in ("compile", "test"):
            first, second = scheduler_module.merge_split([m["job_id"] for m in rest])
            for half, tag in ((first, ":a"), (second, ":b")):
                for key in half:
                    self._merge_requeue(self.jobs[key], identity + tag, nxt, alone or len(half) == 1)
            self._merge_count(route, failed=1, extra_builds=len(rest) if alone else sum(1 for half in (first, second) if half))
        else:
            # Packaging, candidate checks or input drift rarely belong to one change: retry the same members.
            for member in rest:
                self._merge_requeue(member, identity + ":retry", nxt, alone)
            self._merge_count(route, failed=1, extra_builds=len(rest) if alone else 1)

    def _merge_settle(self, group):
        """Give each member still waiting in a finished merged build its own outcome; returns the members to close
        (commit and release claims) in queue order. Caller holds self.lock."""
        status, now = group["status"], time.time()
        if status in ("queued", "running"):
            return []
        waiting, closing = self._merge_waiting(group), []
        if not group.get("effects_started"):
            # Stopped before any effect (a broker restart): they rebuild together from their stored drafts.
            for member in waiting:
                self._merge_requeue(member, group.get("merge_cohort"), group.get("merge_round", 0))
            return []
        size = len(group["merge_members"])
        if status == "completed":
            candidate = (self.state / group["job_id"] / "candidate.tar").read_bytes()
            for member in waiting:
                try:
                    (self.state / member["job_id"] / "candidate.tar").write_bytes(candidate)
                except OSError as error:
                    # It stays waiting in the group, so the next _merge_sweep settles and closes it.
                    broker_log("merged member " + member["job_id"][:8] + " not settled yet: " + type(error).__name__)
                    continue
                member.update(status="completed", phase="finished", reason="built and released in a merged build of %d "
                              "releases; this change's own paths are promoted and committed on their own" % size,
                              inputs_sha256=group["inputs_sha256"], base_inputs_sha256=group["base_inputs_sha256"],
                              images=dict(group.get("images") or {}), rollback=dict(group.get("rollback") or {}),
                              rust_tests=dict(group.get("rust_tests") or {"status": "passed"}),
                              synchronization=group.get("synchronization"), effects_started=True,
                              started_at=group.get("started_at"), finished_at=now)
                self._save(member)
                closing.append(member)
            return closing
        # One release outcome after effects began (restored, failed or uncertain): every member shares it, as a
        # single release would. Only a reason naming no other member's paths is passed on.
        others = {p.removeprefix("v3/") for m in waiting for p in m.get("changed_paths", ())}
        reason = scrub(str(group.get("reason") or ""), self.runner.secrets)
        for member in waiting:
            if member["status"] == status:
                continue
            own = {p.removeprefix("v3/") for p in member.get("changed_paths", ())}
            told = reason if not any(path in reason for path in others - own) else "see the merged build"
            member.update(status=status, reason="the merged build of %d releases this change was in ended %s after "
                          "deployment began (%s); %s" % (size, status, told[:300],
                          "an administrator reconciles the merged build once" if status == "uncertain"
                          else "nothing of it stays live"), finished_at=now)
            self._save(member)
        return []

    def _merge_close(self, members):
        """Per-member closeout in queue order: each commits only its own paths and releases its own claims."""
        for member in members:
            if self._closes_itself(member):
                self._rebuild_closeout(member)

    def _merge_sweep(self):
        """Settle members of merged builds that ended outside _run (broker restart, reconciliation)."""
        closing = []
        for group in list(self.jobs.values()):
            if group.get("merge_members") and not group.get("merge_settled") and group["status"] not in ("queued", "running"):
                # Never stops the queue: a group that cannot settle now is logged and tried again next time.
                try:
                    closing += self._merge_settle(group)
                    if not self._merge_waiting(group):
                        group["merge_settled"] = True
                        self._save(group)
                except Exception as error:  # noqa: BLE001 - retried at the next start decision
                    broker_log("merged build " + group["job_id"][:8] + " member settle deferred: " + type(error).__name__)
        if closing:
            threading.Thread(target=self._merge_close, args=(closing,), name="merge-close", daemon=True).start()

    def _mirror_batch(self, job):
        if job.get("merge_members"):
            return  # members of a merged build get their own outcomes (_merge_failed, _merge_settle), never the log
        for member_id in job.get("batch_members", []):
            member = self.jobs[member_id]
            for key in ("status", "phase", "reason", "started_at", "finished_at",
                        "images", "rollback", "rust_tests", "log", "phase_history",
                        "effects_started"):
                if key in job:
                    member[key] = job[key]
            member["synchronization"] = job.get("synchronization")
            self._save(member)

    def _incoming_lease(self, trusted):
        deadline, fingerprint = trusted.get("lease_until"), trusted.get("access_fingerprint")
        # App callers renew every few seconds with a 180 s lease, which outlives a short app restart; still bounded.
        max_lease = 4 * 3600 if trusted.get("local_caller") is True else 200
        now = getattr(_ARRIVAL, "at", None) or time.time()
        if isinstance(deadline, bool) or not isinstance(deadline, (int, float)) or not now < deadline <= now + max_lease:
            raise ValueError("current bounded host authorization lease required")
        if not isinstance(fingerprint, str) or not re.fullmatch(r"[0-9a-f]{64}", fingerprint):
            raise ValueError("host access fingerprint required")
        return deadline, fingerprint

    def _tree_inputs_digest(self, root):
        """Task tree input digest; reuse the last one while every file's path, inode, mtime, size and mode match."""
        stamp = hashlib.sha256()
        for directory, dirs, files in os.walk(root):
            dirs.sort()
            for name in sorted(files):
                path = os.path.join(directory, name)
                info = os.lstat(path)
                stamp.update(f"{os.path.relpath(path, root)}\0{info.st_ino}\0{info.st_mtime_ns}\0{info.st_size}\0{info.st_mode}\n".encode())
        cache = self.__dict__.setdefault("_tree_digests", {})
        cached = cache.get(str(root))
        if cached and cached[0] == stamp.hexdigest():
            return cached[1]
        digest = context_digest(release.snapshot(root, TASK_CONTEXT, context_digest))[0]
        cache[str(root)] = (stamp.hexdigest(), digest)
        return digest

    def sidekick_switch(self,trusted,args):
        """Live on/off for the broker sidekick (status needs no rights). Outside the broker lock: status probes the
        sidekick over SSH and on/off also sync its program, each bounded to seconds."""
        if set(args)-{"action","reason","task"}or args.get("action")not in {"status","on","off","checks-on","checks-off","checks-task"}:
            raise ValueError("sidekick action is status, on, off, checks-on, checks-off or checks-task")
        if args["action"]=="checks-task"and not(isinstance(args.get("task"),str)and re.fullmatch(r"[A-Za-z0-9_.-]{1,80}",args["task"])):
            raise ValueError("checks-task needs task: the task id whose checks may use the sidekick")
        executor=self.runner.executor;settings=executor.sidekick_settings()or{}
        if args["action"]!="status":
            if not(trusted.get("local_caller")or self.administrator(trusted)):raise PermissionError("Operator or administrator sidekick switch required")
            reason=str(args.get("reason")or"")[:200];on=args["action"]in("on","checks-on")
            def change(value):
                # checks-on/off: whether checks may use the sidekick (design-sidekick-checks.md); releases are unaffected.
                if args["action"]=="checks-task":
                    value.update(checks_tasks=sorted(set(value.get("checks_tasks")or[])|{args["task"]}),checks_changed_at=time.time());return
                if args["action"].startswith("checks-"):
                    value.update(checks=on,checks_changed_by=trusted.get("user_id","operator"),checks_changed_at=time.time())
                    if not on:value["checks_tasks"]=[]
                    return
                value.update(enabled=on,changed_by=trusted.get("user_id","operator"),changed_at=time.time(),reason=reason or("switched on"if on else"switched off"))
                if on:value.update(failures=0,paused_until=0)
            executor.sidekick_update_state(change)
        state=executor.sidekick_state();live=None
        if settings.get("enabled")is True and all(isinstance(settings.get(k),str)for k in ("host","user","key","known_hosts")):
            try:
                record={};status=executor.sidekick_sync(settings,record)if args["action"]=="on"else executor.sidekick_status(settings,record,timeout=20)
                live={"reachable":True,"accepting":status.get("accepting"),"busy":status.get("busy"),"version":status.get("version"),
                    "program_current":status.get("code_sha256")==(hashlib.sha256(executor.sidekick_program()).hexdigest()if executor.sidekick_program()else None),
                    "free_gb":round((status.get("free_bytes")or 0)/2**30),**record}
            except Exception as error:live={"reachable":False,"error":str(error)[:200]}
        return {"configured":settings.get("enabled")is True,"host":settings.get("host"),"enabled":state.get("enabled")is not False,"checks":state.get("checks")is True,"checks_tasks":state.get("checks_tasks")or[],
            "paused_until":state.get("paused_until",0)if state.get("paused_until",0)>time.time()else 0,"failures":state.get("failures",0),
            "reason":state.get("reason",""),"last_error":state.get("last_error",""),"changed_by":state.get("changed_by"),"changed_at":state.get("changed_at"),"sidekick":live}

    @staticmethod
    def administrator(trusted):
        """The local operator, or a caller whose runtime vouches for a live Administrator role."""
        return trusted.get("local_caller") is True or trusted.get("administrator") is True

    def _job_lookup(self, job_id):
        """The job a full ID or a unique leading part of one (at least 8 characters) names."""
        job = self.jobs.get(job_id) if isinstance(job_id, str) else None
        if job is None and isinstance(job_id, str) and re.fullmatch(r"[0-9a-f-]{8,36}", job_id):
            found = [j for key, j in self.jobs.items() if key.startswith(job_id)]
            if len(found) > 1:
                raise ValueError("job ID " + job_id + " matches " + str(len(found)) + " jobs; send more of it")
            job = found[0] if found else None
        if job is None:
            raise ValueError("unknown job ID " + str(job_id)[:40] + "; send the full job_id from status or the release reply")
        return job

    def _owned(self, job, trusted, workspace):
        return job.get("user_id") == trusted.get("user_id") or self.administrator(trusted)

    def _session_owned(self, job, trusted, workspace):
        """Only the session that created an entry may renew or revoke it.

        Every chat of one Administrator user renews its own broker work every few
        seconds, so the user-wide ownership above would let one chat's renewal
        revoke another chat's in-flight job. Administrators still stop another
        session's job explicitly through v3_build_cancel.
        """
        return job.get("workspace") == workspace and self._owned(job, trusted, workspace)

    def _reconcile(self, job):
        try:
            images = job.get("images", {})
            if set(images) != {"api", "loop"}:
                return False
            if job.get("isolated"):
                candidate = (self.state / job["job_id"] / "candidate.tar").read_bytes()
                if context_digest(candidate)[0] != job["inputs_sha256"]:
                    return False
                if not self.runner.checkout_matches(candidate, job.get("changed_paths", ())):
                    return False
            if "asset_previous" in job:
                if self.runner.current_asset_id() != job["job_id"]:
                    return False
                self.runner.verify_ui(job.get("changed_paths", ()))
            for role, name in zip(("api", "loop"), TARGETS):
                if not self.runner.healthy(name, images[role]):
                    return False
            if job["operation"] in ("ui_deploy","plugin_deploy","host_service_deploy") and job.get("hot_assets"):
                return True
            rollback = job.get("rollback", {})
            if set(rollback) != {"api", "loop"}:
                return False
            archive = self.state / job["job_id"] / "rollback-images.tar"
            if not archive.is_file() or not archive.stat().st_size:
                return False
            for role, name in zip(("api", "loop"), TARGETS):
                if self.runner.inspect(rollback[role])["State"]["Status"] != "exited":
                    return False
            return True
        except Exception:
            return False

    def _promote_live_abilities(self, job, blob, base=None):
        # The app overlays the checkout's ability files on the published release and reports
        # loading the release only while they match it, so changed ability files reach the
        # checkout before the adoption check. Checked promotion; the full one follows.
        abilities=[p for p in job.get("changed_paths",()) if p.startswith(ABILITY_ROOTS)]
        if abilities:
            self.runner.promote_checkout(self._current_release_blob(),blob,abilities,base)

    def _reconcile_plugin_publication(self, job, trusted, workspace):
        # Operator continuation after an uncertain adoption check. Never activate
        # assets or execute/build a package again; verify the already selected release.
        if (job.get("operation")!="plugin_deploy" or job.get("status")!="uncertain"
                or job.get("phase")!="checking_ui" or not job.get("hot_assets")
                or not job.get("effects_started")):
            raise ValueError("Only an interrupted plugin adoption check can continue")
        deadline,fingerprint=self._incoming_lease(trusted)
        if (not trusted.get("local_caller") or not self._owned(job,trusted,workspace)
                or job.get("revoked") or job.get("batch_members")
                or job.get("access_fingerprint")!=fingerprint):
            raise PermissionError("Fresh matching operator authority required for reconciliation")
        if self.runner.current_asset_id()!=job["job_id"]:
            raise ValueError("Active publication changed; reconciliation refused")
        candidate=(self.state/job["job_id"]/"candidate.tar").read_bytes()
        if context_digest(candidate)[0]!=job["inputs_sha256"]:
            raise ValueError("Candidate changed; reconciliation refused")
        for role,name in zip(("api","loop"),TARGETS):
            if not self.runner.healthy(name,job["images"][role]):
                raise ValueError("Retained consumer changed or unhealthy")
            identity=job.get("consumer_before",{}).get(role,{}).get("id")
            if identity is not None and self.runner.inspect(name)["Id"]!=identity:
                raise ValueError("Retained consumer identity changed")
        self.runner.verify_ui(job.get("changed_paths",()))
        self._promote_live_abilities(job,candidate)
        job["consumer_adoption"]=self.runner.verify_plugin_adoption(job["job_id"])
        job["engine_execution_modes"]=self.runner.engine_execution_modes(job["job_id"])
        # This explicit operator request authorizes only the remaining checked
        # source promotion. Ordinary expired leases still cannot be renewed.
        job["lease_until"]=min(deadline,time.time()+180)
        job["operator_reconciliation_authorized_at"]=time.time()
        self._save(job)
        self._phase(job,"promoting_checkout")
        self.runner.promote_checkout(self._current_release_blob(),candidate,job.get("changed_paths",()))
        job.update(status="completed",phase="finished",finished_at=time.time(),
            operator_reconciled_at=time.time(),
            reason="Existing plugin publication verified and source promoted; no effects replayed",
            synchronization=self._sync_report(candidate,candidate,()))
        self._save(job)
        # A reconciled release closes like any other: commit its paths, then free its claims.
        if self._closes_itself(job):
            self._rebuild_closeout(job)
        self._start_next()
        return {"job_id":job["job_id"],"status":"completed","effects_replayed":False}

    def rebuild_checkout(self, args, trusted, workspace):
        """Release the live checkout as it is through the ordinary isolated task path.

        Every task starts from the deployed release; this one's tree takes the
        checkout's bytes, so its changes are exactly the checkout's drift. Lane,
        claims, tests, health and receipts are the normal finish: dev lets the release
        plan pick the lane (ability-only drift publishes packages), stable forces a
        full build linking ability crates and needs the root STABLE_FEATURE. A
        completed rebuild commits its released paths and releases its claims."""
        # An administrator session may ship the checkout it is editing: _rebuild_checkout_session
        # checks its policy switch and makes it quote the live drift digest first.
        admin = self.administrator(trusted) and (workspace == ADMIN_WORKSPACE or args.get("session") is True)
        local = trusted.get("local_caller") is True and trusted["user_id"] in scheduler_module.LOCAL_OPERATORS and workspace == LOCAL_WORKSPACE
        if not (admin or local):
            raise PermissionError("Administrator rebuild required")
        if (set(args) - {"session"} != {"mode", "request_id"} or args["mode"] not in ("dev", "stable")
                or not isinstance(args["request_id"], str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,64}", args["request_id"])):
            raise ValueError("rebuild requires mode dev or stable and a stable request_id")
        # The caller's short lease is checked once, here (a session's consent is the drift digest
        # it quoted). Snapshotting the checkout and writing the task tree can outlast it, so the
        # inner begin and finish run on a lease the broker renews for them; finish then gives the
        # job its own long lease.
        if args.get("session") is not True:
            self._incoming_lease(trusted)
        task_id = "rebuild-" + hashlib.sha256(args["request_id"].encode()).hexdigest()[:24]
        key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
        def call(arguments):
            inner = dict(trusted, lease_until=time.time() + 30) if admin else trusted
            return self.handle({"id": str(uuid.uuid4()), "name": "v3_build_work", "arguments": arguments,
                                "workspace": workspace, "trusted": inner})
        existing = self.work.get(key)
        if existing and (existing.get("job_id") or existing.get("status") != "open"):
            # A retried request returns the same task and job; it never queues a second build.
            return {"task_id": task_id, "mode": existing.get("release_mode"), "status": existing["status"],
                    "job_id": existing.get("job_id")}
        # An open task without a job is a press that stopped before finish: resume it.
        if any(job.get("rebuild") and job["status"] in ("queued", "running") for job in self.jobs.values()):
            raise ValueError("A checkout rebuild is already queued or running")
        checkout, live = self.runner.snapshot(), self._current_release_blob()
        _, drift = release.candidate(live, checkout, live, context_digest, allow_empty=True, skip_live=True)
        if args["mode"] == "dev" and not drift:
            if existing:
                call({"action": "abandon", "task_id": task_id})
            return {"task_id": task_id, "mode": "dev", "status": "no_changes", "changed_paths": []}
        released = release.entries(live, context_digest)
        patterns = release.live_patterns(released)
        def checkout_files(blob):
            # Live files keep their released bytes; their checkout edits are committed in place.
            files = {name: value for name, value in release.entries(blob, context_digest).items()
                     if not release.inspection_path(name) and not release.is_live(name, patterns)}
            files.update({name: value for name, value in released.items() if release.is_live(name, patterns)})
            return files
        files = checkout_files(checkout)
        if args["mode"] == "stable":
            try:
                manifest = tomllib.loads(files["v3/Cargo.toml"][1].decode())
            except (KeyError, UnicodeError, tomllib.TOMLDecodeError):
                manifest = {}
            if STABLE_FEATURE not in manifest.get("features", {}):
                raise ValueError("Stable release requires the app to declare the webagent-v3 '" + STABLE_FEATURE + "' Cargo feature")
            # The stable live compile selects --profile stable (thin LTO, opt-level 3); refuse before claiming.
            if manifest.get("profile", {}).get("stable", {}).get("inherits") != "release":
                raise ValueError("Stable release requires the app to declare [profile.stable] inheriting release")
        if existing:
            tree = Path(existing["workspace_path"]).parent
        else:
            begun = call({"action": "begin", "task_id": task_id, "mode": "isolated",
                          "summary": "Rebuild current checkout (" + args["mode"] + ") requested by " + ("an administrator" if admin else "the local operator")})
            tree = Path(begun["workspace_path"]).parent
        if tree.parent != self.work_dir / "trees" or tree.is_symlink():
            raise ValueError("Rebuild task tree outside the broker work directory")
        # Mark the task as a rebuild before writing: a press that stops partway resumes as one,
        # so its own partial writes are not taken for a waiting draft's edits.
        item = self.work[key]
        item.update(release_mode=args["mode"], rebuild={"request_id": args["request_id"], "mode": args["mode"],
                                                         "requested_by": "administrator" if admin else "local-operator"})
        self._save_work()
        for name in release.entries(release.snapshot(tree, TASK_CONTEXT, context_digest), context_digest):
            if name not in files and not release.inspection_path(name):
                (tree / name).unlink()
        for name, (mode, body) in files.items():
            path = tree / name
            if any(part in ("..", "") for part in name.split("/")) or path.is_symlink():
                raise ValueError("Rebuild path invalid")
            path.parent.mkdir(parents=True, exist_ok=True)
            # A read-only checkout file was copied with its mode; a resumed press must be able to rewrite it.
            if path.exists():
                path.chmod(path.stat().st_mode | 0o200)
            path.write_bytes(body)
            path.chmod(mode)
        expected = context_digest(release.snapshot(tree, TASK_CONTEXT, context_digest))[0]
        finished = call({"action": "finish", "task_id": task_id, "expected_inputs_sha256": expected})
        report = finished.get("synchronization") or {}
        if finished.get("status") == "needs_decision" and report.get("digest"):
            # The checkout drift is exactly what this task releases. Proceed only while the
            # checkout still equals the tree just built and nothing conflicts at promotion.
            fresh = checkout_files(self.runner.snapshot())
            if fresh == files and not report.get("promotion_conflicts"):
                finished = call({"action": "finish", "task_id": task_id, "expected_inputs_sha256": expected,
                                 "sync_decision": "proceed", "expected_sync_digest": report["digest"]})
        return {**finished, "mode": args["mode"], "changed_paths": sorted(drift)}

    def _touch_job_task(self, job, trusted, workspace):
        """Following a job is liveness for its task, as naming the task is; an in-app finish
        waits on the job alone and must not let the task's claims lapse during a long build."""
        if isinstance(job.get("task_id"), str):
            with self.lock:
                self.scheduler.touch_task({"task_id": job["task_id"]}, trusted, workspace)

    def _draft_notice(self, item, text, passive=False):
        """Post one broker notice to a task's chat, skipping text it already received. A passive
        notice is informational: it stays on the board for reads but never wakes the chat."""
        try:
            # A note the chats already resolved (archived) is not posted again with the same text.
            for archived in (False, True):
                history = self.scheduler.board.notes(item["task_id"], 200, archived=archived)
                if history and any(n.get("text") == text for n in history.get("notes", [])):
                    return
            request = {"action": "post", "author": "broker", "verified": True, "to_task": item["task_id"], "text": text[:1000]}
            if passive:
                request["passive"] = True
            self.scheduler.board.call(request)
        except Exception:  # noqa: BLE001 - notice only; the release stands
            pass

    # Read the checkout so live files merge against the bytes the app actually holds.
    def _checkout_live(self):
        try:
            return self.runner.snapshot()
        except Exception as error:
            broker_log("checkout snapshot for live-file merge failed: " + type(error).__name__)
            return None

    # Re-merge every open draft that changed a released file onto the new release, and notify on conflicts and overlaps.
    def _remerge_open_drafts(self, job, item, live):
        released = {p for p in job.get("changed_paths", []) if p.startswith("v3/") and not p.startswith("v3/data/")}
        drafts = {}
        checkout = self._checkout_live()
        for other in list(self.work.values()):
            if other is item or other.get("status") != "open" or other.get("mode") != "isolated" or not other.get("workspace_path"):
                continue
            tree = Path(other["workspace_path"]).parent
            try:
                base = (tree / "baseline.tar").read_bytes()
                draft = release.snapshot(tree, TASK_CONTEXT, context_digest)
                base_files, draft_files = release.entries(base, context_digest), release.entries(draft, context_digest)
                changed = {p for p in set(base_files) | set(draft_files) if p.startswith("v3/") and not p.startswith("v3/data/")
                           and not release.inspection_path(p) and base_files.get(p) != draft_files.get(p)}
                drafts[other["task_id"]] = changed
                if not changed & released:
                    continue
                try:
                    merged, _ = release.candidate(base, draft, live, context_digest, allow_empty=True, checkout=checkout)
                except release.SourceConflict as conflict:
                    lines = "; ".join(r["path"] + " lines " + ", ".join(r.get("base_lines") or ["?"]) for r in conflict.conflicts[:10])
                    self._draft_notice(other, "Automatic: the release of task " + item["task_id"] + " changed the same lines as your draft: "
                                       + lines + ". Your draft is unchanged; edit those lines so they hold the released version plus your change.")
                    continue
                active = self.jobs.get(other.get("job_id") or "", {}).get("status") in {"queued", "running"}
                if active:
                    # A sealed release is not rewritten; it merges again at its own turn.
                    continue
                self._swap_draft_base(tree, merged, live, checkout)
                other["base_inputs_sha256"] = context_digest(live)[0]
                drafts[other["task_id"]] = changed
                self._carry_checks(other, item, released, changed, draft)
            except Exception as error:
                broker_log("draft re-merge failed: " + type(error).__name__)
        self._save_work()
        # Two open drafts that change the same file each hear about the other once.
        for name, paths in drafts.items():
            for peer, peer_paths in drafts.items():
                shared = sorted(p.removeprefix("v3/") for p in paths & peer_paths)
                if peer != name and shared:
                    target = next(w for w in self.work.values() if w.get("task_id") == name)
                    self._draft_notice(target, "Automatic: open task " + peer + " also changes " + ", ".join(shared[:6])
                                       + ". Both drafts merge at release when their lines differ; coordinate on the board if you change the same lines.",
                                       passive=True)

    # Replace a draft tree with its merged files and make the live release its new base.
    def _swap_draft_base(self, tree, merged, live, checkout=None):
        temporary, previous = tree.parent / (tree.name + ".remerge"), tree.parent / (tree.name + ".premerge")
        for folder in (temporary, previous):
            if folder.exists():
                shutil.rmtree(folder)
        release.extract(temporary, self.scheduler_preserve_inspection(merged, tree), context_digest)
        base = release.rebased_base(live, checkout, context_digest)
        (temporary / "baseline.tar").write_bytes(self.scheduler_preserve_inspection(base, tree))
        tree.rename(previous)
        temporary.rename(tree)
        shutil.rmtree(previous)

    # Rebase an open draft onto current source (take_over, reopen); a misfit names its files and leaves the draft unchanged.
    # keep_draft/take_live/revert (the rebase action) settle named files first: keep_draft takes the draft's file as already
    # holding the live text plus its change, take_live restarts the file from live source, revert drops the draft's change.
    def rebase_draft(self, item, keep_draft=(), take_live=(), revert=()):
        tree = Path(item["workspace_path"]).parent
        named = lambda paths: {"v3/" + p.removeprefix("v3/").lstrip("/") for p in paths}
        keep_draft, take_live, revert = named(keep_draft), named(take_live), named(revert)
        try:
            live = self._current_release_blob()
            base = (tree / "baseline.tar").read_bytes()
            plain = lambda blob: {k: v for k, v in release.entries(blob, context_digest).items() if not release.inspection_path(k)}
            checkout = self._checkout_live()
            if keep_draft or take_live or revert:
                olds, drafts, lives = (release.entries(blob, context_digest) for blob in
                                       (base, release.snapshot(tree, TASK_CONTEXT, context_digest), live))
                unknown = sorted(p.removeprefix("v3/") for p in keep_draft | take_live | revert
                                 if p not in olds and p not in drafts and p not in lives)
                if unknown:
                    return {"status": "refused", "message": "Not a source file of this task or live source: " + ", ".join(unknown[:10])}
                for path in revert:
                    if path in olds:
                        drafts[path] = olds[path]
                    else:
                        drafts.pop(path, None)
                for path in take_live:
                    if path in lives:
                        drafts[path] = lives[path]
                    else:
                        drafts.pop(path, None)
                for path in keep_draft:
                    if path in lives:
                        olds[path] = lives[path]
                    else:
                        olds.pop(path, None)
                base, draft = release.archive(olds, context_digest), release.archive(drafts, context_digest)
                merged, _ = release.candidate(base, draft, live, context_digest, allow_empty=True, checkout=checkout,
                                              keep_deletes=True)
                return self._rebased(item, tree, merged, live, checkout, [])
            # The base holds the checkout's bytes for live files (rebased_base), so compare it with
            # what a rebase would write; comparing with the release snapshot alone rebased every
            # take_over and reopen when a live config file differed, moving the inputs digest.
            if plain(base) in (plain(live), plain(release.rebased_base(live, checkout, context_digest))):
                return {"status": "current"}
            draft = release.snapshot(tree, TASK_CONTEXT, context_digest)
            # A delete of a file live source changed since base cannot be line-merged; reopen keeps the
            # delete and names the files, so the caller can restore one whose live edit should stay.
            olds, drafts, lives = (plain(blob) for blob in (base, draft, live))
            dropped = sorted(name.removeprefix("v3/") for name in olds
                             if name not in drafts and name in lives and lives[name] != olds[name])
            merged, _ = release.candidate(base, draft, live, context_digest, allow_empty=True, checkout=checkout,
                                          keep_deletes=True)
        except release.SourceConflict as conflict:
            files = sorted({row["path"].removeprefix("v3/") for row in conflict.conflicts})
            return {"status": "conflict", "files": files[:20],
                    "message": "Draft left on its old base: current source changed the same lines in " + ", ".join(files[:10])
                               + ". Run the rebase action naming each file in keep_draft (the draft file already holds the "
                               "current version plus your change), take_live (restart it from current source, then redo your "
                               "edit) or revert (drop your change to it)."}
        except Exception as error:  # noqa: BLE001 - reported; the draft stays as it was
            return {"status": "unknown", "message": (type(error).__name__ + ": " + str(error))[:300]}
        return self._rebased(item, tree, merged, live, checkout, dropped)

    def _rebased(self, item, tree, merged, live, checkout, dropped):
        self._swap_draft_base(tree, merged, live, checkout)
        onto = context_digest(live)[0]
        item["base_inputs_sha256"] = onto
        item.pop("checks_carried", None)
        item["rebased"] = {"rebased": True, "rebased_onto": onto,
                           "check_evidence": "stale: earlier check results ran on a different base; check again"}
        self._save_work()
        reply = {"status": "rebased", "rebased_onto": onto, "check_evidence": "stale"}
        if dropped:
            reply["deleted_changed"] = dropped[:20]
            reply["message"] = ("The draft still deletes " + ", ".join(dropped[:10]) + ", which current source changed after the "
                                "draft began; the delete is kept. Restore a file in the draft if its new content should stay.")
        return reply

    def _carry_checks(self, other, item, released, changed, draft):
        """Scoped re-check after a clean re-merge: keep the draft's earlier check when the landed and draft crates are independent."""
        old = context_digest(draft)[0]
        new = context_digest(release.snapshot(Path(other["workspace_path"]).parent, TASK_CONTEXT, context_digest))[0]
        try:
            affected = scheduler_module.ownership.remerge_affected(
                scheduler_module.ownership.Components(other["workspace_path"]), released, changed)
        except Exception:
            affected = ["(crate graph unavailable)"]
        carried = other.get("checks_carried") or {}
        crates = [c for c in affected if c != "ui"]
        # Keep the check kinds the landed paths cannot reach: Rust checks when only UI files moved, ui_test when only crates did.
        kinds = (None if not affected else ["check", "test", "crate", "fmt", "clippy"] if not crates
                 else ["ui_test"] if "ui" not in affected else [])
        if kinds is None or kinds:
            same = carried.get("inputs_sha256") == old
            origin = carried.get("from_inputs_sha256") if same else old
            if same and carried.get("kinds") is not None:
                kinds = [k for k in (kinds or carried["kinds"]) if k in carried["kinds"]]
            other["checks_carried"] = {"inputs_sha256": new, "from_inputs_sha256": origin, "previous_inputs_sha256": old,
                                       "release_task": item["task_id"],
                                       **({"kinds": kinds} if kinds is not None else {})}
            if not crates and "ui" in affected:
                self._draft_notice(other, "Automatic: the release of task " + item["task_id"] + " changed UI files. Your earlier "
                                   "Rust checks still count for finish --if-checked; run check=ui_test on the merged draft before finish.")
            if kinds is None or "ui_test" in kinds:
                if not crates:
                    return
        else:
            other.pop("checks_carried", None)
        if not crates:
            return
        names = ", ".join("workspace root" if c == "." else c for c in crates[:6])
        self._draft_notice(other, "Automatic: the release of task " + item["task_id"] + " changed crates your draft shares or depends on ("
                           + names + "). Your earlier checks no longer count for finish --if-checked; run check=crate or check=check on the merged draft before finish.")

    def _closes_itself(self, job):
        """A rebuild or a finished release is committed and closed by the broker on success, for every caller."""
        return job.get("status") == "completed" and (bool(job.get("rebuild")) or
            job.get("operation") in {"build_deploy", "ui_deploy", "plugin_deploy", "host_service_deploy"})

    def _rebuild_closeout(self, job):
        """Commit a completed release's released checkout paths, then release its claims with that commit."""
        try:
            item = next(i for i in self.work.values() if i.get("job_id") == job["job_id"])
            paths = sorted(p.removeprefix("v3/") for p in job.get("changed_paths", []) if p.startswith("v3/"))
            if job.get("rebuild"):
                message = ("Rebuild current checkout (" + job.get("release_mode", "dev") + ") requested by "
                           + job["rebuild"].get("requested_by", "an administrator") + " (broker job " + job["job_id"] + ")")
            else:
                # Chat provenance tags belong on the Broker card, not in the commit subject.
                summary = re.sub(r"\s*\[origin=[^\]]*\]", "", item.get("summary") or "").strip()
                message = (summary or item["task_id"]) + " (broker job " + job["job_id"] + ")"
            # The summary is written before the work and cannot be corrected later, so the
            # body records what the release actually changed.
            listed = paths[:50] + ([f"... and {len(paths) - 50} more"] if len(paths) > 50 else [])
            message += f"\n\nReleased files ({len(paths)}):\n" + "\n".join("- " + p for p in listed)
            # Nothing is committed for a release that is unhealthy or whose checkout no longer holds its bytes.
            if not self.runner.release_healthy():
                raise ValueError("Deployment not healthy; release left uncommitted")
            candidate = self.state / job["job_id"] / "candidate.tar"
            if not candidate.exists():
                raise ValueError("Release files were pruned, so the closeout cannot verify them; an administrator abandon"
                                 " with a reason naming the commit that holds them frees the claims")
            files = self.scheduler_entries(candidate.read_bytes())
            # Every real runner has the checkout; only checkout-free test runners lack it.
            for archive in job.get("changed_paths", []) if getattr(self.runner, "source", None) else ():
                if not archive.startswith("v3/"):
                    continue
                path = Path(self.runner.source) / archive.removeprefix("v3/")
                expected = files.get(archive)
                actual = None if path.is_symlink() or not path.exists() else path.read_bytes()
                if actual != (None if expected is None else expected[1]):
                    raise ValueError("Checkout differs from the released files; release left uncommitted")
            commit = self.runner.commit_release(paths, message)
            # The broker renews the owner's own identity briefly to close its task; no new authority.
            local = job["user_id"] in scheduler_module.LOCAL_OPERATORS
            trusted = {"user_id": job["user_id"], "session_id": job["workspace"], "lease_until": time.time() + (600 if local else 30),
                       "access_fingerprint": job["access_fingerprint"], **({"local_caller": True} if local else {})}
            # Each closeout run sends new request ids: the scheduler replays a stored refusal for a reused id
            # instead of checking again.
            run = job["closeout_runs"] = job.get("closeout_runs", 0) + 1
            # A live heartbeat can move the revision between the read and the release; reread and retry.
            for attempt in range(5):
                row = next(r for r in self.scheduler.store.list() if r["id"] == item["key"])
                try:
                    result = self.handle({"id": str(uuid.uuid4()), "name": "build_work", "workspace": job["workspace"], "trusted": trusted,
                                          "arguments": {"action": "release_claims", "task_id": item["task_id"], "scopes": row["scopes"],
                                                        "reason": "Release " + job["job_id"][:8] + " committed as " + commit[:7],
                                                        "request_id": "rebuild-close-" + job["job_id"] + "-r" + str(run) + ("-" + str(attempt) if attempt else ""),
                                                        "expected_revision": row["revision"], "expected_epoch": row["epoch"], "commit": commit}})
                except ValueError as error:
                    if "Stale ownership revision" not in str(error) or attempt == 4:
                        raise
                    continue
                if result.get("state") == "complete":
                    break
            job["rebuild_closeout"] = {"status": "complete" if result.get("state") == "complete" else "partial",
                                       "commit": commit, "claims": result.get("state")}
            # The task keeps its release commit for status, and the release joins its owner history.
            item["release_commit"] = commit
            record_owner(item, "release", {"user_id": item.get("user_id"), "session_name": task_session(item)},
                         (item.get("provenance") or {}).get("session_id"),
                         reason="Release " + job["job_id"][:8] + " committed as " + commit[:7])
            self._remerge_open_drafts(job, item, candidate.read_bytes())
        except Exception as error:
            job["rebuild_closeout"] = {"status": "failed", "reason": scrub(str(error), self.runner.secrets)[:300]}
        with self.lock:
            self._save(job)

    def _reconcile_build_ui_check(self, job, trusted, workspace):
        # Operator continuation after an uncertain UI check of a build release.
        # Never rebuild, recreate or restart: verify the running release, then
        # perform only the remaining checked source promotion.
        if (job.get("status")!="uncertain" or not job.get("isolated") or not job.get("effects_started")
                or job.get("batch_members") or "asset_previous" not in job):
            raise ValueError("Only an interrupted isolated build UI check can continue")
        # trusted is None only from build_work reconcile adopt, which already authorized the owning administrator session.
        if trusted is None:
            deadline=time.time()+180
            if job.get("revoked"):raise PermissionError("Release authority revoked; reconciliation refused")
        else:
            deadline,fingerprint=self._incoming_lease(trusted)
            if (not trusted.get("local_caller") or not self._owned(job,trusted,workspace)
                    or job.get("revoked") or job.get("access_fingerprint")!=fingerprint):
                raise PermissionError("Fresh matching operator authority required for reconciliation")
        if self.runner.current_asset_id()!=job["job_id"]:
            raise ValueError("Active publication changed; reconciliation refused")
        candidate=(self.state/job["job_id"]/"candidate.tar").read_bytes()
        if context_digest(candidate)[0]!=job["inputs_sha256"]:
            raise ValueError("Candidate changed; reconciliation refused")
        archive=self.state/job["job_id"]/"rollback-images.tar"
        if set(job.get("rollback",{}))!={"api","loop"}or not archive.is_file()or not archive.stat().st_size:
            raise ValueError("Rollback material missing; reconciliation refused")
        for role,name in zip(("api","loop"),TARGETS):
            if not self.runner.healthy(name,job["images"][role]):
                raise ValueError("Released "+role+" changed or unhealthy")
            if self.runner.inspect(job["rollback"][role])["State"]["Status"]!="exited":
                raise ValueError("Rollback container not retained stopped")
        self.runner.verify_ui(job.get("changed_paths",()))
        if hasattr(self.runner,"engine_execution_modes"):
            job["engine_execution_modes"]=self.runner.engine_execution_modes(job["job_id"])
        job["lease_until"]=min(deadline,time.time()+180)
        job["operator_reconciliation_authorized_at"]=time.time()
        self._save(job)
        self._phase(job,"promoting_checkout")
        self.runner.promote_checkout(self._current_release_blob(),candidate,job.get("changed_paths",()))
        after=context_digest(release.snapshot(Path(job["release_root"]),CONTEXT,context_digest))[0]
        if after!=job["inputs_sha256"]:
            raise ValueError("Frozen release root changed; reconciliation incomplete")
        job.update(status="completed",phase="finished",finished_at=time.time(),operator_reconciled_at=time.time(),
            reason="Running build release verified and source promoted; no effects replayed",
            synchronization=self._sync_report(candidate,candidate,()))
        job.setdefault("phase_history",[]).append({"phase":"finished","at":job["finished_at"]})
        self._save(job)
        # A reconciled release closes like any other: commit its paths, then free its claims.
        if self._closes_itself(job):
            self._rebuild_closeout(job)
        self._start_next()
        return {"job_id":job["job_id"],"status":"completed","effects_replayed":False}

    def _reconcile_build_promotion(self, job, trusted=None, strict=False):
        # Continuation after an uncertain checkout promotion of a healthy isolated build (an
        # operator, or the releasing session through build_work reconcile). Never rebuild,
        # recreate or restart: retry only the checked promotion from the release the job was
        # admitted against (an adopted job is itself the "current" release, so that cannot be
        # the baseline). promote_checkout validates every path before writing, so a conflict
        # changes nothing and keeps the previous adopt outcome. A revoked job only lost its
        # session's lease (often to its own API replacement); the local operator's fresh
        # lease may still adopt it, but a session cannot.
        if trusted is None and job.get("revoked"):
            raise ValueError("revoked release needs the local operator to reconcile")
        if job.get("batch_members") or not self._runtime_release_matches(job):
            raise ValueError("uncertain release does not match healthy runtime")
        folder=self.state/job["job_id"]
        candidate=(folder/"candidate.tar").read_bytes()
        admitted=(folder/"admitted_base.tar").read_bytes()
        # The local operator holds an incoming lease; a session is authorized by its policy gate.
        if trusted is not None:
            deadline,_=self._incoming_lease(trusted)
            job["lease_until"]=min(deadline,time.time()+180)
        # A release stopped at its health check never verified served UI bytes; do that first.
        if job.get("phase")!="promoting_checkout" and self.runner.ui_hot_swappable():
            self.runner.verify_ui(job.get("changed_paths",()))
        try:
            self.runner.promote_checkout(admitted,candidate,job.get("changed_paths",()))
        except ValueError as error:
            if strict:raise  # the automatic check keeps the hold rather than adopting with paths left to merge
            unpromoted=self._promote_clean_files(admitted,candidate,job.get("changed_paths",()))
            job["operator_adopted_at"]=time.time()
            job["unpromoted_paths"]=unpromoted
            job["reason"]=("healthy deployed images accepted as queue base; checkout promotion conflict remains: "
                           +scrub(str(error),self.runner.secrets)+"; merge these by hand: "+", ".join(unpromoted[:20]))
            self._save(job)
            self._start_next()
            return {"job_id":job["job_id"],"status":job["status"],"operator_adopted":True,
                    "checkout_promotion":"conflicted","unpromoted_paths":unpromoted,"reason":job["reason"],
                    "next":"Merge the named paths by hand, then free this task's claims with build_work action=abandon "
                           "task_id="+str(job.get("task_id"))+"; the serving release is already adopted."}
        after=context_digest(release.snapshot(Path(job["release_root"]),CONTEXT,context_digest))[0]
        if after!=job["inputs_sha256"]:
            raise ValueError("Frozen release root changed; reconciliation incomplete")
        job.update(status="completed",phase="finished",finished_at=time.time(),operator_reconciled_at=time.time(),
            reason="Running build release verified and source promoted; no effects replayed",
            synchronization=self._sync_report(candidate,candidate,()))
        job.setdefault("phase_history",[]).append({"phase":"finished","at":job["finished_at"]})
        self._save(job)
        # A reconciled release closes like any other: commit its paths, then free its claims.
        if self._closes_itself(job):
            self._rebuild_closeout(job)
        self._start_next()
        return {"job_id":job["job_id"],"status":"completed","effects_replayed":False,"checkout_promotion":"promoted"}

    # Whether another release is running; a running check never blocks reconciling a release.
    def _release_in_flight(self):
        return any((self.jobs.get(job_id) or {}).get("operation") in RELEASE_OPERATIONS
                   for job_id in (self.active, self.active_ui) if job_id)

    # The refusal for reconciling while a release runs: names the running job(s) and the next call.
    def _queue_busy_error(self):
        running = [job_id for job_id in (self.active, self.active_ui) if job_id]
        owners = []
        for job_id in running:
            job = self.jobs.get(job_id) or {}
            item = self.work.get(job.get("ownership_id")) or next(
                (task for task in self.work.values() if task.get("job_id") == job_id), {})
            owners.append("%s (task %s, session \"%s\")" % (
                job_id, item.get("task_id") or job.get("task_id") or "unknown",
                task_session(item) or "unknown"))
        return ValueError("release queue must be idle: release job %s is running; build_work action=wait with that job_id "
                          "returns at its end, then reconcile again"
                          % ", ".join(owners or running or ["unknown"]))

    def _mark_not_installed(self, job_id):
        """Close an uncertain release that never went live, so the queue resumes.

        A hot UI release qualifies when the active asset snapshot is not this release and every
        path it changed is still served exactly as the active snapshot holds it. A host-only broker
        release qualifies when its assets are not the active snapshot and the running broker
        started before the job was created, so no broker install took effect after it. Never
        replays or rolls back."""
        job = self.jobs.get(job_id) if isinstance(job_id, str) else None
        if self.active is not None or self.active_ui is not None:
            raise self._queue_busy_error()
        if not job:
            raise ValueError("Unknown broker job")
        host_only = job.get("operation") == "host_service_deploy"
        if (not job.get("isolated") or job["status"] != "uncertain"
                or (job["operation"] not in HOT_OPERATIONS and not host_only) or job.get("operator_adopted_at")):
            raise ValueError("only an uncertain hot UI or host-only broker release can be marked not installed")
        if self.runner.current_asset_id() == job["job_id"]:
            raise ValueError("release assets are active; adopt it instead")
        if host_only:
            started = getattr(self, "broker_started_at", None)
            if started is None or started >= float(job.get("created_at") or 0):
                raise ValueError("the running broker started after this release was created, so it may run this "
                                 "release's code; the local operator must reconcile it")
            reason = ("not installed: the running broker started before this host-only release, "
                      "and its assets are not the active snapshot")
        else:
            # Raises when any changed path is served differently from the active snapshot.
            self.runner.verify_ui(job.get("changed_paths", ()))
            reason = "operator confirmed not installed: active assets and served files are the previous release"
        job.update(status="failed", operator_not_installed_at=time.time(), reason=reason)
        self._save(job)
        self._start_next()
        return {"job_id": job["job_id"], "status": job["status"], "not_installed": True}

    def _rebuild_checkout_session(self, args, trusted, workspace):
        """Ship the live checkout's unpublished source as an ordinary isolated release.

        The caller quotes the drift digest a preflight reported, so the source it releases is
        the one it has read; the rebuild body then runs the normal lane, tests and promotion."""
        if CONFIG.get("scheduler", {}).get("session_reconcile", "own") == "off":
            raise PermissionError("Session release reconciliation is off")
        if not self.administrator(trusted):
            raise PermissionError("Administrator checkout rebuild required")
        request_id = args.get("request_id")
        if not isinstance(request_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,64}", request_id):
            raise ValueError("Stable request_id required")
        report = self._sync_report(self._current_release_blob(), self._current_release_blob(), (), base=None)
        if args.get("expected_sync_digest") != report["digest"]:
            raise ValueError("Quote the current checkout drift digest from a preflight")
        return self.rebuild_checkout({"mode": "dev", "request_id": request_id, "session": True}, trusted, workspace)

    def _session_reconcile(self, args, trusted, workspace):
        """An administrator session finishes reconciling its own uncertain release.

        Two bounded outcomes only, neither replaying or rolling back an effect: adopt verifies
        the release already serving and promotes its exact checked source, and mark_not_installed
        closes a hot UI release whose assets never went live. Backend restore, rollback and
        checkouts rebuilt elsewhere stay with the local operator."""
        policy = CONFIG.get("scheduler", {}).get("session_reconcile", "own")
        if policy not in ("own", "confirm"):
            raise PermissionError("Session release reconciliation is off")
        if not self.administrator(trusted):
            raise PermissionError("Administrator release reconciliation required: tell the user an administrator "
                                  "session or the local operator must reconcile it")
        # adopt is the default so a caller whose tool schema predates this action still unblocks a
        # queue; closing a release as never installed always names it explicitly.
        mode = args.get("reconcile") or "adopt"
        if mode not in ("adopt", "mark_not_installed"):
            raise ValueError("reconcile is adopt or mark_not_installed")
        job = self.jobs.get(args.get("job_id")) if isinstance(args.get("job_id"), str) else None
        if not job:
            raise ValueError("Unknown broker job" + self._hold_hint())
        if scheduler_module.merge_member(job) and job.get("status") == "uncertain":
            raise ValueError("This release ended uncertain inside merged build %s: reconcile that merged build once "
                             "(build_work action=reconcile job_id=%s); its members follow it" % ((job["merge"].get("group"),) * 2))
        if not self._owned(job, trusted, workspace):
            raise PermissionError("job is outside this caller namespace")
        # Another session's release only with this call's approved host lease; its task is told who and why.
        foreign = job.get("workspace") != workspace and trusted.get("local_caller") is not True
        if foreign:
            try:
                self._incoming_lease(trusted)
            except ValueError:
                raise PermissionError("release %s belongs to another session (%s): reconciling it needs your user's "
                                      "approval of this call. Ask them to approve it, then call again"
                                      % (job["job_id"], task_session(self.work.get(job.get("ownership_id")))
                                         or "task " + str(job.get("task_id")))) from None
        reason = (args.get("reason") or "").strip()
        if not 3 <= len(reason) <= 500:
            raise ValueError("reason is 3 to 500 characters")
        if self._release_in_flight():
            raise self._queue_busy_error()
        if job.get("status") != "uncertain" or not job.get("effects_started"):
            raise ValueError("only an uncertain release whose effects started can be reconciled"
                             + self._hold_hint())
        newer = [other["job_id"] for other in self.jobs.values()
                 if other.get("status") == "uncertain" and other.get("effects_started")
                 and other.get("finished_at", 0) > job.get("finished_at", 0)]
        if newer:
            raise ValueError("newer uncertain release requires review: reconcile job %s first, then this one"
                             % newer[0])
        if policy == "confirm":
            # An approved host action's bounded lease is this caller's consent.
            self._incoming_lease(trusted)
        job.update(session_reconcile={"mode": mode, "reason": reason, "user": trusted["user_id"],
                                      "workspace": workspace, "at": time.time()})
        self._save(job)
        if foreign:
            item = self.work.get(job.get("ownership_id")) or {}
            text = ("Release %s of this task held the queue as uncertain; session %s reconciled it (%s): %s"
                    % (job["job_id"], session_name(trusted) or workspace[:8], mode, reason))[:1000]
            try:
                self.scheduler.board.call({"action": "post", "author": "broker", "verified": True,
                                           "to_task": item.get("task_id") or job.get("task_id"), "text": text})
            except ValueError:
                pass  # Board away: the job's session_reconcile record still names the caller.
        result = (self._mark_not_installed(job["job_id"]) if mode == "mark_not_installed"
                  else self._adopt_verified_release(job))
        self._notify_hold_cleared(job, mode)
        return result

    def _notify_hold_cleared(self, job, mode):
        """Tell every task with queued work that the uncertain release holding the queue was reconciled."""
        text = ("Automatic: the queue hold by release %s (task %s) cleared (%s). Queued work here now runs; "
                "no action is needed unless status says otherwise." % (job["job_id"], job.get("task_id"), mode))
        waiting = {j.get("task_id") for j in self.jobs.values()
                   if j.get("status") == "queued" and j.get("task_id") and j.get("task_id") != job.get("task_id")}
        for item in list(self.work.values()):
            if item.get("task_id") in waiting:
                self._draft_notice(item, text)

    def _promote_clean_files(self, before, candidate, changed, base=None):
        """After a promotion conflict, copy the files that still match and return the ones left for a manual merge."""
        skipped = []
        try:
            self.runner.promote_checkout(before, candidate, changed, base, skipped=skipped)
        except ValueError:
            return sorted(changed)
        return skipped

    def _synchronize_checkout(self, live, candidate, changed, base=None):
        """Copy deployed files the checkout is missing back into it; return the drifted files left for a manual merge."""
        rows, offset = [], 0
        while offset is not None:
            page = self._sync_report(live, candidate, changed, offset, base)
            rows += page["files"]
            offset = page["next_offset"]
        missing = ["v3/" + row["path"] for row in rows if row["kind"] == "missing"]
        skipped = []
        if missing:
            # A file written in the checkout since the snapshot is skipped, never overwritten.
            self.runner.promote_checkout(self.runner.snapshot(), live, missing, skipped=skipped)
        return sorted({row["path"] for row in rows if row["kind"] != "missing"}
                      | {name.removeprefix("v3/") for name in skipped})

    def _sync_left_reply(self, task_id, report, left):
        return {"task_id": task_id, "status": "needs_synchronization", "synchronization": report, "left_for_merge": left[:40],
                "next": ("synchronize copied deployed files missing from the checkout; files this release changes still differ "
                         "(see left_for_merge): merge them into this task's draft and finish again, or finish again with "
                         "sync_decision proceed and this report's digest as expected_sync_digest to release over them")}

    def _adopt_verified_release(self, job, strict=False):
        """Promote the exact source of a release that is already serving, or adopt it as the queue base.

        strict (the automatic uncertain check): a checkout promotion conflict raises, so the hold stays,
        instead of accepting the release as the queue base with paths left for a hand merge."""
        # A build release interrupted while its UI was checked continues through the same verify-then-promote step.
        if job.get("operation") == "build_deploy" and job.get("phase") == "checking_ui" and not job.get("hot_assets"):
            return self._reconcile_build_ui_check(job, None, None)
        if (job.get("operation") == "build_deploy" and job.get("phase") in ADOPTABLE_PHASES
                and (self.state / job["job_id"] / "admitted_base.tar").is_file()):
            return self._reconcile_build_promotion(job, strict=strict)
        if not self._runtime_release_matches(job):
            raise ValueError("uncertain release does not match healthy runtime, so adopt cannot accept it: "
                             + ("its UI assets are not the ones served; use reconcile=mark_not_installed"
                                if job.get("hot_assets") else
                                "a host-only broker release is not adopted; use reconcile=mark_not_installed "
                                "when the running broker started before it"
                                if job.get("operation") == "host_service_deploy" else
                                "it stopped at phase " + str(job.get("phase")) + ", which adopt cannot verify for a "
                                "build release; backend recovery stays with the local operator, so tell the user"
                                if job.get("phase") not in ADOPTABLE_PHASES else
                                "its images are not the ones running; backend recovery stays with the local "
                                "operator, so tell the user"))
        folder = self.state / job["job_id"]
        baseline = folder / "publication-base.tar"
        before = (baseline if baseline.is_file() else folder / "base.tar").read_bytes()
        candidate = (folder / "candidate.tar").read_bytes()
        if job.get("hot_assets"):
            self.runner.verify_ui(job.get("changed_paths", ()))
        try:
            self.runner.promote_checkout(before, candidate, job.get("changed_paths", ()), self._task_base(job))
        except ValueError as error:
            if strict:
                raise
            unpromoted = self._promote_clean_files(before, candidate, job.get("changed_paths", ()), self._task_base(job))
            job["operator_adopted_at"] = time.time()
            job["unpromoted_paths"] = unpromoted
            job["reason"] = ("session reconciled: healthy deployed release accepted as queue base; "
                             "checkout promotion conflict remains: " + scrub(str(error), self.runner.secrets)
                             + "; merge these by hand: " + ", ".join(unpromoted[:20]))
            self._save(job)
            self._start_next()
            return {"job_id": job["job_id"], "status": job["status"], "operator_adopted": True,
                    "checkout_promotion": "conflicted", "unpromoted_paths": unpromoted, "reason": job["reason"],
                    "next": "Merge the named paths by hand, then free this task's claims with build_work action=abandon "
                            "task_id=" + str(job.get("task_id")) + "; the serving release is already adopted."}
        if not self.runner.checkout_matches(candidate, job.get("changed_paths", ())):
            raise ValueError("Activated release effects need reconciliation")
        job.update(status="completed", phase="finished", finished_at=time.time(),
                   operator_reconciled_at=time.time(),
                   reason="session reconciled: served release verified and source promoted; no effects replayed",
                   synchronization=self._sync_report(candidate, candidate, ()))
        job.setdefault("phase_history", []).append({"phase": "finished", "at": job["finished_at"]})
        self._save(job)
        # A reconciled release closes like any other: commit its paths, then free its claims.
        if self._closes_itself(job):
            self._rebuild_closeout(job)
        self._start_next()
        return {"job_id": job["job_id"], "status": "completed", "effects_replayed": False,
                "checkout_promotion": "promoted"}

    def _runtime_release_matches(self, job):
        # An operator may accept a healthy deployed image while checkout
        # promotion remains conflicted; never replay its external effects.
        try:
            # A health-check phase is recorded only after both replacements started.
            # A hot UI release interrupted while its served files were checked is adoptable too:
            # the asset-snapshot, health and served-bytes checks below still decide.
            adoptable = (job.get("phase") in ADOPTABLE_PHASES
                         or job.get("hot_assets") and job.get("phase") == "checking_ui")
            if (not job.get("isolated") or job["status"] != "uncertain" or not adoptable
                    or job.get("phase") == "promoting_checkout" and not job.get("effects_started")):
                return False
            candidate = (self.state / job["job_id"] / "candidate.tar").read_bytes()
            if context_digest(candidate)[0] != job["inputs_sha256"]:
                return False
            # Hot UI switches keep the containers; accept only the exact active
            # asset snapshot with both original images healthy and bytes served.
            if job.get("hot_assets"):
                if job["operation"] not in ("ui_deploy","plugin_deploy","host_service_deploy") or self.runner.current_asset_id() != job["job_id"]:
                    return False
                for role, name in zip(("api", "loop"), TARGETS):
                    if not self.runner.healthy(name, job["images"][role]):
                        return False
                self.runner.verify_ui(job.get("changed_paths", ()))
                return True
            archive = self.state / job["job_id"] / "rollback-images.tar"
            if not archive.is_file() or not archive.stat().st_size:
                return False
            for role, name in zip(("api", "loop"), TARGETS):
                if (not self.runner.healthy(name, job["images"][role]) or
                        self.runner.inspect(job["rollback"][role])["State"]["Status"] != "exited"):
                    return False
            if "asset_previous" in job and not self._assets_built_on(job):
                return False
            return True
        except Exception:
            return False

    def _assets_built_on(self, job):
        # The active asset release is this job's own, or a completed release published
        # over it: each publication records the release it replaced in asset_previous.
        current, seen = self.runner.current_asset_id(), set()
        while current and current not in seen and len(seen) < 32:
            if current == job["job_id"]:
                return True
            seen.add(current)
            later = self.jobs.get(current)
            if not later or later.get("status") != "completed" or not later.get("isolated"):
                return False
            current = later.get("asset_previous")
        return False

    # ---- Uncertain release check (scheduler.uncertain_auto_resolve; README "Uncertain release check") ----
    # A release that ends uncertain holds every later release until it is reconciled. Once a minute while one
    # holds the queue, the broker runs the checks the reconcile actions run and records what they prove: this
    # build served and healthy (adopt), the release before it served and healthy (not installed), or neither
    # (keep the hold). "observe" records "would ..." and changes nothing; "on" also acts; "off" only alerts.
    # A hold kept past uncertain_alert_minutes is never quiet: board notes and a Steward incident name it.

    def _uncertain_policy(self):
        """mode, alert_seconds and repeat_seconds, read at each check from the installed settings file like
        _merge_policy, so switching needs no install. An unreadable file reads as observe (acts on nothing)."""
        try:
            scheduler = (_config_module.load()["scheduler"] if os.environ.get("WEBAGENT_BUILD_CONFIG")
                         else CONFIG.get("scheduler", {}))
            return _config_module.uncertain_policy(scheduler)
        except Exception as error:  # noqa: BLE001 - the check is optional; the hold stays either way
            broker_log("uncertain check settings unreadable, observing: " + type(error).__name__)
            return _config_module.uncertain_policy({})

    def uncertain_decision(self, job_id, settled_too=False):
        """What the broker would do with one uncertain release; reads only (buildctl uncertain-check prints it).

        Returns {job_id, at, holds_queue, decision, why, evidence}. decision is "adopt" (this build is served and
        healthy and its checkout promotion is clean), "not_installed" (the release before it is served and
        healthy), "hold" (anything else, including a failed comparison) or "none" (it holds nothing). With
        settled_too, a release that no longer holds the queue still gets the comparison, under "if_held"."""
        now = time.time()
        with self.lock:
            job = self.jobs.get(job_id) if isinstance(job_id, str) else None
            if job is None:
                return {"job_id": job_id, "at": now, "holds_queue": False, "decision": "none",
                        "why": "unknown broker job", "evidence": {}}
            job = copy.deepcopy(job)
            holding = any(other["job_id"] == job["job_id"] for other in self._unresolved_releases())
            newer = [other["job_id"] for other in self.jobs.values()
                     if other.get("status") == "uncertain" and other.get("effects_started")
                     and not other.get("operator_adopted_at")
                     and other.get("finished_at", 0) > job.get("finished_at", 0)]
        base = {"job_id": job["job_id"], "at": now, "holds_queue": holding}
        evidence = self._uncertain_evidence(job)
        settled = None
        if job.get("status") != "uncertain" or not job.get("effects_started"):
            settled = "not an uncertain release whose effects started (status %s)" % job.get("status")
        elif job.get("operator_adopted_at"):
            how = (job.get("session_reconcile") or {}).get("mode")
            settled = ("already adopted %s (%s); it no longer holds the queue"
                       % (time.strftime("%Y-%m-%d %H:%M", time.localtime(job["operator_adopted_at"])),
                          "by session reconcile " + how if how else "by the local operator"))
        elif not holding:
            settled = "a later release completed after it, so it no longer holds the queue"
        if settled and not (settled_too and job.get("status") == "uncertain"):
            return {**base, "decision": "none", "why": settled, "evidence": evidence}
        if scheduler_module.merge_member(job):
            decision, why = "hold", "it ended inside merged build %s, which is reconciled once" % (job.get("merge") or {}).get("group")
        elif newer and not settled:
            decision, why = "hold", "newer uncertain release %s is settled first" % newer[0]
        else:
            try:
                decision, why = self._uncertain_compare(job, evidence)
            except Exception as error:  # noqa: BLE001 - anything not proven keeps the hold
                decision, why = "hold", "comparison failed (%s: %s), so nothing is proven" % (
                    type(error).__name__, scrub(str(error), self.runner.secrets)[:200])
        if settled:
            return {**base, "decision": "none", "why": settled, "evidence": evidence,
                    "if_held": {"decision": decision, "why": why}}
        return {**base, "decision": decision, "why": why, "evidence": evidence}

    @staticmethod
    def _uncertain_evidence(job):
        """The recorded side of the comparison: what the receipt says was released."""
        return {"operation": job.get("operation"), "phase": job.get("phase"), "hot_assets": bool(job.get("hot_assets")),
                "inputs_sha256": job.get("inputs_sha256"), "asset_previous": job.get("asset_previous"),
                "images": job.get("images") or {}}

    def _uncertain_compare(self, job, evidence):
        """(decision, why) from the adopt check and the not-installed checks; raises when a probe fails."""
        candidate = self.state / job["job_id"] / "candidate.tar"
        evidence["candidate_sha256"] = context_digest(candidate.read_bytes())[0] if candidate.is_file() else None
        evidence["active_assets"] = self.runner.current_asset_id()
        # The adopt check: candidate digest, asset snapshot or images, health and served files.
        this = bool(self._runtime_release_matches(job))
        evidence["serves_this_build"] = this
        previous, previous_why = self._uncertain_serves_previous(job, evidence)
        evidence["serves_previous"] = previous
        if this and previous:
            return "hold", "mixed: both this build and the release before it matched"
        if this:
            conflict = self._uncertain_promotion_conflict(job)
            evidence["promotion"] = conflict or "clean"
            if conflict:
                # The only obstacle is the promotion: on_conflict_adopt adopts it as the queue base, as operators did.
                evidence["conflict_only"] = True
                return "hold", "this build is served and healthy, but its checkout promotion cannot complete: " + conflict
            return "adopt", ("this build is served and healthy (candidate digest, %s and served files match) and its "
                             "checkout promotion is clean" % ("asset snapshot" if job.get("hot_assets") else "images"))
        if previous:
            return "not_installed", previous_why
        return "hold", "neither this build nor the release before it is provably served: " + previous_why

    def _uncertain_serves_previous(self, job, evidence):
        """(True, why) only when the release before this one is provably what is served, healthy and unmixed:
        the not-installed checks, with the predecessor's asset snapshot required to be the active one."""
        operation = job.get("operation")
        if operation in ("build_deploy", "deploy"):
            return False, ("a build release has no not-installed path (container replacement failures are restored "
                           "automatically); the local operator decides the rest")
        if not job.get("isolated"):
            return False, "not an isolated release"
        active = evidence["active_assets"]
        if active == job["job_id"]:
            return False, "its own asset snapshot is active"
        predecessor = job.get("asset_previous")
        if operation in HOT_OPERATIONS or job.get("hot_assets"):
            if not predecessor:
                return False, "no predecessor asset snapshot is recorded"
            if predecessor not in self.jobs:
                return False, "the predecessor's record %s is missing" % predecessor
            if active != predecessor:
                return False, "the active asset snapshot %s is neither this release nor its predecessor %s" % (active, predecessor)
        if operation == "host_service_deploy":
            started = getattr(self, "broker_started_at", None)
            evidence["broker_started_at"] = started
            if started is None or started >= float(job.get("created_at") or 0):
                return False, "the running broker started after this release was created, so it may run its code"
        elif operation not in HOT_OPERATIONS:
            return False, "operation %s has no not-installed path" % operation
        images = job.get("images") or {}
        health = {role: bool(images.get(role)) and bool(self.runner.healthy(name, images[role]))
                  for role, name in zip(("api", "loop"), TARGETS)}
        evidence["health"] = health
        if not all(health.values()):
            return False, "the app is not healthy on its recorded images: " + ", ".join(r for r, ok in health.items() if not ok)
        changed = job.get("changed_paths", ())
        if operation in HOT_OPERATIONS:
            self.runner.verify_ui(changed)  # raises when a changed file is served differently from the active snapshot
            evidence["served_files"] = "match the active snapshot"
        candidate = self.state / job["job_id"] / "candidate.tar"
        if changed and candidate.is_file() and self.runner.checkout_matches(candidate.read_bytes(), changed):
            evidence["checkout"] = "holds this release's files"
            return False, "mixed: the release before it is served, but the checkout already holds this release's files"
        return True, ("the release before it is served and healthy" + (
            " (asset snapshot %s active, changed files served as it holds them)" % predecessor if operation in HOT_OPERATIONS
            else " (the running broker predates it, its assets are not active)"))

    def _uncertain_promotion_conflict(self, job):
        """Why adopt's checkout promotion would not complete, or None; reads the checkout without writing.
        Mirrors the inputs _adopt_verified_release and _reconcile_build_promotion choose."""
        folder = self.state / job["job_id"]
        changed = job.get("changed_paths", ())
        if job.get("operation") == "build_deploy":
            if job.get("phase") == "checking_ui" and not job.get("hot_assets"):
                return "a build release stopped in its UI check continues only through the operator's adopt"
            if job.get("batch_members"):
                return "a shared build is reconciled by the local operator"
            if job.get("revoked"):
                return "a revoked release needs the local operator's lease"
        if (job.get("operation") == "build_deploy" and job.get("phase") in ADOPTABLE_PHASES
                and (folder / "admitted_base.tar").is_file()):
            before, base = (folder / "admitted_base.tar").read_bytes(), None
        else:
            baseline = folder / "publication-base.tar"
            before, base = (baseline if baseline.is_file() else folder / "base.tar").read_bytes(), self._task_base(job)
        try:
            self.runner.promotion_preview(before, (folder / "candidate.tar").read_bytes(), changed, base)
        except ValueError as error:
            return scrub(str(error), self.runner.secrets)[:300]
        return None

    def uncertain_watch(self, now=None):
        """Once a minute (main loop): check every release holding the queue, record or act on the decision, and
        alert while a hold lasts. Restart-safe: records and alert times live on the job receipt."""
        now = time.time() if now is None else now
        policy = self._uncertain_policy()
        with self.lock:
            holding = [job["job_id"] for job in self._unresolved_releases()]
            # Probes against a running release read half-switched state; the next minute without one decides.
            # Checks keep starting under a hold, so a running check never defers it.
            busy = any(job.get("status") == "running" and job.get("operation") in RELEASE_OPERATIONS
                       for job in self.jobs.values())
        decided = []
        if policy["mode"] != "off" and not busy and not self._uncertain_blocked():
            for job_id in holding:
                decided.append(self._uncertain_settle(job_id, policy, now))
        self._uncertain_alert(policy, now)
        return decided

    def uncertain_watch_start(self):
        """Start one uncertain_watch pass on its own thread unless the last is still running: its health probes can
        wait up to 90 s each on an unhealthy container, which must not delay the shared minute loop."""
        running = getattr(self, "_uncertain_thread", None)
        if self.stopping or (running is not None and running.is_alive()):
            return False
        def run():
            try:
                call_labelled("uncertain_watch", self.uncertain_watch)
            except Exception as error:  # noqa: BLE001 - the hold stays; the next minute tries again
                broker_log("uncertain release check deferred: " + type(error).__name__)
        self._uncertain_thread = threading.Thread(target=run, name="uncertain-watch", daemon=True)
        self._uncertain_thread.start()
        return True

    def _uncertain_blocked(self):
        """Why the check must not decide or act now, or None: the broker is stopping (self.stopping), maintenance is
        drained (coordination/maintenance.json "drained": an install draining or installing, or a revert), or the host
        helper runs an install trial, install or rollback (lifecycle.py in the process list: the helper's request
        records are root-only, so that is what the broker can see)."""
        if self.stopping:
            return "the broker is stopping"
        try:
            if self._maintenance().get("drained"):
                return "maintenance is drained"
        except Exception as error:  # noqa: BLE001 - unknown state never acts
            return "maintenance state unreadable (%s)" % type(error).__name__
        if self._install_process_running():
            return "a broker install, trial or rollback is running"
        return None

    @staticmethod
    def _install_process_running():
        """Whether a `lifecycle.py trial|install|rollback` process runs now; an unreadable process list reads as yes."""
        try:
            for entry in os.scandir("/proc"):
                if not entry.name.isdigit():
                    continue
                try:
                    argv = Path(entry.path, "cmdline").read_bytes().split(b"\0")
                except OSError:
                    continue
                if any(arg.endswith(b"lifecycle.py") for arg in argv) and {b"trial", b"install", b"rollback"} & set(argv):
                    return True
        except OSError:
            return True
        return False

    @staticmethod
    def _uncertain_action(decision, mode):
        """What "on" (or on_conflict_adopt) would do for a decision: adopt, not_installed, adopt_queue_base or None."""
        if mode not in ("on", "on_conflict_adopt"):
            return None
        if decision["decision"] in ("adopt", "not_installed"):
            return decision["decision"]
        if mode == "on_conflict_adopt" and decision["evidence"].get("conflict_only"):
            return "adopt_queue_base"
        return None

    def _uncertain_settle(self, job_id, policy, now):
        """Record one release's decision on its receipt (and carry it out in an acting mode); tell its task.

        An unchanged decision (same mode, decision, why and evidence, and the same act outcome) only bumps checks.
        Three identical failed acts pause acting on the job until its decision or evidence changes. Notes for a
        changed decision are at most one per UNCERTAIN_NOTE_SECONDS per job; an act's outcome is always noted."""
        decision = self.uncertain_decision(job_id)
        if decision["decision"] not in ("adopt", "not_installed", "hold"):
            return decision
        action = self._uncertain_action(decision, policy["mode"])
        signature = hashlib.sha256(canonical([policy["mode"], decision["decision"], decision["why"],
                                              decision["evidence"]])).hexdigest()
        with self.lock:
            job = self.jobs.get(job_id)
            if job is None:
                return decision
            last = (job.get("uncertain_auto") or [None])[-1]
            paused = bool(last and last.get("signature") == signature and last.get("act_paused"))
        acted = None
        if action and not paused:
            acted = self._uncertain_act(job_id, action)
            if acted == "defer":
                return decision
        record = {"at": now, "mode": policy["mode"], "decision": decision["decision"],
                  "would": action is None and decision["decision"] != "hold",
                  "why": decision["why"][:500], "evidence": decision["evidence"], "signature": signature,
                  # The least acting mode that would act on this decision (observe records it for the switch).
                  "needs_mode": ("on" if decision["decision"] in ("adopt", "not_installed") else
                                 "on_conflict_adopt" if decision["evidence"].get("conflict_only") else None)}
        if acted is not None:
            fresh = acted.pop("evidence", None)
            if fresh is not None:
                record["evidence_unlocked"], record["evidence"] = record["evidence"], fresh
            record["acted"] = dict(acted, action=action)
        outcome = None if acted is None else (acted.get("ok"), acted.get("error"))
        note = None
        with self.lock:
            job = self.jobs.get(job_id)
            if job is None:
                return decision
            records = job.setdefault("uncertain_auto", [])
            last = records[-1] if records else None
            last_outcome = None if not last or "acted" not in last else (last["acted"].get("ok"), last["acted"].get("error"))
            if last and last.get("signature") == signature and (paused or last_outcome == outcome) and not (outcome or (None,))[0]:
                last["checked_at"], last["checks"] = now, last.get("checks", 1) + 1
                if outcome is None:
                    return decision  # unchanged observation: the next save of the receipt keeps the count
                last["failures"] = last.get("failures", 1) + 1
                if last["failures"] < UNCERTAIN_ACT_ATTEMPTS:
                    return decision
                last["act_paused"] = True
                self._save(job)
                note = ("Automatic uncertain check of release %s: stopped trying to %s after %d identical failures (%s); "
                        "it tries again when its decision or evidence changes. Clear it: %s"
                        % (job_id, action.replace("_", " "), last["failures"], acted.get("error"),
                           self._uncertain_clear_command(job_id, decision["decision"])))[:1000]
            else:
                if outcome is not None and not outcome[0]:
                    record["failures"] = 1
                records.append(record)
                del records[:-UNCERTAIN_RECORDS]
                if acted is not None or now - job.get("uncertain_note_at", 0) >= UNCERTAIN_NOTE_SECONDS:
                    job["uncertain_note_at"] = now
                    note = self._uncertain_note(job_id, record)
                self._save(job)
            item = self.work.get(job.get("ownership_id")) or {"task_id": job.get("task_id")}
        if note and item.get("task_id"):
            self._draft_notice(item, note)
        return decision

    def _uncertain_act(self, job_id, action):
        """Carry out a decision through the operator's own path. Under the broker lock it first compares again with
        fresh probes and acts only when that proves the same decision; the fresh evidence comes back for the record.
        "defer" (nothing recorded) while the check is blocked (install, drain, stop) or, for not installed, while
        the operator path's idle-queue rule refuses, as it does while a check runs."""
        with self.lock:
            job = self.jobs.get(job_id)
            if self._uncertain_blocked() or (action == "not_installed" and (self.active is not None or self.active_ui is not None)):
                return "defer"
            if job is None or job.get("status") != "uncertain" or job.get("operator_adopted_at") or self._release_in_flight():
                return {"ok": False, "error": "the release or the queue changed before acting; checked again next minute"}
            fresh = self._uncertain_evidence(job)
            try:
                again, why = self._uncertain_compare(copy.deepcopy(job), fresh)
            except Exception as error:  # noqa: BLE001 - not proven now, so not acted
                return {"ok": False, "evidence": fresh, "error": "fresh comparison failed: %s: %s" % (
                    type(error).__name__, scrub(str(error), self.runner.secrets)[:200])}
            proven = (again == action if action != "adopt_queue_base"
                      else again == "hold" and fresh.get("conflict_only"))
            if not proven:
                return {"ok": False, "evidence": fresh,
                        "error": "the fresh comparison under the lock found %s (%s), so nothing was done" % (again, why[:200])}
            try:
                result = (self._mark_not_installed(job_id) if action == "not_installed"
                          else self._adopt_verified_release(job, strict=action == "adopt"))
            except Exception as error:  # noqa: BLE001 - the hold stays; the record says why
                return {"ok": False, "evidence": fresh,
                        "error": type(error).__name__ + ": " + scrub(str(error), self.runner.secrets)[:300]}
            job["reason"] = "automatic uncertain check: " + str(job.get("reason", ""))
            job["uncertain_auto_resolved"] = {"decision": action, "at": time.time()}
            self._save(job)
            self._notify_hold_cleared(job, "automatic " + action.replace("_", " "))
        return {"ok": True, "evidence": fresh, "status": result.get("status"),
                "checkout_promotion": result.get("checkout_promotion"), "unpromoted_paths": result.get("unpromoted_paths")}

    @staticmethod
    def _uncertain_clear_command(job_id, decision):
        """The exact call that clears a hold, matched to what the check found."""
        if decision == "adopt":
            return ("buildctl.py adopt %s (local operator), or build_work action=reconcile job_id=%s reconcile=adopt "
                    "reason=... (administrator session)" % (job_id, job_id))
        if decision == "not_installed":
            return ("buildctl.py not-installed %s (local operator), or build_work action=reconcile job_id=%s "
                    "reconcile=mark_not_installed reason=... (administrator session)" % (job_id, job_id))
        return ("buildctl.py uncertain-check %s shows what does not match; then buildctl.py adopt %s if this build is "
                "serving, or buildctl.py not-installed %s if it never went live" % (job_id, job_id, job_id))

    def _uncertain_note(self, job_id, record):
        """The owner's board note for one recorded decision."""
        verbs = {"adopt": "adopt it as the live release", "not_installed": "mark it not installed",
                 "adopt_queue_base": "adopt it as the queue base with its conflicting checkout paths left to merge",
                 "hold": "keep the queue held"}
        acted = record.get("acted")
        if acted is not None:
            verb = verbs[acted.get("action", record["decision"])]
            outcome = ("did %s" % verb) if acted.get("ok") else ("tried to %s and kept the hold: %s" % (verb, acted.get("error")))
        elif record["decision"] == "hold":
            outcome = "kept the queue held"
        else:
            outcome = "would %s (%s mode: nothing changed)" % (verbs[record["decision"]], record["mode"])
        text = "Automatic uncertain check of release %s: the broker %s, because %s." % (job_id, outcome, record["why"])
        if acted is not None and acted.get("ok") and acted.get("unpromoted_paths"):
            paths = acted["unpromoted_paths"]
            listed = ", ".join(paths)
            text += (" Merge these %d paths by hand: %s." % (len(paths), listed) if len(text) + len(listed) < 900 else
                     " Merge %d paths by hand; the job receipt lists every one under unpromoted_paths." % len(paths))
        if not (acted or {}).get("ok"):
            text += " Clear it: " + self._uncertain_clear_command(job_id, record["decision"])
        return text[:1000]

    def _uncertain_hold_view(self, policy, now):
        """(job, hold, held_seconds, text) for a hold past the alert time, or None. Caller holds the lock."""
        hold = self._queue_hold()
        job = self.jobs.get(hold["job_id"]) if hold else None
        if job is None:
            return None
        held = now - float(job.get("finished_at") or job.get("created_at") or now)
        if held < policy["alert_seconds"]:
            return None
        last = (job.get("uncertain_auto") or [{}])[-1]
        found = ("the automatic check is off" if policy["mode"] == "off" else
                 "not checked yet" if not last else
                 "the check found: %s (%s)" % (last.get("decision"), last.get("why", "")[:200]))
        text = ("Queue held %d min by uncertain release %s (%s, task %s, session %s); %d builds wait. %s. Clear it: %s"
                % (held // 60, job["job_id"], job.get("operation"), hold.get("task_id"), hold.get("session") or "unknown",
                   hold.get("waiting", 0), found[:1].upper() + found[1:], self._uncertain_clear_command(job["job_id"], last.get("decision"))))
        return job, hold, held, text

    def _uncertain_alert(self, policy, now):
        """Board notes, after uncertain_alert_minutes and again every uncertain_alert_repeat_minutes while the hold
        lasts, to the holding release's task and every task with queued work; the Steward incident carries the same
        text to the administrator's Builds page. Returns the alerted job id or None."""
        with self.lock:
            view = self._uncertain_hold_view(policy, now)
            if view is None:
                return None
            job, hold, held, text = view
            alerts = job.get("uncertain_alerts") or {}
            if alerts.get("last_at") and now - alerts["last_at"] < policy["repeat_seconds"]:
                return None
            # The owner hears every repeat; a task with queued work hears once (the first alert, or the first one
            # after it queued). The Steward incident stays open throughout.
            told = set(alerts.get("told") or [])
            queued = {other.get("task_id") for other in self.jobs.values()
                      if other.get("status") == "queued" and other.get("task_id")} - {job.get("task_id"), None}
            waiting = sorted(queued - told)
            job["uncertain_alerts"] = {"first_at": alerts.get("first_at", now), "last_at": now,
                                       "count": alerts.get("count", 0) + 1, "told": sorted(told | queued)[-200:]}
            self._save(job)
        for task in [job.get("task_id"), *waiting]:
            if not task:
                continue
            try:
                self.scheduler.board.call({"action": "post", "author": "broker", "verified": True, "to_task": task, "text": text[:1000]})
            except Exception:  # noqa: BLE001 - the incident and the receipt still carry the alert
                pass
        broker_log("queue held %d min by uncertain release %s; %d builds wait" % (held // 60, job["job_id"], hold.get("waiting", 0)))
        return job["job_id"]

    RUNNING_HELPER = Path("/usr/local/lib/webagent-host/host_helper.py")

    def helper_drift(self):
        """Whether the running root host helper is older than this broker release: a broker install does not update
        it (only Host Admin supervisor_update does), so install-path changes (waits for checks, the gap before the
        drain) are not active until then (12-20: they were not, unnoticed). None when the two cannot be compared."""
        release = Path(__file__).with_name("host_helper.py")
        try:
            running = hashlib.sha256(self.RUNNING_HELPER.read_bytes()).hexdigest()
            ours = hashlib.sha256(release.read_bytes()).hexdigest()
        except OSError:
            return None
        if running == ours:
            return {"current": True, "sha256": ours}
        return {"current": False, "running_sha256": running, "release_sha256": ours,
                "running_mtime": int(self.RUNNING_HELPER.stat().st_mtime),
                "text": "host helper is older than the broker; changes to install behaviour are not active "
                        "(Host Admin supervisor_update installs it)"}

    def _helper_incidents(self, now):
        """The Steward incident for a running host helper older than this broker release (Builds page Steward card)."""
        drift = self.helper_drift()
        if not drift or drift["current"]:
            return {}
        key = "helper_outdated:" + drift["release_sha256"][:16]
        return {key: {"rule": "helper_outdated", "key": key, "since": drift["running_mtime"], "summary": drift["text"],
                      "task": None, "session_name": None, "session_id": None, "timer": None,
                      "detail": {k: drift[k] for k in ("running_sha256", "release_sha256", "running_mtime")},
                      "waiting_on_user": True}}

    def _uncertain_incidents(self, now):
        """The Steward incident for a hold past the alert time (shown on the Builds page Steward card)."""
        policy = self._uncertain_policy()
        with self.lock:
            view = self._uncertain_hold_view(policy, now)
            if view is None:
                return {}
            job, hold, held, text = view
            owner = self.event_owner(self.work.get(job.get("ownership_id")))
        key = "uncertain_hold:" + job["job_id"]
        return {key: {"rule": "uncertain_hold", "key": key, "since": now - held, "summary": text[:500],
                      "task": owner.get("task") or job.get("task_id"), "session_name": owner.get("session_name"),
                      "session_id": owner.get("session_id") or job.get("workspace"), "timer": None,
                      "detail": {"job_id": job["job_id"], "operation": job.get("operation"), "waiting": hold.get("waiting", 0),
                                 "next": self._uncertain_clear_command(job["job_id"], ((job.get("uncertain_auto") or [{}])[-1]).get("decision"))},
                      "waiting_on_user": True}}

    def uncertain_check_request(self, args, trusted, workspace):
        """buildctl uncertain-check [JOB]: the decision the broker would take, read-only. Local operator or administrator."""
        if not ((trusted.get("local_caller") and trusted["user_id"] in scheduler_module.LOCAL_OPERATORS)
                or self.administrator(trusted)):
            raise PermissionError("uncertain check is for the local operator or an administrator")
        if set(args) - {"job_id"} or ("job_id" in args and not (isinstance(args["job_id"], str)
                                                                  and re.fullmatch(r"[0-9a-f-]{8,36}", args["job_id"]))):
            raise ValueError("uncertain check takes an optional job_id")
        policy = self._uncertain_policy()
        if "job_id" in args:
            with self.lock:
                matches = [key for key in self.jobs if key.startswith(args["job_id"])]
            if len(matches) != 1:
                raise ValueError("job_id prefix matches %d jobs" % len(matches))
            return {"mode": policy["mode"], "checks": [self.uncertain_decision(matches[0], settled_too=True)]}
        with self.lock:
            holding = [job["job_id"] for job in self._unresolved_releases()]
        return {"mode": policy["mode"], "checks": [self.uncertain_decision(job_id) for job_id in holding],
                "note": None if holding else "no uncertain release holds the queue"}


    def unified_files(self, request, trusted, workspace, args):
        # The same caller/session namespace and checked patch gate own task edits.
        name = request["name"]
        task_id = args.get("task_id")
        if task_id is None and name in ("file_edit","file_write"):
            request_id=args.get("request_id")
            if not isinstance(request_id,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request_id):raise ValueError("Stable implicit source request ID required")
            owned=[i for i in self.work.values()if self._owned(i,trusted,workspace)and i.get("implicit_source")]
            previous=next((i for i in owned if request_id in i.get("applies",{})),None)
            current=previous or next((i for i in sorted(owned,key=lambda v:v["created_at"],reverse=True)if i["status"]=="open"),None)
            task_id=current["task_id"]if current else"auto-source-"+hashlib.sha256(canonical([trusted["user_id"],workspace,request_id])).hexdigest()[:48]
            args={**args,"task_id":task_id}
            implicit=True
        else:implicit=False
        if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
            raise ValueError("task_id must be 8-80 letters, digits, underscores or hyphens")
        allowed = {
            "file_list": {"task_id", "path", "offset", "limit", "pattern"},
            "file_read": {"task_id", "path", "offset", "limit", "outline", "focus"},
            "file_search": {"task_id", "path", "query", "regex", "file_glob", "comments_only", "limit"},
            "file_edit": {"task_id", "path", "old_text", "new_text", "start_line", "end_line", "edits", "expected_sha256", "expected_inputs_sha256", "request_id"},
            "file_write": {"task_id", "path", "content", "delete", "mode", "expected_inputs_sha256", "request_id"},
        }
        # What only the published-source readers can do; a private draft refuses it when asked for.
        published = {"file_search": {"find", "file_glob", "comments_only"}}.get(name, set())
        rejected = (set(args) - allowed[name]) | {key for key in published if args.get(key)}
        if rejected:
            elsewhere = ", ".join(sorted(rejected & published))
            raise ValueError("unsupported task file argument for %s: %s. A private-draft %s accepts %s, plus broker_id.%s" % (
                name, ", ".join(sorted(rejected)), name, ", ".join(sorted(allowed[name] - published - {"task_id"})),
                " Only published source takes %s: omit broker_id to %s published source instead."
                % (elsewhere, name.removeprefix("file_")) if elsewhere else ""))
        path = args.get("path", "")
        if path == ".": path = ""
        if not isinstance(path, str) or len(path) > 240 or (path and (
                not re.fullmatch(r"[A-Za-z0-9_./-]+", path)
                or any(part in ("", ".", "..") for part in path.split("/")))):
            raise ValueError("task path must be source-relative without parent traversal")
        mutating = name in ("file_edit", "file_write")
        if mutating and (not path or path.split("/")[0] in
                {"data", "workspaces", ".git", "target", "deployment-secrets"}):
            raise ValueError("task write path denied; inspection data is read-only")
        if mutating and (not isinstance(args.get("request_id"), str)
                or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", args["request_id"])):
            raise ValueError("task writes require a stable 8-80 character request_id")
        def call(tool, arguments):
            return self.handle({**request, "name": tool, "arguments": arguments})
        key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
        item = self.work.get(key)
        created = item is None
        if created:
            call("v3_build_work", {"action": "begin", "task_id": task_id,
                "summary": "Isolated source work: " + task_id, "mode": "isolated"})
            item = self.work[key]
            if implicit:item["implicit_source"]=True;self._save_work()
        # The draft folder is named by the task's own key, which differs from this chat's after a take_over.
        key = item.get("key", key)
        if item.get("mode") != "isolated" or item["status"] != "open":
            # A closed generation may return its exact committed receipt, never edit again.
            receipt=item.get("applies",{}).get(args.get("request_id"))if mutating else None
            if receipt and receipt.get("file_request_sha256")==hashlib.sha256(canonical(args)).hexdigest():return dict(receipt)
            if self.scheduler.failed_release(item):raise ValueError(failed_release_reopen(self.scheduler.store,item))
            live=self.jobs.get(item.get("job_id")or"")
            if live and live.get("status")in{"queued","running","needs_decision"}:
                # One state word on every surface while the release runs (#130).
                raise ValueError("task is releasing (job "+live["job_id"]+", "+str(live.get("phase")or live["status"])
                                 +"): its draft is frozen. Read published source (omit broker_id) or wait for the release's end notice")
            raise ValueError("task is no longer open; use a new Broker ID")
        forwarded = {"task_id": task_id, "path": path}
        if name in ("file_list", "file_read"):
            forwarded.update({k: args[k] for k in ("offset", "limit", "pattern", "outline", "focus") if k in args})
            result = call("v3_source_list" if name == "file_list" else "v3_source_read", forwarded)
            if name == "file_read":
                source = self.work_dir / "trees" / key / "v3" / path
                with source.open("rb") as stream:
                    result["sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
            result["task_created"] = created
            if name == "file_read":
                awareness = self.scheduler.path_awareness([path], trusted, workspace, exclude_key=key)
                if awareness["held_by"] or awareness["queued"]:
                    result.update(awareness)
            return result
        if name == "file_search":
            result = call("v3_source_search", {"task_id": task_id, "query": args.get("query"),
                "limit": args.get("limit", 30), **({"path": path} if path else {}),
                **({"regex": True} if args.get("regex") else {})})
            result["workspace_inputs_sha256"] = context_digest(release.snapshot(
                self.work_dir / "trees" / key, TASK_CONTEXT, context_digest))[0]
            result["task_created"] = created
            matched = sorted({match.get("path") for match in result.get("matches", []) if match.get("path")})[:16]
            if not matched and path:
                matched = [path]
            awareness = self.scheduler.path_awareness(matched, trusted, workspace, exclude_key=key)
            if awareness["held_by"] or awareness["queued"]:
                result.update(awareness)
            return result
        fingerprint = hashlib.sha256(canonical(args)).hexdigest()
        receipt = item.get("applies", {}).get(args["request_id"])
        if receipt:
            if receipt.get("file_request_sha256") != fingerprint:
                raise ValueError("request_id reused with changed file operation")
            return dict(receipt)
        tree = self.work_dir / "trees" / key
        source = tree / "v3" / path
        cursor = tree / "v3"
        for part in path.split("/"):
            cursor = cursor / part
            if cursor.is_symlink(): raise ValueError("task file path contains symlink")
        if source.exists() and (not source.is_file() or source.stat().st_nlink != 1):
            raise ValueError("task file must be a single-link regular file")
        exists = source.exists()
        original = source.read_bytes() if exists else b""
        if len(original) > 1024 * 1024 or b"\0" in original:
            raise ValueError("task edit exceeds text bound")
        before = original.decode("utf-8")
        current = context_digest(release.snapshot(tree, TASK_CONTEXT, context_digest))[0]
        expected = args.get("expected_inputs_sha256")
        if expected is not None and expected != current:
            raise ValueError(f"stale task inputs; current expected_inputs_sha256 is {current}; no change was applied. "
                             "Every successful task write changes this digest: send writes one at a time, each with the "
                             "workspace_inputs_sha256 of the previous result (several changes to one file go in one "
                             "file_edit edits call). Reread the file if it may have changed, then retry with that digest "
                             "and a new request_id (or none); file_edit with old_text and file_write mode create or "
                             "append may omit the digest")
        # #149: only a write built from the agent's view of an existing draft file needs the digest; old_text, a new
        # path, create and append are anchored to the current bytes, and the apply below compares `current` itself.
        line_edit = name == "file_edit" and args.get("expected_sha256") is None and any(
            isinstance(edit, dict) and (edit.get("start_line") is not None or edit.get("end_line") is not None)
            for edit in (args.get("edits") or [args]))
        anchored = (args.get("delete") is None and (not exists or args.get("mode") in ("create", "append"))) or (
            name == "file_edit" and not line_edit)
        if not created and expected is None and not anchored:
            raise ValueError("replacing or deleting an existing draft file, or a line-number edit, needs "
                             "expected_inputs_sha256: read the file with this broker_id and pass that result's "
                             "workspace_inputs_sha256 (no change was applied). file_edit with old_text and file_write "
                             "mode create or append need no digest")
        # Providers that require every field send null for unused ones.
        if "v3/" + path == docs_index.INDEX_PATH:
            raise ValueError("docs/index.md is regenerated by the broker at release and is never part of a draft; edit the docs' front matter instead")
        delete = name == "file_write" and args.get("delete") is not None
        # Dropping a changed file from a draft restores the live checkout text; delete only removes an unchanged or new file.
        live_body = release.entries(self.runner.snapshot(), context_digest).get("v3/" + path) if delete else None
        live_body = live_body[1] if live_body is not None else None
        restore = delete and live_body is not None and original != live_body
        if delete and (args["delete"] is not True or args.get("content") is not None or not (exists or restore)):
            raise ValueError("file_write delete requires delete: true, no content and an existing task file")
        edit_notes = []
        if restore:
            if len(live_body) > 1024 * 1024 or b"\0" in live_body:
                raise ValueError("task edit exceeds text bound")
            delete = False
            args = {**args, "content": live_body.decode("utf-8")}
            edit_notes.append("dropped this file's draft change: restored the live text (delete again to remove the file)")
        if name == "file_edit":
            if not exists:
                raise ValueError("file_edit requires an existing file and nonempty old_text plus new_text")
            digest = hashlib.sha256(original).hexdigest()
            if args.get("expected_sha256") is not None and args["expected_sha256"] != digest:
                raise ValueError(f"file changed since inspection; no edit was applied. Its current sha256 is {digest}: "
                                 "reread the file, make old_text match the current text, then retry with that "
                                 "expected_sha256 and a new request_id (or none)")
            after = apply_text_edits(before, args, edit_notes)
        elif delete:
            after = ""
        else:
            after = args.get("content")
            if not isinstance(after, str): raise ValueError("file_write requires content or delete")
            if args.get("mode") == "append":
                after = before + after
        # Cargo cannot fetch a new crate here (the check runs offline), so refuse it at edit time instead of at build time.
        lock_file = tree / "v3" / "Cargo.lock"
        if path.rsplit("/", 1)[-1] == "Cargo.toml" and not delete:
            added = new_cargo_crates(before, after, lock_file.read_text() if lock_file.is_file() else "")
            if added: raise ValueError("Adding crate %s needs an online dependency refresh, which in-app tasks cannot do. Use a crate already in Cargo.lock (for example ring for HMAC/SHA-256, sha2), or ask the operator." % ", ".join(added))
        if len(after.encode()) > 1024 * 1024 or "\0" in after:
            raise ValueError("task write exceeds text bound")
        write_mode = args.get("mode")
        if write_mode is not None and (name != "file_write" or write_mode not in ("create", "replace", "append")):
            raise ValueError("mode applies to file_write as create, replace or append")
        if write_mode == "create" and exists:
            raise ValueError("mode create requires a path that does not exist")
        if write_mode == "append" and delete:
            raise ValueError("mode append cannot be combined with delete")
        # Shrink guard: a whole-file replacement that loses most of the file needs an explicit mode.
        guard = "n/a"
        if name == "file_write" and exists and not delete and not restore:
            size_before, size_after = len(original), len(after.encode())
            shrink = size_after * 2 < size_before and (size_before - size_after) >= 4096
            if shrink and write_mode != "replace":
                raise ValueError(
                    "refusing to replace %s (%d bytes) with %d bytes (-%d): pass mode:\"replace\" to confirm, "
                    "or use file_edit for an in-place change" % (path, size_before, size_after, size_before - size_after)
                )
            guard = "overridden" if shrink else "passed"
        if before == after and exists and not delete:
            receipt = {"task_id": task_id, "request_id": args["request_id"],
                "file_request_sha256": fingerprint, "status": "success", "unchanged": True,
                "workspace_inputs_sha256": current, "paths": [path]}
            item.setdefault("applies", {})[args["request_id"]] = receipt
            self._save_work()
            return dict(receipt)
        patch = "diff --git a/" + path + " b/" + path + "\n"
        if not exists: patch += "new file mode 100644\n"
        if delete: patch += "deleted file mode " + ("100755" if source.stat().st_mode & 0o111 else "100644") + "\n"
        for line in difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                fromfile="a/" + path if exists else "/dev/null", tofile="/dev/null" if delete else "b/" + path):
            patch += line if line.endswith("\n") else line + "\n\\ No newline at end of file\n"
        if not exists and not after:
            patch += "--- /dev/null\n+++ b/" + path + "\n"
        result = call("v3_source_apply", {"task_id": task_id, "request_id": args["request_id"],
            "patch": patch, "expected_inputs_sha256": current})
        item["applies"][args["request_id"]]["file_request_sha256"] = fingerprint
        result["file_request_sha256"] = fingerprint
        result["workspace_inputs_sha256"] = context_digest(release.snapshot(tree, TASK_CONTEXT, context_digest))[0]
        # Compact receipt: machine-checkable before the diff, survives response truncation.
        added, removed = source_patch_text_counts(patch)
        if edit_notes:
            result["edit_notes"] = edit_notes
        result["write_receipt"] = {
            "path": path,
            "mode": write_mode or ("delete" if delete else ("create" if not exists else "replace")),
            "guard": guard,
            "existed_before": exists,
            "lines_before": before.count("\n"),
            "lines_after": after.count("\n"),
            "bytes_before": len(original),
            "bytes_after": len(after.encode()),
            "sha256": hashlib.sha256(after.encode()).hexdigest(),
            "diff_summary": {
                "added": added,
                "removed": removed,
                "hunks": sum(1 for line in patch.splitlines() if line.startswith("@@ ")),
            },
        }
        # A deletion's diff is the whole old file; one line keeps the result's digest in view.
        # A new file's diff is the whole file; its first lines and a count keep the result small.
        if delete:
            shown = "deleted %s (%d lines)\n" % (path, result["write_receipt"]["lines_before"])
        elif not exists and patch.count("\n") > 40:
            shown = "".join(patch.splitlines(True)[:40]) + "... new file, %d lines in all (file_read shows the rest)\n" % result["write_receipt"]["lines_after"]
        else:
            shown = patch
        # Keep the echoed diff well inside the agent's 8 KB result preview so the new inputs digest stays visible.
        if len(shown) > 4000:
            shown = shown[:4000] + "\n... diff cut at 4000 of %d characters (build_work review or file_read shows the rest)\n" % len(shown)
            result["diff_truncated"] = True
        else:
            result["diff_truncated"] = False
        result["diff"] = shown
        result["task_created"] = created
        checking = [j["job_id"][:8] for j in self.jobs.values() if j.get("operation") == "check"
                    and j.get("task_id") == task_id and j["status"] in ("queued", "running") and self._owned(j, trusted, workspace)]
        if checking:
            result["warning"] = "check " + ", ".join(checking) + " is running on this task; this edit makes its result stale"
        # Status and the new digest first, so a cut-short result still shows them.
        result = {k: result[k] for k in ("status", "workspace_inputs_sha256", "warning") if k in result} | result
        item["applies"][args["request_id"]].update(result)
        self._save_work()
        return result

    # Release exactly held owner claims without deleting source; fence old epochs and retain recovery receipts.
    def reconcile_release(self,request,args):
        """Settle one exact release journal; never execute or repeat a scope release."""
        required={"action","task_id","original_request_id","request_id","expected_revision","expected_epoch"}
        trusted=request["trusted"];workspace=request["workspace"]
        if set(args)!=required or not trusted.get("local_caller"):
            raise PermissionError("Exact operator release reconciliation required")
        self._incoming_lease(trusted)
        item=self.scheduler.item(args,trusted,workspace);key=item["key"]
        owner=self.scheduler.owner(trusted,workspace)
        path=self.scheduler.journal_path(owner,args["request_id"],"release-recovery-"+key)
        original_path=self.scheduler.journal_path(owner,args["original_request_id"],"release-"+key)
        digest=hashlib.sha256(canonical(args)).hexdigest()
        def read(p):
            fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
            try:
                meta=os.fstat(fd)
                if not stat.S_ISREG(meta.st_mode) or meta.st_nlink!=1 or meta.st_size>1024*1024:raise ValueError("Invalid release recovery journal")
                with os.fdopen(fd,"rb",closefd=False)as stream:return json.loads(stream.read(1024*1024+1))
            finally:os.close(fd)
        record=read(path) if path.exists() or path.is_symlink() else None
        if record:
            if record["digest"]!=digest:raise ValueError("Recovery request ID reused")
            if record["state"]=="done":return record["result"]
        previous=read(original_path)
        if previous.get("task_key")!=key or previous.get("request_id")!=args["original_request_id"]:
            raise ValueError("Original release journal identity differs")
        replay=previous.get("reconciled_by")==args["request_id"] and record is not None
        if previous.get("state")!="pending" and not replay:raise ValueError("Pending release journal required")
        current=self.scheduler.store.get(key)
        if current["owner"]!=owner:raise PermissionError("Current task owner required")
        token="release-"+hashlib.sha256(canonical([owner,key,args["original_request_id"]])).hexdigest()[:56]
        committed=self.scheduler.store.receipt(token)
        if committed is not None and (committed.get("id")!=key or committed.get("owner")!=owner):
            raise ValueError("Release receipt identity differs")
        receipt_hash=None if committed is None else hashlib.sha256(canonical(committed)).hexdigest()
        if record:
            if record["receipt_sha256"]!=receipt_hash or record["original_digest"]!=previous.get("digest"):
                raise ValueError("Release recovery evidence changed")
        else:
            if type(args["expected_revision"])is not int or type(args["expected_epoch"])is not int or current["revision"]!=args["expected_revision"] or current["epoch"]!=args["expected_epoch"]:
                raise ValueError("Stale recovery ownership binding")
            record={"state":"pending","digest":digest,"task_key":key,"request_id":args["request_id"],
                "receipt_sha256":receipt_hash,"original_digest":previous.get("digest"),"ownership":current}
            self.scheduler.write_record(path,record)
        if committed is None:
            # No SQLite receipt means its atomic scope mutation never committed.
            settled={**previous,"state":"rejected","error":"Uncommitted release explicitly reconciled; use a fresh request with current ownership", "reconciled_by":args["request_id"]}
            outcome="aborted_uncommitted"
        else:
            evidence=committed.get("evidence",{})
            release_id=evidence.get("post_deployment_release")
            if release_id:
                job=self.jobs.get(release_id)
                if not job or job.get("ownership_id")!=key or job.get("source_generation")!=committed["generation"]:
                    raise ValueError("Committed deployment release requires separate reconciliation")
                job["write_claim_release"]=evidence["deployment"];self._save(job)
            # Preserve newer source-generation and input bindings after the old release committed.
            item.update(ownership_epoch=current["epoch"],ownership_revision=current["revision"])
            if current["revision"]==committed["revision"]:item.pop("ownership_inputs_sha256",None)
            self._save_work()
            settled={**previous,"state":"done","result":committed,"reconciled_by":args["request_id"]}
            outcome="settled_committed"
        self.scheduler.write_record(original_path,settled)
        result={"status":outcome,"task_id":item["task_id"],"original_request_id":args["original_request_id"],
            "scope_mutation_performed":False,"ownership":record["ownership"],"release_receipt":committed}
        self.scheduler.write_record(path,{**record,"state":"done","result":result})
        self._start_next()
        return result

    def release_claims(self,request,args):
        """Release explicit write scopes; sealed execution retains only a bound promotion authority."""
        allowed={"action","task_id","scopes","reason","request_id","expected_revision","expected_epoch","commit","frozen_job_id"}
        if set(args)-allowed:raise ValueError("Unsupported release arguments")
        if not isinstance(args.get("reason"),str)or not 1<=len(args["reason"].encode())<=500:raise ValueError("Bounded release reason required")
        trusted=request["trusted"];workspace=request["workspace"]
        self._incoming_lease(trusted)
        item=self.scheduler.item(args,trusted,workspace);owner=self.scheduler.owner(trusted,workspace)
        path=self.scheduler.journal_path(owner,args.get("request_id"),"release-"+item["key"])
        digest=hashlib.sha256(canonical(args)).hexdigest()
        if path.is_symlink():raise PermissionError("Release request symlink")
        record=json.loads(path.read_text())if path.exists()else None
        if record and record["digest"]!=digest:raise ValueError("Request ID reused")
        if record and record["state"]=="rejected":raise ValueError(record["error"])
        if record and record["state"]=="done":return record["result"]
        if record and self.scheduler.pending(item["key"],except_path=path):raise ValueError("Release reconciliation in progress; finish its exact recovery request")
        token="release-"+hashlib.sha256(canonical([owner,item["key"],args.get("request_id")])).hexdigest()[:56]
        frozen=record.get("frozen") if record else None
        if not record:
            value=self.scheduler.ensure(item,trusted,workspace)
            if type(args.get("expected_revision")) is not int or type(args.get("expected_epoch")) is not int or value["revision"]!=args["expected_revision"] or value["epoch"]!=args["expected_epoch"]:raise scheduler_module.ownership.stale(value)
            active=[j for j in self.jobs.values()if j.get("ownership_id")==item["key"]and j["status"]in {"queued","running","interrupted","uncertain","needs_decision"}and not scheduler_module.unstarted_interruption(j)]
            if active:
                job_id=args.get("frozen_job_id")
                if len(active)!=1 or not isinstance(job_id,str) or active[0].get("job_id")!=job_id or item.get("job_id")!=job_id:
                    raise ValueError("Reconcile task execution before releasing claims")
                job=active[0];candidate=self.state/job_id/"candidate.tar"
                if job["status"] not in {"queued","running"} or job.get("effects_started") or not candidate.is_file() or self.scheduler_digest(candidate.read_bytes())!=job.get("inputs_sha256") or job.get("ownership_id")!=value["id"] or job.get("ownership_epoch")!=value["epoch"] or job.get("source_generation")!=value["generation"]:
                    raise ValueError("Exact frozen pre-effect execution required")
                scopes=args.get("scopes")
                if not isinstance(scopes,list) or not scopes or not set(scopes)<=set(value["scopes"]):
                    raise ValueError("Only held scopes can be released")
                protected=self.scheduler.components(item).scopes(job.get("changed_paths",[]))
                if any(scheduler_module.ownership.scope_overlap(a,b) for a in scopes for b in protected):raise ValueError("Retain affected source promotion reservations")
                frozen={"job_id":job_id,"inputs_sha256":job["inputs_sha256"],"generation":value["generation"],"released_scopes":sorted(scopes)}
            if self.scheduler.pending(item["key"]):raise ValueError("Scheduler transition requires recovery")
            record={"digest":digest,"state":"pending","task_key":item["key"],"request_id":args["request_id"],"frozen":frozen}
            self.scheduler.write_record(path,record)
        result=self.scheduler.store.receipt(token)
        if result is None:
            try:
                active=[j for j in self.jobs.values() if j.get("ownership_id")==item["key"] and j["status"] in {"queued","running","interrupted","uncertain","needs_decision"} and not scheduler_module.unstarted_interruption(j)]
                if active and frozen is None:raise ValueError("Reconcile task execution before releasing claims")
                deployed=self.jobs.get(item.get("job_id"),{})
                if frozen is not None:
                    result=self.scheduler.store.release_frozen_scopes(item["key"],owner,args["expected_revision"],args["expected_epoch"],args["scopes"],frozen,token)
                elif deployed.get("status")=="completed"and args.get("commit"):
                    evidence=self.scheduler.verified(item,{"job_id":deployed["job_id"],"commit":args.get("commit"),"acceptance":[{"check":"Healthy exact committed deployment","passed":True}]},deployment_only=True)
                    result=self.scheduler.store.release_deployed_scopes(item["key"],owner,args["expected_revision"],args["expected_epoch"],args.get("scopes"),evidence,token)
                else:
                    result=self.scheduler.store.release_scopes(item["key"],owner,args["expected_revision"],args["expected_epoch"],args.get("scopes"),args.get("reason"),token)
            except (ValueError,PermissionError) as error:
                self.scheduler.write_record(path,{**record,"state":"rejected","error":str(error)[:512]})
                raise
        current=self.scheduler.store.get(item["key"])
        if item.get("job_id") and current["evidence"].get("post_deployment_release")==item["job_id"]:
            deployed=self.jobs[item["job_id"]];deployed["write_claim_release"]=current["evidence"]["deployment"];self._save(deployed)
        item.update(ownership_epoch=current["epoch"],ownership_revision=current["revision"])
        item.pop("ownership_inputs_sha256",None);self._save_work()
        self.scheduler.notify_waiters(item["task_id"],args.get("scopes"),args.get("reason"))
        self.scheduler.write_record(path,{**record,"state":"done","result":result})
        self._start_next()
        return result


    def successor_task(self,request,args):
        """Import a terminal frozen proposal through normal checked writes; never replay deployment."""
        required={"action","task_id","source_job_id","request_id","expected_inputs_sha256"}
        trusted=request["trusted"];workspace=request["workspace"]
        if set(args)-{"transfer_claims"}!=required or type(args.get("transfer_claims",False))is not bool or not trusted.get("local_caller"):
            raise PermissionError("Exact operator successor request required")
        self._incoming_lease(trusted)
        item=self.scheduler.item(args,trusted,workspace)
        owner=self.scheduler.owner(trusted,workspace)
        path=self.scheduler.journal_path(owner,args["request_id"],"successor-"+item["key"])
        digest=hashlib.sha256(canonical(args)).hexdigest()
        if path.is_symlink():raise PermissionError("Successor receipt symlink")
        if path.exists():
            record=json.loads(path.read_text())
            if record["digest"]!=digest:raise ValueError("Successor request ID reused")
            if record["state"]=="done":return record["result"]
        else:
            job=self.jobs.get(args["source_job_id"],{})
            if not job or not self._owned(job,trusted,workspace):raise PermissionError("Owned frozen source job required")
            previous=self.scheduler.item({"task_id":job.get("task_id")},trusted,workspace)
            if previous["key"]==item["key"]:raise ValueError("Distinct successor task required")
            if previous.get("job_id")!=job.get("job_id") or previous.get("status")!="closed" or previous.get("mode")!="isolated":
                raise ValueError("Latest closed isolated proposal required")
            if job.get("status")not in {"failed","cancelled","interrupted","stale"} or job.get("effects_started") or job.get("batch_parent") or job.get("batch_members"):
                raise ValueError("Reconcile effects before importing a terminal preactivation proposal")
            if any(j.get("task_id")==previous["task_id"] and j.get("user_id")==previous["user_id"] and j.get("workspace")==workspace and j.get("status")in {"queued","running","uncertain","needs_decision"} for j in self.jobs.values()):
                raise ValueError("Source task has unresolved execution")
            held=self.scheduler.store.get(previous["key"])
            if held["generation"]!=job.get("source_generation"):raise ValueError("Frozen ownership generation changed")
            if held["requested"]or(held["scopes"]and not args.get("transfer_claims")):raise ValueError("Yield original reservations through release_claims before successor import")
            if self.scheduler.pending(previous["key"]) or self.scheduler.pending(item["key"]):raise ValueError("Scheduler transition requires recovery")
            if item.get("status")!="open" or item.get("mode")!="isolated" or item.get("successor"):
                raise ValueError("Fresh open isolated successor required")
            tree=Path(item["workspace_path"]).parent
            snapshot=release.snapshot(tree,TASK_CONTEXT,context_digest)
            baseline=(tree/"baseline.tar").read_bytes()
            if context_digest(snapshot)[0]!=args["expected_inputs_sha256"] or context_digest(snapshot)[0]!=context_digest(baseline)[0]:
                raise ValueError("Unchanged empty successor and exact input binding required")
            live=self._current_release_blob()
            current=release.entries(snapshot,context_digest);published=self._with_checkout_live(release.entries(live,context_digest))
            if {p:v for p,v in current.items() if not release.inspection_path(p)}!=published:
                raise ValueError("Successor baseline is stale; begin a fresh task")
            source_tree=Path(previous["workspace_path"]).parent
            frozen=(self.state/job["job_id"]/"task.tar").read_bytes()
            if context_digest(release.snapshot(source_tree,TASK_CONTEXT,context_digest))[0]!=context_digest(frozen)[0]:
                raise ValueError("Frozen proposal changed")
            source_base=(source_tree/"baseline.tar").read_bytes()
            if context_digest(source_base)[0]!=previous["base_inputs_sha256"]:raise ValueError("Original source baseline changed")
            merged,changed=release.candidate(source_base,frozen,live,context_digest)
            patch=checked_git_modes(release.proposal_patch(snapshot,merged,context_digest))
            if not patch:raise ValueError("Proposal already present in current release")
            record={"state":"prepared","digest":digest,"source_job_id":job["job_id"],
                "source_task_id":previous["task_id"],"source_task_key":previous["key"],
                "source_summary":previous["summary"],"source_generation":job.get("source_generation"),
                "source_sha256":context_digest(frozen)[0],"baseline_sha256":context_digest(live)[0],
                "changed_paths":changed,"patch":patch,"request_id":args["request_id"]}
            if args.get("transfer_claims")and held["scopes"]:
                target=self.scheduler.ensure(item,trusted,workspace)
                if target["state"]!="waiting"or target["scopes"]or target["requested"]:raise ValueError("Empty unreserved successor required for claim transfer")
                allowed=set(self.scheduler.components(item).scopes(changed))
                if not set(held["scopes"])<=allowed:raise ValueError("Yield unrelated original reservations before successor transfer")
                record["claim_transfer"]={"task":held["id"],"owner":held["owner"],"revision":held["revision"],"epoch":held["epoch"],
                    "target":target["id"],"new_owner":target["owner"],"request":"successor-"+hashlib.sha256(canonical([owner,item["key"],args["request_id"]])).hexdigest()[:48],"scopes":held["scopes"]}
            self.scheduler.write_record(path,record)
        # Preparation alone grants no future authority over a proposal that has since resumed.
        if args["request_id"] not in item.get("applies",{}):
            previous=self.work[record["source_task_key"]];job=self.jobs[record["source_job_id"]]
            state=self.scheduler.store.get(previous["key"])
            if previous.get("job_id")!=job["job_id"] or previous.get("status")!="closed" or job.get("effects_started") or job.get("status")not in {"failed","cancelled","interrupted","stale"}:
                raise ValueError("Successor source resumed; reconcile before importing")
            transfer=record.get("claim_transfer")
            moved=self.scheduler.store.receipt(transfer["request"])if transfer else None
            if state["generation"]!=record["source_generation"]or state["requested"]:
                raise ValueError("Successor source ownership changed")
            if transfer:
                if moved:
                    if state["state"]!="abandoned"or state["epoch"]!=transfer["epoch"]+1 or state["scopes"]or state["evidence"].get("transfer_to")!=item["key"]:
                        raise ValueError("Successor transfer source fence changed")
                elif state["revision"]!=transfer["revision"]or state["epoch"]!=transfer["epoch"]or state["scopes"]!=transfer["scopes"]:
                    raise ValueError("Successor source ownership changed")
            elif state["scopes"]:raise ValueError("Successor source ownership changed")
            if any(j.get("task_id")==previous["task_id"] and j.get("user_id")==previous["user_id"] and j.get("workspace")==workspace and j.get("status")in {"queued","running","uncertain","needs_decision"} for j in self.jobs.values()):
                raise ValueError("Successor source has unresolved execution")
            if self.scheduler_digest(self.scheduler_task_snapshot(Path(previous["workspace_path"]).parent))!=record["source_sha256"]:
                raise ValueError("Successor source bytes changed")
            if transfer:
                # Stable SQLite receipt makes a crash after the atomic transfer recoverable.
                if moved is None:
                    moved=self.scheduler.store.transfer(**{k:v for k,v in transfer.items()if k!="scopes"})
                target=self.scheduler.store.get(item["key"])
                if target["epoch"]!=moved["task"]["epoch"]or not set(transfer["scopes"])<=set(target["scopes"]):raise ValueError("Successor destination ownership changed")
                item.update(ownership_epoch=target["epoch"],ownership_revision=target["revision"],source_generation=target["generation"])
                self._save_work()
        # A saved checked-apply receipt settles an interrupted response without a second edit.
        result=self.handle({**request,"name":"v3_source_apply","arguments":{
            "task_id":item["task_id"],"request_id":args["request_id"],
            "expected_inputs_sha256":args["expected_inputs_sha256"],"patch":record["patch"]}})
        if result.get("status")!="success":
            return {"status":"requires_reconciliation","source_apply":result,"source_job_id":record["source_job_id"]}
        provenance={k:v for k,v in record.items() if k not in {"state","digest","patch","claim_transfer"}}
        if record.get("claim_transfer"):provenance["claim_transfer_receipt"]=record["claim_transfer"]["request"]
        item["successor"]=provenance
        original=self.work[record["source_task_key"]]
        if item["key"] not in original.setdefault("successor_tasks",[]):original["successor_tasks"].append(item["key"])
        self._save_work()
        result={"status":"imported","task_id":item["task_id"],"provenance":provenance,
            "source_apply":result,"artifact_reuse":"requires_exact_input_verification","publication_required":True}
        self.scheduler.write_record(path,{**record,"state":"done","result":result})
        return result

    def unified_build(self, request, args):
        action = args.get("action")
        if action=="reconcile_release":return self.reconcile_release(request,args)
        # A reconcile naming a resource phase (README "Waiting for phase_recovery") is the scheduler's
        # orphan-phase cleanup; any other reconcile settles an uncertain release.
        if action=="reconcile" and "phase_id" not in args:return self._session_reconcile(args,request["trusted"],request["workspace"])
        if action=="rebuild_checkout":return self._rebuild_checkout_session(args,request["trusted"],request["workspace"])
        if action=="successor_task":return self.successor_task(request,args)
        if action=="ui_waivers":return self.set_ui_waivers(args,request["trusted"],request["workspace"])
        if action=="accept_ui_failure":
            if set(args)-{"action","job_id","paths","reason","broker_id","task_id","request_id"}:
                raise ValueError("accept_ui_failure takes job_id, paths (exactly the failing UI test files) and reason")
            # Notices print the files without the archive's v3/ prefix; accept either spelling.
            paths=[p if not isinstance(p,str) or p.startswith("v3/") else "v3/"+p for p in args.get("paths") or []]
            return self._accept_ui_failure({"job_id":args.get("job_id"),"accept_ui_failure":paths,"reason":args.get("reason")},
                                           request["trusted"],request["workspace"],agent=True)
        if action=="release_claims":return self.release_claims(request,args)
        if action=="maintenance":
            # Administrators drain or resume the broker like the local operator; mode is status, drain or resume.
            if set(args)-{"action","mode","task_id","request_id"}:raise ValueError("maintenance takes mode and optional task_id")
            return self.handle({**request,"name":"build_service_maintenance","arguments":{"action":args.get("mode","status"),**({"task_id":args["task_id"]}if "task_id"in args else{})}})
        if action=="reload_resource_policy":return self.reload_resource_policy(args,request["trusted"])
        if action=="reload_memory_policy":return self.reload_memory_policy(args,request["trusted"])
        if action in self.scheduler.actions:return self.scheduler.handle(args,request["trusted"],request["workspace"])
        allowed = {"action", "task_id", "summary", "expected_inputs_sha256", "sync_decision",
            "expected_sync_digest", "offset", "detail", "focus", "job_id", "request_id", "reconcile", "check", "timeout_seconds", "compiler_memory_cap", "package_memory_cap", "test_filter", "feature_profile", "ui_tests", "expected_paths", "expected_operation", "source", "paths", "if_checked", "intent", "criterion", "evidence", "checks", "requests", "part"}
        if action in ("abandon", "suspend", "reconcile", "take_over"):
            allowed |= {"task_key", "reason"}
        if "paths" in args and action != "begin":
            raise ValueError("paths is accepted only by begin; use reserve for claims")
        if set(args) - allowed:
            raise ValueError("unsupported build_work argument for action %s: %s" % (action, ", ".join(sorted(map(str, set(args) - allowed)))))
        def call(tool, arguments):
            return self.handle({**request, "name": tool, "arguments": arguments})
        if action == "status" and args.get("job_id"):
            # focus (engine Scout) on a log read: the whole log rides along for Scout to narrow.
            result = call("v3_worker_job", {"job_id": args["job_id"],
                **{key: args[key] for key in ("detail", "offset") if key in args},
                **({"whole_log": True} if args.get("focus") and args.get("detail") == "log" else {})})
            # In-app agents are woken by the job's end notice; without saying so here they poll.
            with self.lock:
                hold = self._queue_hold(args["job_id"]) if result.get("status") == "queued" else None
            if hold is not None:
                # Waiting on its end notice would never end: nothing starts until the hold is reconciled.
                result = {**result, "queue_held_by": hold, "next": "This job cannot start: the whole queue is held by "
                    "uncertain release %s (task %s, session %s). %s. As an administrator, read maintenance status "
                    "(held_by.serving) and reconcile it; otherwise tell the user an administrator must."
                    % (hold["job_id"], hold["task_id"], hold["session"], hold["next"])}
            elif not request["trusted"].get("local_caller") and result.get("status") in ("queued", "running"):
                result = {**result, "next": "This job is still %s. Do not poll status again: a job this chat started "
                    "or waits on posts its end notice here by itself, so end your turn or do other work. Only for "
                    "a job this chat is not following, call action=wait with this job_id once." % result["status"]}
            return agent_job_view(result) if "detail" not in args else result
        if action == "check":
            return call("v3_cargo_task", {"task_id": args.get("task_id"),
                "task": args.get("check", "check"), "expected_inputs_sha256": args.get("expected_inputs_sha256"),
                "timeout_seconds": args.get("timeout_seconds", 600),**({"request_id":args["request_id"]}if "request_id"in args else{}),**({"compiler_memory_cap":args["compiler_memory_cap"]}if "compiler_memory_cap"in args else{}),**({"test_filter":args["test_filter"]}if "test_filter"in args else{}),**({"feature_profile":args["feature_profile"]}if "feature_profile"in args else{}),**({"ui_tests":args["ui_tests"]}if "ui_tests"in args else{}),**({"python_tests":args["python_tests"]}if "python_tests"in args else{}),**({"source":args["source"]}if "source"in args else{})})
        if action == "receipt":
            return call("v3_source_receipt", {"task_id": args.get("task_id"), "request_id": args.get("request_id")})
        if action == "review":
            status = call("v3_build_work", {"action": "status", "task_id": args.get("task_id")})
            if not status["own"]:
                raise ValueError("No open task of this session matches task_id " + str(args.get("task_id")) +
                                 ": review reads this session's own tasks. A task another session owns needs take_over first.")
            item = status["own"][0]
            if item["status"] != "open":
                # A completed release closes its task; review then reports what was released.
                record = None
                if item.get("job_id"):
                    job = call("v3_worker_job", {"job_id": item["job_id"]})
                    record = {key: job[key] for key in ("job_id", "operation", "status", "changed_paths", "inputs_sha256",
                        "finished_at", "failing_tests", "failure_line") if key in job}
                return {**item, "release": record,
                        "note": "task closed by its release; cite the release job_id (no source receipt applies)"}
            folder = Path(item["workspace_path"]).parent
            baseline = release.entries((folder / "baseline.tar").read_bytes(), context_digest)
            current = release.entries(release.snapshot(folder, TASK_CONTEXT, context_digest), context_digest)
            paths = [path for path in sorted(set(baseline) | set(current))
                if release.source_differs(baseline.get(path), current.get(path)) and not release.inspection_path(path)]
            # The digest finish needs and per-file counts come first, then a bounded diff, so a
            # truncated result still carries what the release call requires.
            files, patches, size, cut = [], [], 0, False
            # The diff gets what the rest of the result leaves of REVIEW_RESULT_BYTES, so a task with many
            # files still fits the tool budget (issue 320).
            rest = len(json.dumps({**item, "paths": paths[:64],
                "files": [{"path": p, "added": 0, "removed": 0} for p in paths[:64]]}, default=str))
            budget = max(0, min(REVIEW_DIFF_BYTES, REVIEW_RESULT_BYTES - rest))
            for path in paths:
                old = baseline.get(path, (0, b""))[1].decode("utf-8", "replace")
                new = current.get(path, (0, b""))[1].decode("utf-8", "replace")
                # A content diff alone shows nothing for an added or deleted empty file.
                header = f"diff --git a/{path} b/{path}\n"
                if path not in current:
                    header += f"deleted file mode 100{baseline[path][0]:o}\n"
                elif path not in baseline:
                    header += f"new file mode 100{current[path][0]:o}\n"
                lines = list(difflib.unified_diff(old.splitlines(True), new.splitlines(True),
                    fromfile="/dev/null" if path not in baseline else "a/" + path,
                    tofile="/dev/null" if path not in current else "b/" + path))
                body = [l for l in lines[2:] if not l.startswith("@@")]
                if len(files) < 64:
                    files.append({"path": path, "added": sum(l.startswith("+") for l in body),
                        "removed": sum(l.startswith("-") for l in body)})
                if len(lines) > REVIEW_FILE_LINES:
                    lines, cut = lines[:REVIEW_FILE_LINES] + [f"... {len(lines) - REVIEW_FILE_LINES} more diff lines in this file\n"], True
                patch = header + "".join(lines)
                cost = len(json.dumps(patch)) - 2  # counted as the result carries it, escapes included
                # Past the budget, later files still get their counts; only their diff is left out.
                if cut and size >= budget or size + cost > budget:
                    cut, size = True, budget
                    continue
                patches.append(patch); size += cost
            return {"expected_inputs_sha256": item.get("workspace_inputs_sha256") or item.get("inputs_sha256"), "files": files,
                "paths": paths[:64], "paths_truncated": len(paths) > 64, **item, "diff": "".join(patches),
                "diff_truncated": cut, "diff_note": "first %d lines per file, %d bytes in all; read a file for the rest"
                % (REVIEW_FILE_LINES, budget) if cut else None}
        forwarded = {k: v for k, v in args.items() if k not in
            {"job_id", "request_id", "check", "timeout_seconds", "detail"}}
        if action == "begin": forwarded["mode"] = "isolated"
        return call("v3_build_work", forwarded)

    performance_canonical = staticmethod(canonical)
    performance_scrub = staticmethod(scrub)

    def performance_snapshot(self, root):
        blob = release.snapshot(root, TASK_CONTEXT, context_digest)
        return blob, context_digest(blob)[0]

    def performance_extract(self, blob, destination):
        # Performance children receive application build inputs, never task
        # inspection database backups or the writable task tree.
        destination.mkdir(mode=0o700)
        with tarfile.open(fileobj=io.BytesIO(blob), mode="r:") as archive:
            for member in archive:
                name = member.name.removeprefix("./")
                if not any(name == p or name.startswith(p + "/") for p in CONTEXT):
                    continue
                if member.isdir():
                    (destination / name).mkdir(parents=True, exist_ok=True, mode=0o700)
                elif member.isfile():
                    target = destination / name
                    target.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
                    with target.open("xb") as output:
                        shutil.copyfileobj(archive.extractfile(member), output)
                    target.chmod(member.mode & 0o755)
                else:
                    raise ValueError("performance snapshot special file forbidden")

    def _release_plan(self,changed,current_changed,candidate,base_blob,trusted):
        """Select the release lane once for finish and preflight; reads only, no reservation."""
        # Broker files that already match the installed broker need no app build: the
        # task's other files pick the lane, so a broker+UI task publishes as ui_deploy.
        host_part=[p for p in current_changed if self.in_host_scope(p)]
        host_split=(bool(host_part)and any(not self.in_host_scope(p) for p in changed)
                    and self.host_source_only(host_part,candidate,trusted))
        all_changed=changed
        if host_split:changed=[p for p in changed if not self.in_host_scope(p)]
        package_changed=[path for path in changed if not hot_source_path(path) and (
            generic_package_path(path,candidate) or generic_package_path(path,base_blob))]
        docs_changed=any(path.startswith("v3/docs/")and path.endswith(".md")for path in changed)
        external_defaults_changed=any(path in {"v3/config/prompts.json","v3/config/tool-output-retention.json","v3/config/administration/native-tools.json"}for path in changed)
        # Live files are read from the checkout, so like external defaults they publish
        # without a core build only when installed compiler evidence excludes them.
        files=release.entries(candidate,context_digest);patterns=release.live_patterns(files)
        live_changed={path for path in changed if release.is_live(path,patterns)}
        core_inputs=set();docs_attested=False
        if package_changed or docs_changed or external_defaults_changed or live_changed or any(path.startswith(UI_SOURCE_PREFIXES)for path in changed):
            try:
                core_inputs=self.runner.core_compile_inputs()
                docs_attested=isinstance(core_inputs,set)and "v3/src/main.rs"in core_inputs
                if not isinstance(core_inputs,set):core_inputs=set()
            except (AttributeError,OSError,RuntimeError,ValueError,TimeoutError):
                core_inputs=set()
        # Ordinary notes are assets only when installed compiler evidence excludes them.
        ui_only = all((hot_source_path(path) or path in live_changed or (
            docs_attested and path.startswith("v3/docs/")and path.endswith(".md")) or (
            (generic_package_path(path,candidate) or generic_package_path(path,base_blob))
            and not native_package_migration(path,base_blob)))
            and path not in core_inputs and not path.startswith(("v3/crates/context-contracts/","v3/crates/background-contracts/","v3/crates/boot-contracts/","v3/crates/assets-contracts/","v3/crates/capability-contracts/","v3/crates/provider-contracts/"))for path in changed)
        if (package_changed or docs_changed or external_defaults_changed or live_changed)and not docs_attested:ui_only=False
        if CONFIG.get("scheduler",{}).get("concurrent_ui_preparation",False)and any(path.startswith(UI_SOURCE_PREFIXES)for path in changed)and not docs_attested:ui_only=False
        engine_changed=any(engine_component_source_path(path)for path in changed)
        if engine_changed and not self.runner.engine_hot_swappable():ui_only=False
        plugin_only=ui_only and not monitoring_component.only_paths(changed) and any(path.startswith(ABILITY_ROOTS) or generic_package_path(path,candidate) or generic_package_path(path,base_blob) or path.startswith("v3/config/") or path in live_changed or path=="v3/src/engine/tools/administrator-schemas.json" for path in changed)
        host_only = self.host_source_only(current_changed,candidate,trusted)
        operation="host_service_deploy" if host_only else "plugin_deploy" if plugin_only else "ui_deploy" if ui_only else "build_deploy"
        broker_paths=[p for p in current_changed if p.startswith("v3/build-service/")]
        refusal=None
        shared_ui=[]
        def malformed(path):
            try:json.loads(files[path][1]);return False
            except (KeyError,ValueError):return path in files
        # The fast lane skips the app's own validators; at least refuse unparseable JSON.
        broken=sorted(path for path in live_changed if path.endswith(".json")and malformed(path))
        if broken:
            refusal="Live JSON file does not parse: "+broken[0].removeprefix("v3/")
        leaked=sorted((path,found)for path in all_changed if path in files for found in [release.credential_finding(files[path][1])]if found)
        # Broker code the installer runs; docs beside it need no install.
        broker_code=[p for p in broker_paths if p.endswith(".py") or p.rsplit("/",1)[-1] in ("scheduler-defaults.json","ui-test.Dockerfile","compiler.Dockerfile")]
        if not host_only and not host_split and broker_code and not all(self.in_host_scope(p) for p in current_changed):
            # 12-18: a mixed release committed host.py without installing it, so the running broker never had it.
            refusal=("Broker code is not installed: this release would commit "+", ".join(p.removeprefix("v3/") for p in broker_code[:5])
                     +" while the old broker keeps running. "
                     +("Install this task tree while idle (lifecycle.py install --install-tree <task tree hash>), then finish again; the other files then release in their own lane."
                       if trusted.get("local_caller")else"Request host_admin broker_install with this task_id and the tree_hash that status and preflight return; once it is installed, finish again and the other files release in their own lane."))
        if not host_only and broker_paths and all(self.in_host_scope(p) for p in current_changed):
            # A build_deploy would rebuild unchanged app images and still not install the broker.
            refusal=("Broker-only change is not installed: build_deploy would rebuild app images and leave the old broker running. "
                     +self._install_mismatch(current_changed,candidate)
                     +("Install this task tree while idle (lifecycle.py install --install-tree <task tree hash>), then finish again to publish as host_service_deploy."
                       if trusted.get("local_caller")else"Request host_admin broker_install with this task_id and the tree_hash that status and preflight return; once it is installed, finish again to publish it as host_service_deploy."))
        if leaked:
            # Path, line and kind of match; matched bytes never enter receipts or replies.
            refusal=("Possible credentials in changed files: "+", ".join(f"{p.removeprefix('v3/')} line {line} ({kind})"for p,(line,kind)in leaked[:20])
                     +". Remove them; for a test fixture keep the value but avoid a credential-shaped literal (for example Rust concat!). Key prefixes (sk-, ghp_, AKIA) count only at the start of a word.")
        return {"operation":operation,"changed_paths":sorted(all_changed),"ui_only":ui_only,"plugin_only":plugin_only,"index_only":False,"host_only":host_only,
                "refusal":refusal,"broker_install_required":bool(broker_paths)and not host_only and not host_split,"shared_ui_paths":shared_ui}

    def _require_expected_plan(self,args,plan):
        """Refuse a finish whose broker-computed paths or lane differ from the caller's stated plan."""
        if plan.get("refusal"):raise ValueError(plan["refusal"])
        if "expected_paths" in args:
            paths=args["expected_paths"]
            if not isinstance(paths,list)or not 1<=len(paths)<=release.MAX_CHANGED_PATHS or any(not isinstance(p,str)or not 1<=len(p)<=512 for p in paths):raise ValueError("Bounded expected_paths list required")
            expected={p if p.startswith("v3/")else "v3/"+p for p in paths}
            if expected!=set(plan["changed_paths"]):
                raise ValueError("Release paths differ from expected_paths: unexpected "+json.dumps(sorted(set(plan["changed_paths"])-expected)[:16])+", missing "+json.dumps(sorted(expected-set(plan["changed_paths"]))[:16]))
        if "expected_operation" in args and args["expected_operation"]!=plan["operation"]:
            raise ValueError("Release operation "+plan["operation"]+" differs from expected_operation")

    def host_source_scope(self):
        """Broker modules and their docs/tests that the host-only lane may publish."""
        review_modules={"source_status.py","workspace.py","compiler.Dockerfile","ui_policy.py","monitoring_component.py","buildctl.py","engine_components.py","release.py","workspace_support.py","executor_worker.py","scheduler.py","ui_publication.py","resources.py","resource_control.py","executor.py","config.py","lifecycle.py","scheduler-defaults.json","docker_retention.py","docker_guard_dispatch.py","apt_prefetch.py","packaging_cache.py","image_reuse.py","install.py","reconfigure.py","operator_shell.py","host_helper.py","host_files.py","board_host.py","artifact_prune.py","supply_chain_scan.py","docs_index.py",
                        # 12-20: the sidekick program ships with the broker (installed beside it); a sidekick-only
                        # broker change was classified build_deploy and rebuilt app images (sidekick-checks-k).
                        "sidekick.py"}
        allowed={"v3/tests/test_broker_events.py","v3/tests/test_build_supply_chain.py","v3/tests/test_operator_identities.py","v3/tests/test_host_helper.py","v3/tests/test_host_files.py","v3/tests/test_build_source_status.py","v3/tests/test_admin_workspace.py","v3/tests/test_ui_policy.py","v3/tests/test_scheduler_monitoring.py","v3/tests/test_scheduler_executor.py","v3/tests/test_buildctl_wait.py","v3/tests/test_build_cache_retention.py","v3/tests/test_scheduler_docker_retention.py","v3/tests/test_admin_build_install.py"}|{"v3/build-service/"+n for n in review_modules}|{"v3/tests/test_build_ui_publication.py","v3/tests/test_scheduler_memory_limits.py","v3/tests/test_scheduler_resources.py","v3/tests/test_scheduler_ram_packaging.py","v3/tests/test_scheduler_package_cache.py","v3/tests/test_scheduler_image_reuse.py","v3/tests/test_broker_shared_ui.py","v3/tests/test_broker_ui_override.py","v3/tests/test_scheduler_broker.py","v3/tests/test_build_cancel.py"}|{"v3/build-service/host.py","v3/build-service/ownership.py","v3/build-service/README.md",
                 "v3/tests/test_build_service.py","v3/tests/test_scheduler_ownership.py","v3/tests/test_admin_build.py","v3/tests/test_docs_index.py",
                 "v3/tests/test_context_component_builds.py","v3/tests/test_engine_components.py","v3/tests/test_build_lifecycle_entry.py",
                 "v3/build-service/boot_host.py","v3/tests/test_boot_supervisor.py","v3/tests/test_boot_transport.py",
                 "v3/docs/boot-supervisor.md","v3/docs/engine-modularization.md","v3/docs/index.md",release.LIVE_MANIFEST}
        return review_modules,allowed

    # Whether the broker-only lane may publish this path: a listed broker file, or a top-level Python test module (never in app images).
    def in_host_scope(self,path):
        name=path.removeprefix("v3/tests/")
        return path in self.host_source_scope()[1] or (name!=path and "/" not in name and name.startswith("test_") and name.endswith(".py"))

    def _install_mismatch(self,changed,blob):
        """Which changed broker file the running broker does not carry, so a re-merge after broker_install is named (#230)."""
        try:files=release.entries(blob,context_digest)
        except (ValueError,tarfile.TarError):return ""
        for path in sorted(changed):
            name=path.removeprefix("v3/build-service/")
            if name==path or "/" in name or not name.endswith(".py") or path not in files:continue
            try:installed=(Path(CONFIG["service_dir"])/("bootstrap.py"if name=="install.py"else name)).read_bytes()
            except OSError:return "The running broker has no "+name+". "
            if installed!=files[path][1]:
                return ("The running broker's "+name+" differs from this task's (an edit or re-merge after broker_install changes the tree; install the current tree_hash again). ")
        return ""

    def host_source_only(self,changed,blob,trusted):
        # This operator path can publish only already-installed host code and its
        # own docs/tests and paired ownership classifier. Each changed executable
        # must match protected installation. Worker, policy and app changes still build.
        # An administrator session may use it too: the bytes it publishes were already
        # approved on Host Admin and health-tested by broker_install, so it adds no code.
        review_modules,allowed=self.host_source_scope()
        if not self.administrator(trusted) or not changed or not all(self.in_host_scope(p) for p in changed):return False
        try:files=release.entries(blob,context_digest)
        except (ValueError,tarfile.TarError):return False
        selected=sorted(n for n in review_modules if "v3/build-service/"+n in changed)+["host.py"]+[name for name in ("ownership.py","boot_host.py")if "v3/build-service/"+name in changed]
        for name in selected:
            path=Path(CONFIG["service_dir"])/("bootstrap.py"if name=="install.py"else name)
            # A module never installed yet is not "already installed": take the full path.
            try:fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
            except FileNotFoundError:return False
            try:
                meta=os.fstat(fd)
                if not stat.S_ISREG(meta.st_mode)or meta.st_uid!=0 or meta.st_mode&0o022 or meta.st_nlink!=1:raise PermissionError("Protected installed broker code required")
                with os.fdopen(fd,"rb",closefd=False)as stream:installed=stream.read(2*1024*1024+1)
                candidate=files.get("v3/build-service/"+name)
                if candidate is None or (candidate[1]!=installed and not self._stacked_carries(name,candidate[1],installed)):return False
            finally:os.close(fd)
        return True

    @staticmethod
    def _stacked_carries(name,candidate,installed):
        """A stacked install (lifecycle.stack) merged other open tasks' uncommitted bytes into an installed file, so it
        differs from this candidate. It still carries the candidate's change when applying that change (published ->
        candidate) to the installed bytes changes nothing: publishing it then adds no code the broker does not run."""
        scratch=None
        try:
            published=(Path(CONFIG["checkout_root"])/"build-service"/name).read_bytes()
            scratch=tempfile.mkdtemp(prefix="stacked-")
            paths=[os.path.join(scratch,n) for n in ("installed","published","candidate")]
            for path,body in zip(paths,(installed,published,candidate)):
                with open(path,"wb") as stream:stream.write(body)
            out=subprocess.run(["git","merge-file","-p","--quiet",*paths],capture_output=True,timeout=60)
            return out.returncode==0 and out.stdout==installed
        except Exception:return False  # noqa: BLE001 - unproven means not carried: the release is refused
        finally:
            # Plain unlinks: no stat-based tree removal (the check must not depend on more than writing three files).
            if scratch:
                for n in ("installed","published","candidate"):
                    try:os.unlink(os.path.join(scratch,n))
                    except OSError:pass
                try:os.rmdir(scratch)
                except OSError:pass

    def workspace_request(self,name,args,trusted,workspace):
        deadline,fingerprint=self._incoming_lease(trusted)
        if not isinstance(args,dict) or args.get("path","").startswith("/"):raise ValueError("Workspace-relative arguments required")
        if name not in {"v3_workspace_status","source_review"} and args.get("action") not in {"review","read"} and not self._maintenance_allowed(trusted,args):raise PermissionError("Build service drained")
        self.runner.ensure_workspace(workspace)
        base=Path(CONFIG["workspace_root"])/workspace
        if base.is_symlink() or not base.is_dir() or base.resolve().parent!=Path(CONFIG["workspace_root"]).resolve():raise ValueError("Owned session workspace unavailable")
        if base.stat().st_uid!=CONFIG["worker_uid"]:raise PermissionError("Workspace identity changed")
        with self.lock:
            if not (ASSET_ROOT/"current").exists():
                if self.active or self.active_ui:raise ValueError("Initial source publication waits for idle builds")
                blob=self.runner.snapshot()
                initial=str(uuid.uuid5(uuid.NAMESPACE_URL,CONFIG["instance"]+":"+context_digest(blob)[0]))
                self.runner.stage_assets(blob,initial);self.runner.activate_assets(initial)
            selected=(ASSET_ROOT/"current").resolve(strict=True)
        if selected.parent!=ASSET_ROOT/"releases":raise ValueError("Published source outside release namespace")
        job={"user_id":trusted["user_id"],"workspace":workspace,"lease_until":deadline,"access_fingerprint":fingerprint}
        key=uuid.uuid4().hex
        with self.lock:self.workspace_leases[key]=job
        try:
            image=self.runner.inspect(TARGETS[0])["Image"]
            result=self.runner.workspace_task(base,selected,image,name,args,job)
            self._lease(job)
            return result
        finally:
            with self.lock:self.workspace_leases.pop(key,None)

    def finish_retry_registration(self,request,args,job):
        """Recover the preparation-to-queue boundary without replaying compilation or publication."""
        trusted=request["trusted"];workspace=request["workspace"]
        deadline,fingerprint=self._incoming_lease(trusted)
        item=self.scheduler.item(args,trusted,workspace);state=self.scheduler.store.get(item["key"])
        if not self._owned(job,trusted,workspace)or job.get("ownership_id")!=item["key"]or job.get("retry_of")!=args["job_id"]:
            raise PermissionError("Retry preparation owner changed")
        if job.get("access_fingerprint")!=fingerprint or job.get("revoked") or self._maintenance()["drained"]:
            raise PermissionError("Retry preparation authority changed or broker drained")
        if item.get("status")!="closed"or item.get("job_id")not in {job["retry_of"],job["job_id"]}or state["generation"]!=job["source_generation"]or state["epoch"]!=job["ownership_epoch"]or state["state"]!="owned":
            raise ValueError("Retry preparation source ownership changed")
        self.scheduler.store.assert_owned(item["key"],self.scheduler.owner(trusted,workspace),state["epoch"],self.scheduler.components(item).scopes(job["changed_paths"]))
        private=release.snapshot(Path(item["workspace_path"]).parent,TASK_CONTEXT,context_digest)
        if context_digest(private)[0]!=item.get("inputs_sha256"):raise ValueError("Frozen task changed during retry preparation")
        prior=self.jobs.get(job["retry_of"],{})
        if prior.get("status")!="failed"or prior.get("effects_started"):raise ValueError("Original retry outcome changed")
        if any(j.get("ownership_id")==item["key"]and j.get("job_id")!=job["job_id"]and j.get("status")in {"queued","running","needs_decision","uncertain","interrupted"}for j in self.jobs.values()):
            raise ValueError("Reconcile other task execution before admitting prepared retry")
        # Revalidate copied archives on every recovery; compiler/image evidence is checked again in execution.
        proof=image_reuse_module.prepare_retry_archives(self.state,self.work_dir,job["job_id"],self.state/job["retry_of"],
            job["body_digest"],self.scheduler.write_record,recover_legacy=args.get("recover_preparation",False))
        if proof!=job.get("retry_preparation"):raise ValueError("Retry preparation receipt changed")
        item.update(job_id=job["job_id"],finished_at=time.time());self._save_work()
        job.update(status="queued",phase="waiting",lease_until=max(deadline,time.time()+4*3600))
        self._save(job);self.jobs[job["job_id"]]=job;self.requests[job["request_key"]]=job["job_id"]
        self._start_next()
        return self._view(job)

    def retry_verified_failed_release(self,request,args):
        """Queue a new attempt while preserving the failed job and its exact evidence."""
        allowed={"action","task_id","job_id","request_id","expected_revision","expected_epoch","sync_decision","expected_sync_digest","rebuild_if_stale","lineage_job_id","recover_preparation"}
        if (set(args)-allowed or not {"action","task_id","job_id","request_id","expected_revision","expected_epoch"}<=set(args)
                or type(args.get("recover_preparation",False)) is not bool
                or type(args.get("rebuild_if_stale",False)) is not bool
                or ("lineage_job_id" in args and (not isinstance(args["lineage_job_id"],str) or not re.fullmatch(r"[0-9a-f-]{36}",args["lineage_job_id"])))
                or not self.administrator(request["trusted"])):
            raise PermissionError("Exact administrator retry request required")
        trusted=request["trusted"];workspace=request["workspace"];owner=self.scheduler.owner(trusted,workspace)
        self.scheduler.journal_path(owner,args["request_id"],"failed-image-retry")
        packaging_only=args["action"]=="retry_packaging_release"
        request_key=("packaging-retry-" if packaging_only else "failed-image-retry-")+hashlib.sha256(canonical([owner,args["task_id"],args["job_id"],args["request_id"]])).hexdigest()
        with self.lock:
            prior=self.jobs.get(args["job_id"])
            existing=next((row for row in self.jobs.values()if row.get("request_key")==request_key),None)
            identity=str(uuid.uuid5(uuid.NAMESPACE_URL,request_key))
            durable=self.state/(identity+".json");loaded_from_disk=False
            if existing is None and (durable.exists()or durable.is_symlink()):
                fd=os.open(durable,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
                try:
                    meta=os.fstat(fd)
                    if not stat.S_ISREG(meta.st_mode)or meta.st_nlink!=1 or meta.st_size>4*1024*1024:raise ValueError("Invalid durable retry receipt")
                    with os.fdopen(fd,"rb",closefd=False)as stream:existing=json.loads(stream.read(4*1024*1024+1));loaded_from_disk=True
                finally:os.close(fd)
            if existing:
                if existing.get("request_key")!=request_key or existing.get("job_id")!=identity or existing["body_digest"]!=hashlib.sha256(canonical(args)).hexdigest():raise ValueError("Retry request ID reused with changed input")
                if existing.get("status")=="preparing_retry"or(loaded_from_disk and existing.get("status")=="queued"and not existing.get("effects_started")):return self.finish_retry_registration(request,args,existing)
                return self._view(existing)
            item=self.scheduler.item(args,trusted,workspace)
            state=self.scheduler.ensure(item,trusted,workspace)
            if item.get("status")!="closed" or item.get("job_id")!=args["job_id"] or not prior or not self._owned(prior,trusted,workspace):
                raise ValueError("Owned failed release and closed task required")
            if state["revision"]!=args["expected_revision"] or state["epoch"]!=args["expected_epoch"] or state["state"]!="owned":
                raise ValueError("Recover and reserve the current task generation first")
            if state["generation"]!=prior.get("source_generation"):
                raise ValueError("Task source generation changed after image build")
            scopes=self.scheduler.components(item).scopes(prior.get("changed_paths",()))
            self.scheduler.store.assert_owned(item["key"],owner,state["epoch"],scopes)
            if prior.get("status")!="failed" or prior.get("effects_started") or prior.get("operation")!="build_deploy":
                raise ValueError("Only failed pre-activation image jobs may be retried")
            if not self.package_cache.enabled:raise ValueError("Verified dependency cache is not enabled")
            deadline,fingerprint=self._incoming_lease(trusted)
            old_folder=self.state/prior["job_id"]
            candidate=(old_folder/"candidate.tar").read_bytes()
            if context_digest(candidate)[0]!=prior["inputs_sha256"]:
                raise ValueError("Failed candidate changed")
            private_source=release.snapshot(Path(item["workspace_path"]).parent,TASK_CONTEXT,context_digest)
            if context_digest(private_source)[0]!=item["inputs_sha256"]:
                raise ValueError("Original task snapshot changed")
            live=self._current_release_blob()
            merged,changed=release.candidate((old_folder/"base.tar").read_bytes(),(old_folder/"task.tar").read_bytes(),live,context_digest)
            report=self._sync_report(live,merged,changed)
            if report["total"] and (args.get("sync_decision")!="proceed" or args.get("expected_sync_digest")!=report["digest"]):
                return {"status":"needs_decision","synchronization":report}
            if args.get("sync_decision") not in (None,"proceed"):
                raise ValueError("Only an exact proceed decision may retry")
        # A disk/admission failure after a requested cached rebuild has no image
        # pair of its own. It may continue only through an explicit, verified
        # predecessor lineage; the new attempt still rebuilds its exact candidate.
        lineage=None;packaging_resume=None
        if packaging_only:
            if context_digest(merged)[0]!=prior["inputs_sha256"]:
                return {"status":"needs_rebuild","reason":"Current release changes the frozen source; packaging-only retry cannot reuse this compiler certificate","merged_inputs_sha256":context_digest(merged)[0]}
            packaging_resume=image_reuse_module.packaging_checkpoint(self.runner,prior,candidate)
            mode="packaging_resume"
        elif prior.get("retry_mode")=="cached_rebuild" and not prior.get("images") and not prior.get("legacy_image_proof"):
            lineage=image_reuse_module.cached_rebuild_lineage(prior,self.jobs,args.get("lineage_job_id"))
            mode="cached_rebuild"
        else:
            # The merge may change source without changing this task's own files.
            # Reuse only exact-bound images; a fresh cached build requires opt-in.
            mode=image_reuse_module.failed_retry_mode(prior,context_digest(merged)[0],args.get("rebuild_if_stale",False))
        if mode=="needs_rebuild":
            return {"status":"needs_rebuild","reason":"Merged source differs from retained image binding; request rebuild_if_stale to compile and package with verified cache",
                    "merged_inputs_sha256":context_digest(merged)[0]}
        if mode=="packaging_resume":
            self.package_cache.ready(candidate)
            proof=None
        elif mode in {"cached_rebuild","fresh_rebuild"}:
            if lineage is not None:
                inherited=lineage["legacy_image_proof"]
                source=self.jobs.get(inherited["source_job_id"])
                if source is None:raise ValueError("Verified lineage source unavailable")
                source_blob=(self.state/source["job_id"]/"candidate.tar").read_bytes()
                verified=image_reuse_module.legacy_pair(self.runner,source,source_blob)
                if verified!=inherited:raise ValueError("Verified lineage evidence changed")
            self.package_cache.ready(merged)
            proof=None
        elif mode=="reuse":
            self.package_cache.ready(candidate)
            proof=image_reuse_module.legacy_pair(self.runner,prior,candidate)
        else:
            inherited=prior["legacy_image_proof"]
            original=self.jobs.get(inherited["source_job_id"])
            if original is None:raise ValueError("Original image job unavailable")
            original_blob=(self.state/original["job_id"]/"candidate.tar").read_bytes()
            self.package_cache.ready(candidate)
            proof=image_reuse_module.legacy_pair(self.runner,original,original_blob)
            if proof!=inherited:raise ValueError("Inherited image evidence changed")
        with self.lock:
            state=self.scheduler.store.get(item["key"])
            if item.get("job_id")!=prior["job_id"] or state["revision"]!=args["expected_revision"] or state["epoch"]!=args["expected_epoch"] or state["state"]!="owned":
                raise ValueError("Ownership changed during image verification")
            self.scheduler.store.assert_owned(item["key"],owner,state["epoch"],scopes)
            if self._maintenance()["drained"]:raise ValueError("Maintenance drain prevents release retry")
            identity=str(uuid.uuid5(uuid.NAMESPACE_URL,request_key))
            folder=self.state/identity
            preparation=image_reuse_module.prepare_retry_archives(self.state,self.work_dir,identity,old_folder,
                hashlib.sha256(canonical(args)).hexdigest(),self.scheduler.write_record,recover_legacy=args.get("recover_preparation",False))
            job={"job_id":identity,"request_key":request_key,"body_digest":hashlib.sha256(canonical(args)).hexdigest(),
                 "user_id":trusted["user_id"],"workspace":workspace,"task_id":item["task_id"],"operation":"build_deploy",
                 "isolated":True,"status":"preparing_retry","phase":"retry_prepared","created_at":time.time(),
                 "retry_of":prior["job_id"],"retry_preparation":preparation,
                 "inputs_sha256":prior["inputs_sha256"],"base_inputs_sha256":prior["base_inputs_sha256"],
                 "changed_paths":prior["changed_paths"],"release_root":prior["release_root"],
                 "publication_policy_version":prior.get("publication_policy_version",0),
                 "compiler_memory_cap":prior.get("compiler_memory_cap"),"package_memory_cap":prior.get("package_memory_cap"),
                 "images":{},"log":"","tool_name":"build_work","lease_until":max(deadline,time.time()+4*3600),
                 "access_fingerprint":fingerprint,"revoked":False,
                 "ownership_id":item["key"],"ownership_epoch":state["epoch"],"source_generation":state["generation"],
                 "synchronization":report,"legacy_image_proof":proof,"retry_mode":mode,"cached_rebuild_lineage":lineage,"packaging_resume":packaging_resume}
            if args.get("sync_decision")=="proceed":job["sync_ack_digest"]=report["digest"]
            # A durable, non-executable receipt precedes the task linkage and queue admission.
            self._save(job)
            return self.finish_retry_registration(request,args,job)

    def prepare_dependency_cache(self,request,args):
        """Operator schedules pinned runtime dependency preparation before an application build."""
        # Administrator agents may prepare too (security spec BUILD-6, TOOL-3): it changes only
        # broker-held images, never the host or a live container.
        if set(args)-{"action","task_id","request_id","refresh","candidate_job"} or not {"action","task_id","request_id"}<=set(args) or not self.administrator(request["trusted"]) or type(args.get("refresh",False))is not bool:
            raise PermissionError("Bounded administrator cache preparation required")
        trusted=request["trusted"];workspace=request["workspace"];owner=self.scheduler.owner(trusted,workspace)
        self.scheduler.journal_path(owner,args["request_id"],"dependency-cache")
        request_key="dependency-cache-"+hashlib.sha256(canonical([owner,args["task_id"],args["request_id"],args.get("refresh",False)])).hexdigest()
        with self.lock:
            deadline,fingerprint=self._incoming_lease(trusted)
            item=self.scheduler.item(args,trusted,workspace)
            previous=next((j for j in self.jobs.values()if j.get("request_key")==request_key),None)
            if previous:return self._view(previous)
            if item["status"]!="open" or not self.resources.enabled:raise ValueError("Open owned task and enforced resource admission required")
            state=self.scheduler.ensure(item,trusted,workspace)
            # The cache's own BuildKit lock serializes preparations, so no source claim is needed:
            # only this caller's current ownership of the task, claimed or still waiting.
            held=self.scheduler.store.get(item["key"])
            if held["owner"]!=owner or held["epoch"]!=item["ownership_epoch"]or held["state"]not in {"waiting","owned","validating"}:
                raise PermissionError("Active matching ownership of this task required")
            if self._maintenance()["drained"]:raise ValueError("Broker maintenance drain prevents cache preparation")
            if any(j.get("claim_free")is True and j["status"]=="running"for j in self.jobs.values()):
                raise ValueError("A dependency preparation is already running; wait for it, then retry the release")
            blob=self._current_release_blob()
            if "candidate_job" in args:
                # A release that changes the Dockerfile's pinned bases cannot build until they
                # exist, and preparing from the deployed release would prepare the old ones:
                # prepare from this task's own failed candidate, exactly as it was sealed.
                candidate=self.jobs.get(args["candidate_job"])
                if not candidate or candidate.get("task_id")!=item["task_id"] or candidate.get("operation")!="build_deploy" or candidate.get("status")!="failed":
                    raise ValueError("Failed build candidate of this task required")
                path=self.state/candidate["job_id"]/"candidate.tar"
                if path.is_symlink() or not path.is_file():raise ValueError("Sealed build candidate unavailable")
                blob=path.read_bytes()
                if context_digest(blob)[0]!=candidate["inputs_sha256"]:raise ValueError("Build candidate changed")
            if args.get("refresh",False)and not trusted.get("local_caller")and self.package_cache.fresh(blob,86400):
                raise ValueError("Runtime dependency bases are under a day old; a forced refresh is limited to one a day")
            identity=str(uuid.uuid4());event=threading.Event()
            job={"job_id":identity,"task_id":item["task_id"],"request_key":request_key,"user_id":trusted["user_id"],"workspace":workspace,
                 "operation":"check","status":"running","phase":"preparing_dependency_cache","created_at":time.time(),"started_at":time.time(),
                 "lease_until":deadline,"access_fingerprint":fingerprint,"ownership_id":item["key"],"ownership_epoch":state["epoch"],"source_generation":state["generation"],
                 "inputs_sha256":context_digest(blob)[0],"images":{},"log":"","phase_history":[],"summary":"Prepare pinned runtime dependencies",
                 "rust_tests":{"status":"not_required"},"dependency_refresh":args.get("refresh",False),"claim_free":True}
            self.jobs[identity]=job;self.active_jobs.add(identity);self.active=next(iter(self.active_jobs))
            self.job_cancellations[identity]=event;self._save(job)
            self.pool.submit(self._prepare_dependency_cache_job,job,blob,event)
            return self._view(job)

    def _prepare_dependency_cache_job(self,job,blob,event):
        self.runner.job_context.job=job;self.runner.job_context.event=event
        try:
            self._lease(job)
            job["compiler_runtime"]=self.runner.compiler_runtime(job,prepare=True)
            job["dependency_bases"]=self.package_cache.prewarm(job,blob,refresh=job["dependency_refresh"])
            self._lease(job)
            job["log"] = scrub(job.get("log", "") + self.package_cache.verify_consumption(job,blob), self.runner.secrets)
            self._lease(job)
            job.update(status="completed",phase="finished",reason="Pinned runtime bases and offline packaging consumption verified; application containers unchanged")
        except BaseException as error:
            job.update(status="cancelled"if isinstance(error,PermissionError)else"failed",phase="finished",reason=scrub(str(error),self.runner.secrets))
        finally:
            self.runner.job_context.job=None;self.runner.job_context.event=None
            with self.lock:
                job["finished_at"]=time.time();self._save(job);self.active_jobs.discard(job["job_id"])
                self.active=next(iter(self.active_jobs),None);self.job_cancellations.pop(job["job_id"],None)

    def provision_ui_test_runtime(self,request,args):
        """Create a durable operator check for the fixed ancillary browser runtime, never deploy it."""
        if set(args)!={"action","task_id","request_id"}or not request["trusted"].get("local_caller"):raise PermissionError("Operator UI test provisioning required")
        trusted=request["trusted"];workspace=request["workspace"]
        owner=self.scheduler.owner(trusted,workspace)
        # Reuse the normal journal's bounded identifier validation.
        self.scheduler.journal_path(owner,args["request_id"],"ui-test-runtime")
        request_key="ui-test-runtime-"+hashlib.sha256(canonical([owner,args["task_id"],args["request_id"]])).hexdigest()
        with self.deploy_lock:
            with self.lock:
                deadline,fingerprint=self._incoming_lease(trusted)
                item=self.scheduler.item(args,trusted,workspace)
                previous=next((j for j in self.jobs.values()if j.get("request_key")==request_key),None)
                if previous:return {"job_id":previous["job_id"],"status":previous["status"],"ui_test_runtime":previous.get("ui_test_runtime")}
                maintenance=self._maintenance()
                if not maintenance["drained"]or maintenance.get("task_id")!=item["task_id"]or self.active_jobs or any(j["status"]in {"queued","running","needs_decision"}for j in self.jobs.values())or not self.resources.enabled:
                    raise ValueError("Idle task-owned drain and enforced resource admission required")
                if item["status"]!="open":raise ValueError("Open broker task required")
                state=self.scheduler.ensure(item,trusted,workspace)
                self.scheduler.store.assert_owned(item["key"],owner,item["ownership_epoch"],["module:broker"])
                identity=str(uuid.uuid4());event=threading.Event()
                job={"job_id":identity,"task_id":item["task_id"],"request_key":request_key,"user_id":trusted["user_id"],"workspace":workspace,
                     "operation":"check","status":"running","phase":"preparing_ui_test_runtime","created_at":time.time(),"started_at":time.time(),
                     "lease_until":deadline,"access_fingerprint":fingerprint,"ownership_id":item["key"],"ownership_epoch":state["epoch"],"source_generation":state["generation"],
                     "inputs_sha256":hashlib.sha256((Path(CONFIG["service_dir"])/"ui-test.Dockerfile").read_bytes()).hexdigest(),"images":{},"log":"","phase_history":[],
                     "summary":"Provision isolated frontend test runtime","retain_ui_runtime":True,"package_memory_cap":4026531840,"rust_tests":{"status":"not_required"}}
                self.jobs[identity]=job;self.active_jobs.add(identity);self.active=next(iter(self.active_jobs));self.job_cancellations[identity]=event;self._save(job)
            self.runner.job_context.job=job;self.runner.job_context.event=event
            try:
                self._lease(job)
                job["ui_test_runtime"]=self.runner.prepare_ui_test_runtime(job)
                self._lease(job)
                job.update(status="completed",phase="finished",reason="Ancillary verification image prepared; application containers unchanged")
            except Exception as error:
                job.update(status="cancelled"if isinstance(error,PermissionError)else"failed",phase="finished",reason=scrub(str(error),self.runner.secrets))
            finally:
                self.runner.job_context.job=None;self.runner.job_context.event=None
                with self.lock:
                    job["finished_at"]=time.time();self._save(job);self.active_jobs.discard(identity);self.active=next(iter(self.active_jobs),None);self.job_cancellations.pop(identity,None)
            return {"job_id":identity,"status":job["status"],"ui_test_runtime":job.get("ui_test_runtime")}

    # Authorize explicit lossless partitioning during an idle task-owned maintenance drain.
    def reload_resource_policy(self,args,trusted):
        """Only the protected operator may adopt allowlisted CPU/memory policy."""
        if not trusted.get("local_caller")or set(args)!={"action","expected_policy_sha256","policy_sha256"}:raise PermissionError("Protected operator resource reload required")
        fresh=_config_module.load()
        if {k:v for k,v in fresh.items()if k!="scheduler"}!={k:v for k,v in CONFIG.items()if k!="scheduler"}or {k:v for k,v in fresh["scheduler"].items()if k not in _config_module.RESOURCE_KEYS|_config_module.LIVE_KEYS}!={k:v for k,v in CONFIG["scheduler"].items()if k not in _config_module.RESOURCE_KEYS|_config_module.LIVE_KEYS}:raise ValueError("Other installation changes require maintenance")
        if args["policy_sha256"]!=_config_module.resource_policy_digest(fresh["scheduler"]):raise ValueError("Protected resource policy changed")
        proof=self.runner.resource_request({"operation":"memory_policy"})
        if proof["sha256"]!=_config_module.memory_policy_digest(fresh["scheduler"])or proof["values"]!=_config_module.memory_policy(fresh["scheduler"]):raise ValueError("Broker/helper memory policy mismatch")
        result=self.resources.adopt_resource_policy(fresh["scheduler"],args["expected_policy_sha256"])
        CONFIG["scheduler"].update(_config_module.resource_policy(fresh["scheduler"]))
        return result

    def reload_memory_policy(self,args,trusted):
        """Adopt only protected memory fields after the root helper confirms the same policy."""
        if not trusted.get("local_caller")or set(args)!={"action","expected_policy_sha256","policy_sha256"}:raise PermissionError("Protected operator memory reload required")
        fresh=_config_module.load()
        if {k:v for k,v in fresh.items()if k!="scheduler"}!={k:v for k,v in CONFIG.items()if k!="scheduler"}or {k:v for k,v in fresh["scheduler"].items()if k not in _config_module.MEMORY_KEYS|_config_module.LIVE_KEYS}!={k:v for k,v in CONFIG["scheduler"].items()if k not in _config_module.MEMORY_KEYS|_config_module.LIVE_KEYS}:raise ValueError("Other installation changes require maintenance")
        expected=_config_module.memory_policy_digest(fresh["scheduler"])
        if args["policy_sha256"]!=expected:raise ValueError("Protected memory policy changed")
        proof=self.runner.resource_request({"operation":"memory_policy"})
        if proof["sha256"]!=expected or proof["values"]!=_config_module.memory_policy(fresh["scheduler"]):raise ValueError("Broker/helper memory policy mismatch")
        result=self.resources.adopt_memory_policy(fresh["scheduler"],args["expected_policy_sha256"])
        CONFIG["scheduler"].update(proof["values"])
        return result

    def cargo_request(self,args,trusted,workspace):
        """Capture under the coordinator lock; compile an isolated copy outside it and attest unchanged inputs."""
        if set(args)-{"task_id","task","expected_inputs_sha256","timeout_seconds","request_id","compiler_memory_cap","test_filter","feature_profile","ui_tests","source","python_tests"}or not{"task_id","task","expected_inputs_sha256"}<=set(args):
            raise ValueError("Task-scoped Cargo check arguments required")
        task_id,task=args["task_id"],args["task"];expected=args["expected_inputs_sha256"];timeout=args.get("timeout_seconds",600)
        # Each refusal names the one argument at fault, so the corrected retry is the next call (issue 109).
        if not isinstance(task_id,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",task_id):raise ValueError("Bounded task ID required")
        if task not in {"check","test","fmt","clippy","crate","ui_test","python_test","resource_probe","execution_probe","dependencies","runtime_readability"}:
            raise ValueError("Unknown check kind: check is one of check, test, fmt, clippy, crate, ui_test or python_test")
        if not isinstance(expected,str)or not re.fullmatch(r"[a-f0-9]{64}",expected):
            raise ValueError("expected_inputs_sha256 "+("missing" if expected is None else "is not a 64-character lowercase hex digest")+
                ": send the workspace_inputs_sha256 of your latest file write, or expected_inputs_sha256 from review, and edit nothing until the check ends")
        if type(timeout)is not int or not 1<=timeout<=600:raise ValueError("timeout_seconds must be a whole number from 1 to 600")
        source=args.get("source","draft")
        if source not in {"draft","published"}:
            raise ValueError("check source must be draft or published")
        if source=="published" and task!="ui_test":
            raise ValueError("published-source checks are supported only for ui_test (check-only probe)")
        request_id=args.get("request_id")
        if request_id is not None and (not isinstance(request_id,str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request_id)):
            raise ValueError("Stable check request ID required")
        request_key="check-"+hashlib.sha256(canonical([trusted["user_id"],workspace,task_id,request_id])).hexdigest() if request_id else None
        if task in {"resource_probe","execution_probe","dependencies","runtime_readability"}and not(trusted.get("local_caller")and self.resources.enabled):raise PermissionError("Resource probe requires enforced operator channel")
        profile=executor_module.check_profile(args.get("feature_profile"))
        if profile!="default":
            if task!="check":raise ValueError("Feature profiles apply only to compile checks")
            if not self.resources.enabled:raise PermissionError("Live feature checks require enforced resource admission")
        selected=executor_module.test_filter(args.get("test_filter"))
        # An unfiltered test check covers the whole suite, so it gets the release suite's
        # time limit instead of the fixed 10-minute check timeout.
        if task=="test" and selected is None and timeout<=600:timeout=3600
        # The filter is one bounded positional name; enforced admission is what runs it (the legacy runner ignores it).
        if selected is not None and task!="test":raise ValueError("Test filters apply only to check=test; check="+task+" runs no filtered Rust tests"+(" (it compiles the changed packages' tests without running them)"if task=="crate"else""))
        selection=None
        if "ui_tests"in args:
            # Explicit fixtures (FILE or FILE::exact test name) for a partial ui_test check; releases ignore it.
            if task!="ui_test"or not isinstance(args["ui_tests"],list)or not 1<=len(args["ui_tests"])<=16:raise ValueError("ui_tests is a list of 1-16 UI test IDs for check=ui_test")
            ids=[self._ui_test_id(v)for v in args["ui_tests"]]
            selection={"files":sorted({p for p,_ in ids}),"names":sorted({n for _,n in ids if n})}
        python_targets=None
        if "python_tests"in args or task=="python_test":
            if task!="python_test"or not isinstance(args.get("python_tests"),list)or not 1<=len(args["python_tests"])<=16:
                raise ValueError("python_tests is a list of 1-16 test IDs (tests/test_x.py or tests/test_x.py::Class.test_name) for check=python_test")
            python_targets=sorted({python_test_target(v)for v in args["python_tests"]})
        if selected is not None and not(trusted.get("local_caller")is True or self.resources.enabled):raise PermissionError("Filtered tests require enforced resource admission")
        if task in executor_module.LINT_TASKS and not self.resources.enabled:raise PermissionError("Format, Clippy and crate checks require enforced resource admission")
        cap=executor_module.compiler_cap(args.get("compiler_memory_cap"))
        if cap is not None and (trusted.get("local_caller")is not True or not self.resources.enabled):raise PermissionError("Enforced compiler cap requires local operator")
        signature=[task_id,task,expected,timeout]if cap is None else[task_id,task,expected,timeout,cap]
        if selected is not None:signature+=[selected]
        if selection:signature+=[{"ui_tests":selection}]
        if python_targets:signature+=[{"python_tests":python_targets}]
        if profile!="default":signature+=[{"feature_profile":profile}]
        if source!="draft":signature+=[{"source":source}]
        request_signature=hashlib.sha256(canonical(signature)).hexdigest()
        with self.lock:
            self._incoming_lease(trusted)
            if request_key:
                previous=next((j for j in self.jobs.values() if j.get("request_key")==request_key),None)
                if previous:
                    if previous.get("check_signature")!=request_signature:raise ValueError("Check request ID reused with different inputs")
                    return (previous.get("check_result") if previous["status"] not in {"queued","running"} else None) or {"task_id":task_id,"job_id":previous["job_id"],"task":task,"feature_profile":previous.get("feature_profile","default"),"status":previous["status"],"inputs_sha256":previous["inputs_sha256"],"log_excerpt":scrub(previous.get("log",""))[-4096:]}
            # Retry signatures describe caller input, not a subsequently changed default.
            cap=executor_module.compiler_cap(args.get("compiler_memory_cap"),CONFIG.get("scheduler",{}))
            if cap is None and self.resources.enabled:cap=CONFIG.get("scheduler",{}).get("compiler_memory_default_bytes",12*1024**3)
            self._incoming_lease(trusted)
            key=hashlib.sha256(canonical([trusted["user_id"],workspace,task_id])).hexdigest();item=self.work.get(key)
            if not item or item.get("mode")!="isolated"or item["status"]!="open":raise ValueError("Open isolated task required")
            key=item.get("key",key);root=self.work_dir/"trees"/key;blob=release.snapshot(root,TASK_CONTEXT,context_digest);before=context_digest(blob)[0]
            if before!=expected:raise ValueError("Stale task source inputs")
            lint_paths=None
            if task in executor_module.LINT_TASKS:
                # The workspace is not lint-clean, so findings are scoped to the Rust files this task changed.
                _,changed=release.candidate((root/"baseline.tar").read_bytes(),blob,(root/"baseline.tar").read_bytes(),context_digest,allow_empty=True)
                lint_paths=[name[3:]for name in changed if name.endswith(".rs")and(root/name).is_file()]
            changed_paths=None
            if task not in {"dependencies","runtime_readability","resource_probe","execution_probe"}:
                # UI fixtures are selected by the task's changed paths, as a release selects them.
                _,changed=release.candidate((root/"baseline.tar").read_bytes(),blob,(root/"baseline.tar").read_bytes(),context_digest,allow_empty=True)
                changed_paths=sorted(changed)
            if any(j.get("task_id")==task_id and self._owned(j,trusted,workspace)and j["status"]in {"running","queued"}and (j["operation"]!="check"or self.scheduler.mode!="enforce"or not request_id)for j in self.jobs.values()):
                raise ValueError("This task already has pending execution")
            ownership_value=None
            if self.scheduler.mode=="enforce":
                if task in {"dependencies","runtime_readability"}:
                    value=self.scheduler.ensure(item,trusted,workspace)
                    self.scheduler.store.assert_owned(key,self.scheduler.owner(trusted,workspace),value["epoch"],[])
                else:self.scheduler.submit(item,trusted,workspace,["build-service/resources.py"]if task in {"resource_probe","execution_probe"}else self._check_claim_paths(changed_paths),before)
                ownership_value=self.scheduler.store.get(key)
            job_id=str(uuid.uuid4());event=threading.Event();self.job_cancellations[job_id]=event
            job={"job_id":job_id,"request_key":request_key or "check-"+job_id,"check_signature":request_signature,"task_id":task_id,"user_id":trusted["user_id"],"workspace":workspace,
                "operation":"check","check_task":task,"check_timeout":timeout,"status":"queued","phase":"queued_check","created_at":time.time(),
                # The local operator may run the locked download step (check=dependencies) itself, so its checks run it
                # on a cache miss instead of failing (12-20, root-split-box check 14ae4859); in-app checks still stop.
                "dependency_fetch_allowed":bool(trusted.get("local_caller")and self.resources.enabled),"started_at":None if request_id else time.time(),
                "inputs_sha256":before,"lease_until":time.time()+max((900 if task=="ui_test"else timeout)+120,QUEUED_CHECK_SECONDS if trusted.get("local_caller")is True else 0),"access_fingerprint":trusted["access_fingerprint"],
                "images":{},"log":"","phase_history":[],"summary":("Isolated UI test probe against published source" if source=="published" else "Isolated Cargo "+task),"compiler_memory_cap":cap,"test_filter":selected,"feature_profile":profile,**({"lint_paths":lint_paths}if lint_paths is not None else{}),**({"changed_paths":changed_paths}if changed_paths is not None else{}),**({"ui_test_selection":selection}if selection else{}),**({"python_test_selection":python_targets}if python_targets else{}),**({"check_source":source}if source!="draft" else{})}
            if ownership_value:
                job.update(ownership_id=key,ownership_epoch=ownership_value["epoch"],source_generation=ownership_value["generation"])
            superseded=self._take_check_place(job)
            self.jobs[job_id]=job;self._save(job)
            item["last_check_job_id"]=job_id
            item["last_activity_at"]=time.time();item.pop("leftover_notice",None);self._save_work()
            self.check_runs[job_id]=(job,item,root,blob,before,task,timeout,event)
            self._start_next()
        if request_id:
            return {"task_id":task_id,"job_id":job_id,"task":task,"feature_profile":profile,"status":"queued","inputs_sha256":before,"log_excerpt":"",
                    **({"superseded_job_ids":superseded,"superseded_note":"Cancelled this task's older queued check of the same kind; this check took its queue place."}if superseded else{}),
                    **({"note":"Edit nothing in this task until the check ends: an edit makes its result stale."}if task_id is not None else{})}
        # Legacy synchronous callers wait outside the coordination lock.
        deadline=time.monotonic()+timeout
        while time.monotonic()<deadline:
            with self.lock:
                if job.get("check_result"):return job["check_result"]
                if job["status"]not in {"queued","running"}:
                    return {"task_id":task_id,"job_id":job_id,"task":task,"feature_profile":profile,"status":job["status"],"inputs_sha256":before,"log_excerpt":""}
            time.sleep(0.05)
        raise TimeoutError("Check remains queued or running; inspect the existing job receipt")

    @staticmethod
    def _check_claim_paths(changed):
        """A check reads only its task's snapshot, so it claims the task's own edited files,
        which its edits already hold; an unedited task falls back to the shared build files."""
        return [p[3:]for p in changed]or["src","Cargo.toml","Cargo.lock"]

    def test_group_request(self,args,trusted,workspace):
        """Queue a listed opt-in test group (executor OPT_IN_TEST_GROUPS) repeat times; deploys and promotes nothing.

        Local operator only, with enforced resource admission. Source is an open task's tree
        (task_id with its expected digest) or, without a task, the published release."""
        if set(args)-{"action","group","task_id","expected_inputs_sha256","repeat","run_timeout_seconds","request_id"}:raise ValueError("Unsupported test group arguments")
        if trusted.get("local_caller")is not True or not self.resources.enabled:raise PermissionError("Opt-in test groups require the local operator and enforced resource admission")
        group,repeat,run_timeout=executor_module.test_group_request(args.get("group"),args.get("repeat"),args.get("run_timeout_seconds"))
        request_id=args.get("request_id");task_id=args.get("task_id");expected=args.get("expected_inputs_sha256")
        if not isinstance(request_id,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",request_id):raise ValueError("Stable test group request ID required")
        if (task_id is None)!=(expected is None):raise ValueError("A task run needs task_id and expected_inputs_sha256 together")
        if task_id is not None and(not isinstance(task_id,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",task_id)or not isinstance(expected,str)or not re.fullmatch(r"[a-f0-9]{64}",expected)):raise ValueError("Bounded task test group request required")
        request_key="test-group-"+hashlib.sha256(canonical([trusted["user_id"],workspace,task_id or "",request_id])).hexdigest()
        signature=hashlib.sha256(canonical([task_id,expected,group,repeat,run_timeout])).hexdigest()
        with self.lock:
            self._incoming_lease(trusted)
            previous=next((j for j in self.jobs.values()if j.get("request_key")==request_key),None)
            if previous:
                if previous.get("check_signature")!=signature:raise ValueError("Test group request ID reused with different inputs")
                return previous.get("check_result")or{"job_id":previous["job_id"],"task":"test_group","group":group,"status":previous["status"],"inputs_sha256":previous["inputs_sha256"]}
            item=root=None;ownership_value=None
            if task_id is not None:
                key=hashlib.sha256(canonical([trusted["user_id"],workspace,task_id])).hexdigest();item=self.work.get(key)
                if not item or item.get("mode")!="isolated"or item["status"]!="open":raise ValueError("Open isolated task required")
                key=item.get("key",key);root=self.work_dir/"trees"/key;blob=release.snapshot(root,TASK_CONTEXT,context_digest);before=context_digest(blob)[0]
                if before!=expected:raise ValueError("Stale task source inputs")
                if any(j.get("task_id")==task_id and self._owned(j,trusted,workspace)and j["status"]in {"running","queued"}and j["operation"]!="check"for j in self.jobs.values()):
                    raise ValueError("This task already has pending execution")
                if self.scheduler.mode=="enforce":
                    _,changed=release.candidate((root/"baseline.tar").read_bytes(),blob,(root/"baseline.tar").read_bytes(),context_digest,allow_empty=True)
                    self.scheduler.submit(item,trusted,workspace,self._check_claim_paths(sorted(changed)),before);ownership_value=self.scheduler.store.get(key)
            else:
                blob=self._current_release_blob();before=context_digest(blob)[0]
            cap=CONFIG.get("scheduler",{}).get("compiler_memory_default_bytes",12*1024**3)
            job_id=str(uuid.uuid4());event=threading.Event();self.job_cancellations[job_id]=event
            job={"job_id":job_id,"request_key":request_key,"check_signature":signature,"task_id":task_id,"user_id":trusted["user_id"],"workspace":workspace,
                "operation":"check","check_task":"test_group","test_group":group,"test_repeat":repeat,"test_run_timeout":run_timeout,"status":"queued","phase":"queued_check",
                "created_at":time.time(),"started_at":None,"inputs_sha256":before,"source":"task"if task_id else"published",
                # Covers a queue wait behind release builds, the compile and every repetition.
                "lease_until":time.time()+6*3600+repeat*run_timeout,"access_fingerprint":trusted["access_fingerprint"],
                "images":{},"log":"","phase_history":[],"summary":"Opt-in test group "+group+" x"+str(repeat),"compiler_memory_cap":cap,"test_filter":None,"feature_profile":"default"}
            if ownership_value:job.update(ownership_id=key,ownership_epoch=ownership_value["epoch"],source_generation=ownership_value["generation"])
            self.jobs[job_id]=job;self._save(job)
            if item is not None:item["last_check_job_id"]=job_id;item["last_activity_at"]=time.time();self._save_work()
            self.check_runs[job_id]=(job,item,root,blob,before,"test_group",run_timeout,event)
            self._start_next()
        return {"job_id":job_id,"task":"test_group","group":group,"repeat":repeat,"run_timeout_seconds":run_timeout,"source":job["source"],"status":"queued","inputs_sha256":before}

    # Cancel this task's older queued checks of the same kind and give the new check their queue place, or a just-stale run's place.
    def _take_check_place(self,job):
        def same(other):
            return (other is not job and other.get("operation")=="check" and other.get("task_id")==job.get("task_id")
                    and (other.get("user_id"),other.get("workspace"))==(job.get("user_id"),job.get("workspace"))
                    and other.get("check_task")==job.get("check_task")
                    and other.get("feature_profile","default")==job.get("feature_profile","default")
                    and other.get("check_source","draft")==job.get("check_source","draft")
                    # Checks that cover different tests run side by side.
                    and all(other.get(key)==job.get(key) for key in ("test_filter","python_test_selection","ui_test_selection")))
        now=time.time();places=[];superseded=[]
        for other in list(self.jobs.values()):
            if not same(other):continue
            if other.get("status")=="queued":
                # Only a check that never started is superseded; running jobs and other tasks are untouched.
                self.check_runs.pop(other["job_id"],None)
                event=self.job_cancellations.pop(other["job_id"],None)
                if event is not None:event.set()
                reason="superseded by "+job["job_id"]
                other.update(status="cancelled",phase="superseded",finished_at=now,reason=reason,superseded_by=job["job_id"])
                other["check_result"]={"task_id":other.get("task_id"),"job_id":other["job_id"],"task":other.get("check_task"),
                    "feature_profile":other.get("feature_profile","default"),"status":"cancelled","superseded_by":job["job_id"],
                    "inputs_sha256":other.get("inputs_sha256"),"log_excerpt":reason}
                self._save(other);places.append(other["created_at"]);superseded.append(other["job_id"])
            elif other.get("status")=="stale" and not other.get("requeued_as") and now-(other.get("finished_at") or 0)<=3600:
                # A check stopped because its task changed is resubmitted at its original place.
                other["requeued_as"]=job["job_id"];self._save(other);places.append(other["created_at"])
        if places and min(places)<job["created_at"]:
            job["queue_created_at"]=job["created_at"];job["created_at"]=min(places)
        if superseded:job["supersedes"]=superseded
        return superseded

    def _execute_check(self,job,item,root,blob,before,task,timeout,event):
        """Execute a captured check outside coordination; interrupted jobs require an explicit new request."""
        job_id=job["job_id"];task_id=job["task_id"]
        with self.lock:
            job.update(status="running",phase="checking_source",started_at=time.time());self._save(job)
        try:
            self._lease(job)
            # The queue wait had its own lease; the run window starts now. It only narrows the lease, and a
            # test group keeps the one that covers every repetition.
            if task!="test_group":job["lease_until"]=min(job["lease_until"],time.time()+(900 if task=="ui_test"else timeout)+120)
            if event.is_set():raise PermissionError("Check cancelled before execution")
            if root is not None and context_digest(release.snapshot(root,TASK_CONTEXT,context_digest))[0]!=before:
                raise ValueError("Task changed before check execution")
            if hasattr(self.runner,"job_context"):self.runner.job_context.job=job;self.runner.job_context.event=event
            if task=="test_group":log=self.runner.executor.test_group(job,blob,lambda p,b:release.extract(p,b,context_digest))
            elif task=="ui_test":
                # Same fixture run as a release's early UI tests, never followed by publication;
                # its own fixture timeout (at most 900 s) applies, which the lease above covers.
                # Inspection snapshots stay out of the fixture copy.
                candidate=release.snapshot(root,CONTEXT,context_digest)
                if job.get("check_source")=="published":
                    published=self._current_release_blob()
                    candidate,overlaid=self._overlay_test_files(published,candidate,job.get("changed_paths",()))
                    job["ui_test_probe"]={"source":"published","overlaid_tests":overlaid}
                result=self.ui_publication.prewarm(job,candidate)
                log=ui_check_summary(result)
                if job.get("check_source")=="published" and result:
                    log=("Published-source probe (check-only; not release evidence). ")+log
                    result={**result,"probe":True,"check_source":"published"}
                if result:job["ui_test_result"]={k:result[k]for k in("status","tests","executed_tests","reused_tests","waived","partial","skipped_tests","test_names","file_results","probe","check_source")if k in result}
            elif task=="python_test":log=self.python_test_check(job,root,job["python_test_selection"],timeout)
            elif self.resources.enabled:
                if task=="runtime_readability":
                    previous={role:self.runner.inspect(name)for role,name in zip(("api","loop"),TARGETS)}
                    self.runner.preflight_runtime_mounts(job,previous,self.runner.current_asset_id());log="Published runtime mount readability passed as application and worker identities"
                else:
                    log=self.runner.executor.probe(job)if task in {"resource_probe","execution_probe"}else self.runner.executor.check(job,blob,task,timeout,lambda p,b:release.extract(p,b,context_digest))
                    # Last, because a notice shows only the end of the log.
                    if task=="test":
                        summary=executor_module.test_summary(log);log+=summary
                        # A filter that matched nothing proves nothing: Python tests use check=python_test.
                        if job.get("test_filter")and summary.startswith("Tests: 0 run"):
                            raise ValueError("The test filter matched no Rust test, so nothing was checked. A list whose names all contain :: matches whole test paths exactly (tests::name); use a bare test name or a substring to match part of a path. Broker Python tests use check=python_test")
            else:log=self.runner.cargo_task(root,self.state/"checks"/job_id,task,timeout)
            status="completed"
        except Exception as error:
            log=scrub(str(error));status="cancelled"if isinstance(error,PermissionError)else"failed"
            # A broker stop (an install's restart) stopped it: like the job runner, leave it running for the restarted
            # broker, which removes its containers and queues it again. Revoked, expired and cancel-requested checks end.
            if(isinstance(error,PermissionError)and self.stopping and job.get("shutdown_requeue")and not job.get("revoked")
               and not job.get("cancel_request")and not event.is_set()and job.get("lease_until",0)>time.time()):status="running"
            # Every failed check records its cause (compile and clippy errors as well as failed tests).
            job.update({key:(scrub(value,self.runner.secrets)if isinstance(value,str)else[scrub(name,self.runner.secrets)for name in value])
                        for key,value in failure_fields(error).items()})
            if root is not None and log.startswith(executor_module.DEPENDENCY_MISS):
                job["failure_kind"]="dependency"
                try:
                    before_files,after_files=({name:body.decode("utf-8","replace")for name,(_,body)in release.entries(source,context_digest).items()if dependency_file(name)}
                        for source in ((root/"baseline.tar").read_bytes(),blob))
                    log=scrub(dependency_miss_reason(log,dependency_changes(before_files,after_files)))
                except (OSError,ValueError,tarfile.TarError):pass  # keep the executor's own message
        finally:
            if hasattr(self.runner,"job_context"):self.runner.job_context.job=None;self.runner.job_context.event=None
        if status=="running":
            with self.lock:job["reason"]="broker restarting: the check is queued again after the restart";self._save(job)
            return job.get("check_result")
        with self.lock:
            after=context_digest(release.snapshot(root,TASK_CONTEXT,context_digest))[0]if root is not None else before
            carried=(item or{}).get("checks_carried")or{}
            if(after!=before and status=="completed"and carried.get("inputs_sha256")==after
               and before in(carried.get("from_inputs_sha256"),carried.get("previous_inputs_sha256"))
               and(carried.get("kinds")is None or task in carried["kinds"])):
                # A clean re-merge of a release this check's inputs cannot reach moved the draft
                # mid-check: the result still counts, on the merged inputs.
                job["carried_across"]=carried.get("release_task");before=after
            if after!=before:status="stale"
            job.update(status=status,phase="finished",finished_at=time.time(),log=scrub(log)[-MAX_LOG:],reason=("Inputs unchanged"if status=="completed"else("Task changed during check"if after!=before else scrub(log)[-600:])))
            job["rust_tests"]={"status":("passed" if status=="completed" else status) if task=="test" else "not_run","check":task,"feature_profile":job.get("feature_profile","default")}
            job["check_result"]={"task_id":task_id,"job_id":job_id,"task":task,"feature_profile":job.get("feature_profile","default"),"status":status,"inputs_sha256":after,"log_excerpt":scrub(log)[-4096:],
                **({"test_group_result":job["test_group_result"]}if "test_group_result"in job else{}),
                **({"source":job["check_source"],"probe":True}if job.get("check_source")=="published" else {})}
            job.setdefault("phase_history",[]).append({"phase":"finished","at":job["finished_at"]})
            self._save(job);self.job_cancellations.pop(job_id,None)
            if item is not None:item["last_activity_at"]=time.time();self._save_work()
        if status!="completed":
            # A stopped check must not leave a recovery_required row that blocks every admission (issue 325).
            try:self.resources.reconcile_stopped(job)
            except Exception as error:broker_log(f"job {job_id} orphan phase cleanup deferred: {type(error).__name__}")
        with self.lock:
            self.active_jobs.discard(job_id);self.active=next(iter(self.active_jobs),None)
            self._start_next()
        return job["check_result"]

    def broker_arguments(self,request,args):
        """Resolve host-generated IDs under authenticated session/branch scope, never model identity."""
        name=request["name"];trusted=request["trusted"];workspace=request["workspace"]
        files={"file_list","file_read","file_search","file_edit","file_write"}
        supported=name in files or name in {"build_work","v3_build_work"}or name.startswith("v3_source_")
        if not supported:return args,None
        if set(args)&{"session_id","user_id","origin","broker_scope"}:raise ValueError("Broker identity is runtime owned")
        selected=args.get("broker_id");legacy=args.get("task_id")
        if selected is not None and legacy is not None:raise ValueError("Use broker_id or legacy task_id, not both")
        # Legacy calls preserve their exact protocol and never redirect a branch's current selection.
        if selected is None and legacy is not None:return args,None
        implicit=name in files or(name in {"build_work","v3_build_work"}and args.get("action")in {"begin","review","preflight","finish","decide","check","receipt","abandon","continue","acceptance","complete","heartbeat","reserve","reopen","rebase","note","notes","note_remove"})
        if selected is None and not implicit:return args,None
        if selected is not None and(not isinstance(selected,str)or(selected!="new"and not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",selected))):raise ValueError("Broker ID must be new or a returned ID")
        self._incoming_lease(trusted)
        scope=trusted.get("broker_scope",workspace)
        if not isinstance(scope,str)or not 1<=len(scope)<=128 or any(ord(c)<32 for c in scope):raise ValueError("Invalid trusted broker scope")
        token=hashlib.sha256(canonical([trusted["user_id"],workspace,scope])).hexdigest()
        folder=self.work_dir/"broker-bindings"
        if folder.is_symlink():raise ValueError("Broker binding directory symlink")
        folder.mkdir(mode=0o700,exist_ok=True);path=folder/(token+".json")
        if path.is_symlink():raise ValueError("Broker binding symlink")
        if path.exists()and path.stat().st_size>8*1024*1024:raise ValueError("Broker binding receipt exceeds bound")
        state=json.loads(path.read_bytes())if path.exists()else{"requests":{},"current":None}
        rid=args.get("request_id")
        if rid is not None and(not isinstance(rid,str)or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}",rid)):raise ValueError("Stable broker request ID required: 8-80 characters of letters, digits, _ or -")
        receipt_key=hashlib.sha256(canonical([name,rid])).hexdigest()if rid else None
        fingerprint=hashlib.sha256(canonical([name,args])).hexdigest()
        receipt=state["requests"].get(receipt_key)if receipt_key else None
        creates=name in files or args.get("action")=="begin";fresh=None
        if receipt:
            if receipt["fingerprint"]!=fingerprint:raise ValueError("Broker request ID reused with changed operation; this request ID's call already took effect, so send the corrected call with a new request_id")
            target=receipt["broker_id"];selection=receipt["selection"]
        else:
            target=selected if selected not in (None,"new")else state["current"]
            if selected=="new":
                if not creates:raise ValueError("new requires a source operation or begin, never a release action")
                target=None
            key=hashlib.sha256(canonical([trusted["user_id"],workspace,target])).hexdigest()if target else None
            current=self.work.get(key)
            # A task taken over by another chat is recorded there; this chat's key still names it, so refuse plainly.
            if current is not None and current.get("workspace")is not None and(current.get("user_id"),current.get("workspace"))!=(trusted["user_id"],workspace):
                raise ValueError("Broker work "+str(current.get("task_id"))+" was taken over by another chat; continue it there, or take it back with build_work take_over task_id "+str(current.get("task_id")))
            if selected not in (None,"new")and current is None:
                others=[i for i in self.work.values()if selected in (i.get("task_id"),i.get("key"))][:5]
                # #94: status naming another chat's task by broker_id reads it like status task_id (#308 read-only row).
                if others and name=="build_work"and args.get("action")=="status":
                    return {**{k:v for k,v in args.items()if k!="broker_id"},"task_id":selected},None
                raise ValueError(unknown_broker_id(selected,others))
            if selected is None and current and current["status"]!="open"and creates:
                # A source write right after the current task's failed release reopens that task, not new work.
                if name in files and self.scheduler.failed_release(current):
                    raise ValueError("Current broker work "+target+": "+failed_release_reopen(self.scheduler.store,current)+" Pass broker_id="+target+".")
                target=None
            if not target:
                failed=sorted((i for i in self.work.values()
                               if i.get("status")=="closed"and i.get("workspace")==workspace
                               and i.get("user_id")==trusted.get("user_id")and self.scheduler.failed_release(i)),
                              key=lambda i:i.get("finished_at",0),reverse=True)
                if failed:
                    item=failed[0]
                    raise ValueError("No current broker work, but task "+item["task_id"]+"'s last release failed: "
                                     +failed_release_reopen(self.scheduler.store,item)
                                     +" Pass broker_id="+item["task_id"]+".")
                if not creates:raise ValueError("No current broker work; start with a source operation or broker_id=new")
                if not rid:raise ValueError("Automatic broker creation requires runtime-generated request_id")
                # New in-app work is named by the agent: a short outcome slug that is the Broker ID.
                label=args.get("label")
                if name in files or args.get("action")!="begin":raise ValueError("No current broker work; start with action=begin, a label and a summary")
                if not isinstance(label,str)or not re.fullmatch(r"[a-z0-9][a-z0-9-]{6,58}[a-z0-9]",label):raise ValueError("begin requires label: 8-60 lowercase letters, digits and hyphens naming the outcome, e.g. abilities-chart-refresh")
                if not isinstance(args.get("summary"),str)or not args["summary"].strip():raise ValueError("begin requires summary: one plain sentence describing the outcome")
                if any(item.get("task_id")==label for item in self.work.values()):raise ValueError("Label "+label+" is already used by another broker task; choose another")
                # Refuse arguments begin does not take before the task exists, so a refused begin leaves no task (#203).
                extra=sorted(set(args)-{"action","broker_id","label","summary","request_id","mode","paths"})
                if extra:raise ValueError("begin takes label and summary (optional mode, paths); unsupported: "+", ".join(extra))
                target=label;selection="created"
            else:selection="selected"if selected else"continued"
            if receipt_key:
                if len(state["requests"])>=10000:raise ValueError("Broker binding receipt limit reached; maintenance required")
                state["requests"][receipt_key]={"broker_id":target,"fingerprint":fingerprint,"selection":selection}
                self.scheduler.write_record(path,state);fresh=(str(path),receipt_key)
        key=hashlib.sha256(canonical([trusted["user_id"],workspace,target])).hexdigest();item=self.work.get(key)
        if item is None:
            if selection!="created":raise ValueError("Selected broker work is unavailable")
            summary=args.get("summary")or"Isolated source work"
            self.handle({**request,"name":"v3_build_work","arguments":{"action":"begin","task_id":target,"summary":summary,"mode":"isolated"}})
            item=self.work[key];item["broker_managed"]=True;self._save_work()
        replay=name in {"file_edit","file_write"}and receipt and rid in item.get("applies",{})
        # A closed task's preserved draft stays readable; only writes and begin need open work.
        if (name in {"file_edit","file_write"} or args.get("action")=="begin")and item["status"]!="open"and not replay:raise ValueError(failed_release_reopen(self.scheduler.store,item) if self.scheduler.failed_release(item) else "Broker work is closed; use broker_id=new for separate work")
        if args.get("action")=="begin"and item.get("summary")!=(args.get("summary")or"Isolated source work"):
            raise ValueError("Broker work summary changed: other work is selected. To start separate work, send the same "
                             "begin with broker_id \"new\"; to continue the selected work, omit begin and edit it")
        state["current"]=target;self.scheduler.write_record(path,state)
        normalized={k:v for k,v in args.items()if k not in {"broker_id","label"}};normalized["task_id"]=target
        if name in {"file_edit","file_write"}and selection=="created"and normalized.get("expected_inputs_sha256")is None:
            normalized["expected_inputs_sha256"]=item["base_inputs_sha256"]
        if name in files and name not in {"file_edit","file_write"}:normalized.pop("request_id",None)
        if args.get("action")=="begin":
            normalized.pop("request_id",None);normalized.setdefault("summary",item["summary"])
            if name=="v3_build_work":normalized.setdefault("mode","isolated")
            else:normalized.pop("mode",None)
        return normalized,{"broker_id":target,"selection":selection,"provenance":item.get("provenance",{}),"state":item["status"],"_fresh":fresh}

    # A refused call that changed nothing gives its request_id back, so the corrected retry can reuse it.
    def release_refused_request(self,fresh,before):
        path,receipt_key=fresh
        if canonical(self.work)!=before[0] or len(self.jobs)!=before[1]:return
        state=json.loads(Path(path).read_bytes())
        if state["requests"].pop(receipt_key,None)is not None:self.scheduler.write_record(Path(path),state)

    def _audit_config(self):
        """The live auditor assignment setting, or None when the pipeline is off or audit.py is not installed yet."""
        try:
            module = audit_sibling()
        except OSError:
            return None
        return module.assignments(SOURCE / "config/system/build-audit.json")

    def _audit_stages(self):
        """Which stages have an auditor assigned, reread at each audit step so a change applies to the next release."""
        return audit_sibling().stage_switches(SOURCE / "config/system/build-audit.json")

    def _audit_applies(self, item):
        """Audit in-app builders' tasks while a pre-build, post-build or second auditor is assigned;
        local operator tasks are reviewed by their operator and have no app chat to carry audit cards."""
        config = self._audit_config() or {}
        return (any(config.get(role) for role in ("prebuild", "postbuild", "second"))
                and item.get("user_id") not in scheduler_module.LOCAL_OPERATORS)

    def _audit_enqueue_register(self, audit_id, role, config=None):
        config = config if config is not None else self._audit_config() or {}
        agent = config.get(role)
        if not agent:
            return None
        return self.audit.enqueue_launch(audit_id, role, agent, "", kind="register")

    def _audit_enqueue_launch(self, audit_id, role, changed_paths=()):
        config = self._audit_config() or {}
        agent = config.get(role)
        if not agent:
            return None
        snap = self.audit.snapshot(audit_id)
        record = self.audit.intent_record(audit_id)
        message = audit_sibling().auditor_message(
            role, snap, record.get("raw_messages") or [], snap.get("criteria") or [],
            changed_paths=list(changed_paths or snap.get("tier_files") or []),
            evidence=snap.get("evidence"),
            note=self._audit_diff(audit_id),
            other_requests=record.get("other_requests") or [],
            request_source=record.get("request_source") or "finish",
            later_messages=record.get("later_messages") or [],
        )
        # Every tier's auditor gets park_after_minutes, the broker's one waiting limit; card timeouts follow it.
        timeout = CONFIG["scheduler"].get("park_after_minutes", 15) * 60
        audit_sibling().AUDITOR_TIMEOUT_SECONDS.update(dict.fromkeys(audit_sibling().TIERS, timeout))
        return self.audit.enqueue_launch(
            audit_id, role, agent, message, kind="launch", timeout_seconds=timeout
        )

    def _audit_diff(self, audit_id, path=None):
        """The audited task's diff against its baseline for the auditor brief (each file trimmed to
        its share), or one file's whole diff with path: auditors cannot open the unreleased tree."""
        try:
            item = next((i for i in self.work.values() if i.get("audit_id") == audit_id), None)
            if item is None or not item.get("workspace_path"):
                return ""
            folder = Path(item["workspace_path"]).parent
            baseline = release.entries((folder / "baseline.tar").read_bytes(), context_digest)
            current = release.entries(release.snapshot(folder, TASK_CONTEXT, context_digest), context_digest)
            files = []
            for name in sorted(set(baseline) | set(current)):
                if not release.source_differs(baseline.get(name), current.get(name)) or release.inspection_path(name):
                    continue
                files.append((name, baseline.get(name, (0, b""))[1].decode("utf-8", "replace"),
                              current.get(name, (0, b""))[1].decode("utf-8", "replace")))
            return audit_sibling().bounded_diff(files, path=path)
        except Exception as error:
            broker_log("audit diff unavailable: " + type(error).__name__)
            return ""

    def _audit_advance(self, audit_id):
        """Move a deployed audit toward its post-build and second-auditor launches."""
        try:
            snap = self.audit.snapshot(audit_id)
        except Exception:
            return
        state, tier = snap["state"], snap["tier"]
        config = self._audit_config() or {}
        stages = self._audit_stages()
        roles = {row["role"] for row in snap.get("auditors") or []}
        evidence = {row["criterion"] for row in snap.get("evidence") or []}
        criteria = [row["id"] for row in snap.get("criteria") or []]
        for stage, role, at in (("post", "postbuild", ("deployed", "postbuilding")), ("second", "second", ("second_review",))):
            if state in at and not stages[role]:
                state = self.audit.skip_stage(audit_id, stage)["state"]
        if state == "deployed":
            if "postbuild" not in roles:
                self._audit_enqueue_register(audit_id, "postbuild", config)
            if tier == "high" and "second" not in roles:
                self._audit_enqueue_register(audit_id, "second", config)
            ready = bool(criteria) and all(cid in evidence for cid in criteria)
            ready = ready and "postbuild" in roles and (tier != "high" or "second" in roles)
            if ready:
                try:
                    self.audit.start_postbuild(audit_id)
                except audit_sibling().AuditError:
                    return
                snap = self.audit.snapshot(audit_id)
                state = snap["state"]
        if state == "postbuilding":
            self._audit_enqueue_launch(audit_id, "postbuild")
        elif state == "second_review":
            self._audit_enqueue_launch(audit_id, "second")

    def _docs_store(self):
        """The queue of docs reviewer launches, opened on first use beside the audit database."""
        if getattr(self, "_docs", None) is None:
            self._docs = audit_sibling().DocsLaunchStore(self.work_dir / "docs-launches.sqlite")
        return self._docs

    def _docs_release_launch(self, job):
        """Queue a docs review for the docs covering a completed release's code paths; it never holds the build."""
        try:
            config = self._audit_config()
            if not config:
                return
            agent = config.get("docs")
            if not agent:
                return
            module = audit_sibling()
            paths = [p for p in job.get("changed_paths") or [] if isinstance(p, str)]
            docs = module.docs_covering(paths, SOURCE / "docs")
            if docs:
                message = module.docs_review_message("release", docs, paths, job["job_id"])
                self._docs_store().enqueue("release", job["job_id"], agent, docs, paths, message)
        except Exception as error:
            broker_log("docs review launch failed: " + type(error).__name__)

    def docs_daily_request(self, args, trusted):
        """Queue the daily docs reviewer run once per request_id (the local operator's timer sends one a day)."""
        if set(args) - {"action", "request_id"}:
            raise ValueError("docs_daily takes request_id")
        if trusted.get("local_caller") is not True:
            raise PermissionError("The daily docs review requires the local operator")
        key = args.get("request_id")
        if not isinstance(key, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", key):
            raise ValueError("Stable docs_daily request ID required")
        agent = (self._audit_config() or {}).get("docs")
        if not agent:
            return {"status": "skipped", "reason": "no docs auditor is assigned"}
        message = audit_sibling().docs_review_message("daily", [], [], key)
        return {"status": "queued", "launch": self._docs_store().enqueue("daily", key, agent, [], [], message)}

    def _audit_start_job(self, job):
        """Open the pre-build auditor for an audited job before it builds."""
        audit_id = job.get("audit_id")
        if not audit_id or not self._audit_config() or job.get("user_id") in scheduler_module.LOCAL_OPERATORS:
            return
        state = self.audit.snapshot(audit_id)["state"]
        inputs = job.get("inputs_sha256")
        if state == "intent_frozen":
            self.audit.start_build(audit_id, inputs)
            self._audit_enqueue_launch(audit_id, "prebuild", job.get("changed_paths") or [])
        elif state in ("revising", "building", "prebuild_passed"):
            # The verdict holds only for the inputs it judged: a job carrying other inputs
            # (a reopened and changed task) sends the audit back to the pre-build auditor.
            if self.audit.bind_inputs(audit_id, inputs):
                self._audit_enqueue_launch(audit_id, "prebuild", job.get("changed_paths") or [])
        else:
            raise ValueError("build audit holds this job in state " + state)

    def _audit_evidence_next(self, job):
        """After an audited release deploys, name each frozen criterion still missing evidence:
        the post-build auditor starts only once every criterion has the builder's evidence."""
        try:
            snap = self.audit.snapshot(job["audit_id"])
        except Exception:
            return None
        if snap["state"] != "deployed" or not self._audit_stages()["postbuild"]:
            return None
        done = {row["criterion"] for row in snap.get("evidence") or []}
        missing = [c for c in snap.get("criteria") or [] if c["id"] not in done]
        if not missing:
            return None
        task = next((i.get("task_id") for i in getattr(self, "work", {}).values()
                     if i.get("job_id") == job["job_id"]), None) or job.get("task_id") or ""
        listed = "; ".join(c["id"] + ": " + c["text"][:160] for c in missing[:12])
        return ("The build audit's post-build auditor starts once you record verification evidence for each "
                "frozen criterion. Check the deployed result, then for each one call build_work action=evidence "
                "broker_id " + task + " criterion <id> evidence <what you checked and saw> checks <checks run>. "
                "Missing: " + listed)

    def _audit_deploy_allowed(self, job, park=False):
        """Check the pre-build gate before a release changes anything live."""
        audit_id = job.get("audit_id")
        if not audit_id or not self._audit_config() or job.get("user_id") in scheduler_module.LOCAL_OPERATORS:
            return True
        if not self._audit_stages()["prebuild"] and self.audit.snapshot(audit_id)["state"] in ("intent_frozen", "building", "revising"):
            self.audit.skip_stage(audit_id, "pre")
        gate = self.audit.deploy_gate(audit_id)
        # A hold waits for the auditor's verdict (or its timeout policy) instead of failing the
        # release; the auditor runs alongside the build and usually answers after it compiles.
        if park and gate.get("decision") == "hold" and not job.get("cancel_request"):
            # A built release parks instead of holding its build slot while the auditor works.
            self._park_job(job, gate)
            return False
        # Releases that cannot park (merged batches, hot UI) wait at most park_after_minutes, the same one limit.
        deadline = time.time() + CONFIG["scheduler"].get("park_after_minutes", 15) * 60
        while gate.get("decision") == "hold" and time.time() < deadline and not job.get("cancel_request"):
            with self.lock:
                job["progress_note"] = "Waiting for the build audit: " + str(gate.get("reason", ""))[:200]
                self._save(job)
            time.sleep(AUDIT_HOLD_POLL_SECONDS)
            try:
                self.audit.sweep_timeouts()
            except Exception as error:
                broker_log("audit timeout sweep failed: " + type(error).__name__)
            gate = self.audit.deploy_gate(audit_id)
        with self.lock:
            job["audit_gate"] = gate
            if gate.get("deploy"):
                self._save(job)
                return True
            job["status"] = "cancelled" if gate.get("cancel_job") else "failed"
            job["reason"] = (gate.get("reason") or
                ("build audit stopped this release" if gate.get("cancel_job")
                 else "build audit holds this release: " + str(gate.get("decision", "hold"))))
            job["phase"] = "finished"
            job["finished_at"] = time.time()
            job.setdefault("phase_history", []).append({"phase": "finished", "at": job["finished_at"]})
            self._save(job)
            return False

    def _park_job(self, job, gate):
        """Set aside a built release whose audit has not decided, so its build slot serves other work."""
        now = time.time()
        with self.lock:
            job.update(status="parked", phase="parked_for_audit", parked_at=now, audit_resume=True, audit_gate=gate,
                       park_expires_at=now + CONFIG["scheduler"].get("park_after_minutes", 15) * 60,
                       progress_note="Parked until the build audit decides: " + str(gate.get("reason", ""))[:200])
            job.setdefault("phase_history", []).append({"phase": "parked_for_audit", "at": now})
            self._save(job)
        self._watch_parked()

    def _watch_parked(self):
        """Start the parked-release timer only while a release is parked; it ends once none is left."""
        with self.lock:
            if getattr(self, "_parked_watcher", None) is not None and self._parked_watcher.is_alive():
                return
            if not any(job.get("status") == "parked" for job in self.jobs.values()):
                return
            self._parked_watcher = threading.Thread(target=self._parked_watch, name="parked-releases", daemon=True)
            self._parked_watcher.start()

    def _resume_parked(self, controlled):
        """Restart parked releases whose audit decided and fail those past their deadline; False once no slot is free."""
        parked = sorted((job for job in self.jobs.values() if job.get("status") == "parked"),
                        key=lambda job: job.get("parked_at", 0))
        if not parked:
            return True
        try:
            self.audit.sweep_timeouts()
        except Exception as error:
            broker_log("audit timeout sweep failed: " + type(error).__name__)
        for job in parked:
            gate = self.audit.deploy_gate(job["audit_id"])
            if gate.get("decision") == "hold":
                if time.time() < job.get("park_expires_at", 0):
                    continue
                now = time.time()
                minutes = round((job.get("park_expires_at", now) - job.get("parked_at", now)) / 60)
                # An expired release is not deployed; its build stays on disk and its claims are freed at once.
                job.update(status="failed", phase="finished", finished_at=now, audit_gate=gate, park_expired=True,
                           reason="Parked release expired, not deployed: the build audit did not decide within "
                                  + str(minutes) + " min; its claims are freed, begin or reopen the task to finish again",
                           progress_note="Parked release expired, not deployed")
                job.setdefault("phase_history", []).append({"phase": "finished", "at": now})
                self._save(job)
                continue
            if controlled and len(self.active_jobs) >= CONFIG["scheduler"]["max_phases"]:
                return False
            if not controlled and (self.active is not None or self.active_ui is not None):
                return False
            candidate = (self.state / job["job_id"] / "candidate.tar").read_bytes()
            job.update(status="queued", phase="resuming_after_audit")
            self._save(job)
            self.active_jobs.add(job["job_id"])
            self.active = next(iter(self.active_jobs))
            self.pool.submit(self._run, job, candidate)
        return True

    def _rebase_resumed(self, job, blob):
        """Rebase a resumed release onto current source; changed inputs go back to the pre-build audit, and a
        rebase that touches compiled inputs drops the parked build so the release rebuilds. Returns (blob, proceed)."""
        base = job.get("base_inputs_sha256")
        if not base or context_digest(self._current_release_blob())[0] == base:
            return blob, True
        try:
            blob = self._rebase_after_ui(job, blob, tested_runtime=True)
        except ValueError as error:
            with self.lock:
                job.pop("audit_resume", None)
                job["rebuild_on_resume"] = "Source moved while parked; rebuilding on current source: " + str(error)[:200]
                job["progress_note"] = "Rebuilding on current source after parking"
                self._save(job)
            return blob, True
        audit_id = job.get("audit_id")
        if audit_id and self.audit.bind_inputs(audit_id, job["inputs_sha256"]):
            self._audit_enqueue_launch(audit_id, "prebuild", job.get("changed_paths") or [])
            job["rebased_on_resume"] = job["inputs_sha256"]
            self._park_job(job, {"decision": "hold", "reason": "rebased onto current source; the pre-build audit checks the changed inputs"})
            return blob, False
        return blob, True

    def _parked_views(self):
        """The Builds page's waiting releases: each parked release, its deadline and whether +5 min is still allowed."""
        return [{"job_id": job["job_id"], "task_id": job.get("task_id"), "summary": job.get("summary"),
                 "parked_at": job.get("parked_at"), "park_expires_at": job.get("park_expires_at"),
                 "extendable": job.get("park_expires_at", 0) < job.get("parked_at", 0) + PARK_MAX_SECONDS,
                 "reason": str((job.get("audit_gate") or {}).get("reason", ""))[:200]}
                for job in sorted(self.jobs.values(), key=lambda job: job.get("parked_at", 0))
                if job.get("status") == "parked"]

    def _extend_park(self, args, trusted, workspace):
        """Give a parked release five more minutes before it expires, within the longest parking allowed."""
        if set(args) != {"job_id"} or not isinstance(args["job_id"], str):
            raise ValueError("extend_park requires job_id")
        self._incoming_lease(trusted)
        with self.lock:
            job = self.jobs.get(args["job_id"])
            if not job or job.get("status") != "parked":
                raise ValueError("Job is not parked")
            if not self.administrator(trusted) and not self._owned(job, trusted, workspace):
                raise PermissionError("parked release extension denied")
            limit = job["parked_at"] + PARK_MAX_SECONDS
            if job["park_expires_at"] >= limit:
                raise ValueError("This release has reached the longest parking allowed")
            job["park_expires_at"] = min(max(job["park_expires_at"], time.time()) + PARK_EXTENSION_SECONDS, limit)
            job.setdefault("park_extensions", []).append({"by": trusted["user_id"], "at": time.time()})
            self._save(job)
            return {"job_id": job["job_id"], "status": job["status"], "park_expires_at": job["park_expires_at"]}

    def _parked_watch(self):
        """Check parked releases on a timer, since nothing else wakes the queue when an audit decides or a deadline passes."""
        while not self.stopping:
            time.sleep(PARK_WATCH_SECONDS)
            try:
                with self.lock:
                    if not any(job.get("status") == "parked" for job in self.jobs.values()):
                        self._parked_watcher = None
                        return
                    self._start_next()
            except Exception as error:
                broker_log("parked release check failed: " + type(error).__name__)

    def audit_request(self, request, args, trusted, workspace):
        """Answer the app's audit watcher: pending launches, acknowledgements, verdicts and snapshots."""
        action = args.get("action")
        if action == "pending":
            if set(args) - {"action"}:
                raise ValueError("pending takes no arguments")
            try:
                expired = self.audit.sweep_timeouts()
                launches = self.audit.pending_launches()
                cards = self.audit.open_cards()
                feedback = self.audit.pending_feedback()
                verdicts = self.audit.pending_verdicts()
                listening = self.audit.open_audit_chats()
            except OSError:
                return {"launches": [], "expired": [], "cards": [], "feedback": [], "verdicts": [],
                        "open_audits": []}
            owners = {}
            for item in self.work.values():
                if item.get("audit_id") and item.get("user_id"):
                    owners.setdefault(item["audit_id"], item["user_id"])
            for card in cards:
                card["user_id"] = owners.get(card["audit_id"])
            # Post-build verdicts land after the builder's job finished, so the watcher posts them.
            for verdict in verdicts:
                verdict["user_id"] = owners.get(verdict["audit_id"])
            # Open audits whose builder chat the watcher reads for later user messages.
            open_audits = [{**row, "user_id": owners[row["audit_id"]]} for row in listening
                           if owners.get(row["audit_id"])]
            return {"launches": launches, "expired": expired, "cards": cards, "feedback": feedback,
                    "verdicts": verdicts, "open_audits": open_audits}
        if action == "snapshot":
            if set(args) - {"action", "audit_id", "task_id"}:
                raise ValueError("snapshot takes audit_id or task_id")
            audit_id = args.get("audit_id")
            if not audit_id and isinstance(args.get("task_id"), str):
                audit = self.audit.latest_for_task(args["task_id"])
                if audit is None:
                    raise ValueError("no audit for that task_id")
                audit_id = audit["id"]
            if not isinstance(audit_id, str) or not audit_id:
                raise ValueError("audit_id or task_id required")
            snap = self.audit.snapshot(audit_id)
            if not self.administrator(trusted):
                owned = any(item.get("audit_id") == audit_id and self._owned(item, trusted, workspace)
                            for item in self.work.values())
                if not owned:
                    raise PermissionError("build audit snapshot denied")
            return snap
        if action == "answer_card":
            if set(args) - {"action", "card_id", "answer"}:
                raise ValueError("answer_card takes card_id and answer")
            card_id = args.get("card_id")
            if not isinstance(card_id, str) or not card_id:
                raise ValueError("card_id required")
            card = self.audit.card(card_id)
            if not self.administrator(trusted):
                owned = any(item.get("audit_id") == card["audit_id"]
                            and self._owned(item, trusted, workspace)
                            for item in self.work.values())
                if not owned:
                    raise PermissionError("build audit card answer denied")
            answered = self.audit.answer_card(card_id, args.get("answer"), trusted.get("user_id"))
            if answered.get("rejudge"):
                self._audit_enqueue_launch(card["audit_id"], answered["rejudge"])
            self._audit_advance(card["audit_id"])
            return {"card": answered, "audit": self.audit.snapshot(card["audit_id"])}
        if not self.administrator(trusted):
            raise PermissionError("Administrator build audit action required")
        if action == "ack":
            if set(args) - {"action", "launch_id", "session_id", "model", "family", "agent_id"}:
                raise ValueError("ack takes launch_id, session_id, model and optional family and agent_id")
            launch = self.audit.acknowledge_launch(
                args.get("launch_id"), args.get("session_id"), args.get("model"),
                args.get("family"), args.get("agent_id"),
            )
            self._audit_advance(launch["audit_id"])
            return {"launch": launch, "audit": self.audit.snapshot(launch["audit_id"])}
        if action == "later_messages":
            if set(args) - {"action", "audit_id", "messages"}:
                raise ValueError("later_messages takes audit_id and messages")
            if not isinstance(args.get("audit_id"), str) or not isinstance(args.get("messages"), list):
                raise ValueError("later_messages needs an audit_id and a list of messages")
            result = self.audit.add_later_messages(args["audit_id"], args["messages"])
            if result["rejudge"]:
                self._audit_enqueue_launch(args["audit_id"], result["rejudge"])
            return result
        if action == "docs_pending":
            if set(args) - {"action"}:
                raise ValueError("docs_pending takes no arguments")
            return {"launches": self._docs_store().pending()}
        if action == "docs_ack":
            if set(args) - {"action", "launch_id", "session_id", "model"}:
                raise ValueError("docs_ack takes launch_id, session_id and model")
            return {"launch": self._docs_store().acknowledge(
                args.get("launch_id"), args.get("session_id"), args.get("model"))}
        if action == "metrics":
            if set(args) - {"action", "window_days"}:
                raise ValueError("metrics takes window_days")
            snapshot = self.audit.metrics(args.get("window_days", 30))
            # The app's summary picks its writer from the configured auditor agents.
            snapshot["auditor_agents"] = self._audit_config() or {}
            return snapshot
        if action == "summary_record":
            if set(args) - {"action", "session_id", "agent_id", "window_days", "metrics_digest"}:
                raise ValueError("summary_record takes session_id, agent_id, window_days and metrics_digest")
            return {"summary": self.audit.record_summary(args.get("session_id"), args.get("agent_id"),
                                                         args.get("window_days"), args.get("metrics_digest"))}
        if action == "feedback_filed":
            if set(args) - {"action", "occurrence_id", "issue_entry"}:
                raise ValueError("feedback_filed takes occurrence_id and issue_entry")
            return {"feedback": self.audit.feedback_filed(args.get("occurrence_id"), args.get("issue_entry"))}
        if action == "verdict_delivered":
            if set(args) - {"action", "verdict_id"}:
                raise ValueError("verdict_delivered takes verdict_id")
            return {"verdict": self.audit.verdict_delivered(args.get("verdict_id"))}
        if action == "task_view":
            # An auditor's read-only view of the one task its own launch audits: recent jobs and the draft diff.
            if set(args) - {"action", "session_id", "path"}:
                raise ValueError("task_view takes session_id and an optional path")
            path = args.get("path")
            if path is not None and (not isinstance(path, str) or not path.strip() or len(path) > 400):
                raise ValueError("task_view path must be one changed file path")
            launch = self.audit.launch_for_session(args.get("session_id"))
            if launch is None:
                raise PermissionError("task_view is only for a launched auditor session")
            item = next((i for i in self.work.values() if i.get("audit_id") == launch["audit_id"]), None)
            if item is None:
                raise ValueError("the audited task is no longer open")
            jobs = sorted((j for j in self.jobs.values() if j.get("task_id") == item.get("task_id")),
                          key=lambda j: j.get("created_at", 0), reverse=True)[:8]
            fields = ("job_id", "operation", "check", "status", "phase", "inputs_sha256", "reason", "created_at")
            return {"task_id": item.get("task_id"), "audit_id": launch["audit_id"],
                    "inputs_sha256": item.get("inputs_sha256"),
                    "jobs": [{key: job.get(key) for key in fields} for job in jobs],
                    "diff": self._audit_diff(launch["audit_id"], path.strip() if path else None),
                    "evidence": self.audit.snapshot(launch["audit_id"]).get("evidence") or []}
        if action == "verdict":
            if set(args) - {"action", "session_id", "verdict", "findings"}:
                raise ValueError("verdict takes session_id, verdict and findings")
            launch = self.audit.launch_for_session(args.get("session_id"))
            if launch is None:
                raise ValueError("no launched auditor session with that id")
            result = self.audit.record_verdict(
                launch["audit_id"], launch["stage"], launch["agent_id"],
                args.get("verdict"), args.get("findings"),
            )
            self.audit.finish_launches(launch["audit_id"], launch["role"], "finished")
            try:
                # Findings that name a root cause become grouped audit-feedback Issues, filed by
                # the app watcher from `pending`.
                self.audit.record_verdict_feedback(launch["audit_id"], result.get("findings") or [])
            except Exception as error:
                broker_log("audit feedback grouping failed: " + type(error).__name__)
            snap = self.audit.snapshot(launch["audit_id"])
            try:
                self.audit.record_shadow(
                    launch["audit_id"],
                    {"paths": snap.get("tier_files") or [], "diff_text": "", "diff_lines": 0, "coverage": 0.0},
                    args.get("verdict"),
                )
            except Exception as error:
                broker_log("audit shadow control failed: " + type(error).__name__)
            self._audit_advance(launch["audit_id"])
            return {"result": result, "audit": self.audit.snapshot(launch["audit_id"])}
        raise ValueError("unsupported build audit action")

    def handle(self, request):
        """Answer one broker request; finish and check replies name an uncertain release holding the queue."""
        result = self._handle(request)
        args = request.get("arguments")
        if (isinstance(result, dict) and isinstance(args, dict) and request.get("name") in {"build_work", "v3_build_work"}
                and args.get("action") in {"finish", "check"}):
            with self.lock:
                hold = self._queue_hold()
            if hold is not None:
                result = {**result, "queue_held_by": hold}
        return result

    def _handle(self, request):
        """Authorize broker operations and classify actual compiler consumers before a frozen release is admitted."""
        if not isinstance(request, dict) or set(request) - {"id", "name", "arguments", "workspace", "timeout_seconds", "trusted"}:
            raise ValueError("invalid broker request")
        trusted, workspace, args = request.get("trusted"), request.get("workspace"), request.get("arguments", {})
        if not isinstance(trusted, dict) or not {"user_id", "session_id"} <= set(trusted) or set(trusted) - {"user_id", "session_id", "lease_until", "access_fingerprint", "local_caller", "broker_scope", "session_name", "administrator", "revoke_reason"} or not isinstance(trusted.get("administrator", False), bool):
            raise ValueError("trusted caller required")
        if not isinstance(trusted["user_id"], str) or not 1 <= len(trusted["user_id"]) <= 128 or "\0" in trusted["user_id"]:
            raise ValueError("invalid caller")
        try:
            if str(uuid.UUID(workspace)) != workspace or trusted["session_id"] != workspace:
                raise ValueError("workspace/session mismatch")
        except (TypeError, AttributeError):
            raise ValueError("invalid workspace")
        if not isinstance(args, dict):
            raise ValueError("arguments must be an object")
        # Each chat call carries its current title: tasks begun before the chat had one pick it up here.
        if session_name(trusted) and not trusted.get("local_caller"):
            with self.lock:
                if refresh_session_names(self.work, workspace, session_name(trusted)):
                    self._save_work()
        name = request.get("name")
        if not isinstance(name,str):raise ValueError("Broker tool name required")
        # Steward requests work while drained: they neither start nor change build work.
        if name in {"broker_events","steward_event","broker_incidents","steward_action"}:return self.steward_request(name,trusted,workspace,args)
        # Read-only, and its health probes can wait 90 s: never under the broker lock.
        if name == "v3_build_uncertain_check":return self.uncertain_check_request(args,trusted,workspace)
        if name in {"v3_production","v3_production_decide"} or (name=="build_work" and args.get("action") in production.AGENT_ACTIONS):
            return self.production.handle(name,trusted,args)
        if name=="build_service_maintenance"and args.get("action")=="stacks":
            # Taken before the broker lock, so it shows what the other threads are doing, not them waiting on it.
            if not trusted.get("local_caller")or set(args)-{"action"}:raise PermissionError("Operator stack dump only")
            return write_thread_stacks(self.work_dir/"diagnostics")
        if name == "v3_build_dashboard":
            # Before any broker-lock hold (broker_arguments below takes it for every request): the page is built by _build_dashboard, which takes the lock only for broker state.
            if args or not self.administrator(trusted):
                raise PermissionError("administrator build dashboard denied")
            self._incoming_lease(trusted)
            return self._build_dashboard(trusted, workspace)
        # The normalized recursive call carries legacy task_id and cannot create/select again.
        with self.lock:
            normalized,context=self.broker_arguments(request,args)
        # #94: a status naming another chat's task by broker_id comes back rewritten as status task_id.
        if context is None and normalized is not args:return self.handle({**request,"arguments":normalized})
        if context is not None:
            fresh=context.pop("_fresh")
            before=(canonical(self.work),len(self.jobs))if fresh else None
            try:result=self.handle({**request,"arguments":normalized})
            except ValueError:
                if fresh:
                    with self.lock:self.release_refused_request(fresh,before)
                raise
            if isinstance(result,dict):
                result=dict(result);result["broker_id"]=context["broker_id"]
                if name in {"file_list","file_read","file_search","file_edit","file_write"}:result["task_created"]=context["selection"]=="created"
                if result.get("job_id"):
                    result["broker_job_id"]=result["job_id"]
                    job=self.jobs.get(result["job_id"],{})
                    if job.get("status")=="completed"and job.get("operation")in {"build_deploy","ui_deploy","plugin_deploy","host_service_deploy"}:result["broker_release_id"]=result["job_id"]
                context.update({k:result[k]for k in ("broker_job_id","broker_release_id")if k in result})
                item=self.work.get(hashlib.sha256(canonical([trusted["user_id"],workspace,context["broker_id"]])).hexdigest(),{})
                context.update(state=item.get("status",context["state"]),summary=item.get("summary",""))
                result["broker_context"]=context
            return result
        # A take_over is not liveness: its warning reads the heartbeat the other session last left.
        if isinstance(args.get("task_id"),str)and args.get("action")!="take_over":
            with self.lock:self.scheduler.touch_task(args,trusted,workspace)
        if name in ("workspace_seed","source_review","source_patch","v3_workspace_status","v3_workspace_action") or (name=="v3_cargo_task" and "task_id" not in args):
            return self.workspace_request(name,args,trusted,workspace)
        if name=="live_file_write":
            return self.live_file_write(args)
        if name=="checkout_write":
            return self.checkout_write(args,trusted)
        if name=="checkout_git":
            return self.checkout_git(args,trusted)
        if name=="build_work"and args.get("action")=="checkout_git_owner":
            return self.checkout_git_owner(args,trusted)
        if name=="build_work"and args.get("action")=="authorship_adopt":
            return self.authorship_adopt(args,trusted)
        if name=="v3_cargo_task":return self.cargo_request(args,trusted,workspace)
        if name=="build_work"and args.get("action") in {"retry_verified_failed_release","retry_packaging_release"}:
            return self.retry_verified_failed_release(request,args)
        if name=="build_work"and args.get("action")=="dependency_cache_status":
            # The app adds request_id and the task to every build_work call.
            if set(args)-{"action","request_id","task_id"} or not self.administrator(trusted):raise PermissionError("Administrator dependency cache read required")
            return self.package_cache.status()
        if name=="build_work"and args.get("action")=="prepare_dependency_cache":return self.prepare_dependency_cache(request,args)
        if name=="build_work"and args.get("action")=="prepare_ui_test_runtime":return self.provision_ui_test_runtime(request,args)
        if name=="build_work"and args.get("action")in self.ui_publication.recovery_actions:return self.ui_publication.recover(request,args)
        if name=="build_work"and args.get("action")=="ui_rollback_preview":
            result=dict(self.ui_publication.rollback_preview(request,args))
            result["patch"]=checked_git_modes(result["patch"])
            return result
        if name=="build_service_sidekick":
            return self.sidekick_switch(trusted,args)
        if name=="build_work"and args.get("action")=="test_group":return self.test_group_request(args,trusted,workspace)
        if name=="build_work"and args.get("action")=="docs_daily":return self.docs_daily_request(args,trusted)
        if name=="build_work"and args.get("action")=="ui_waivers":return self.set_ui_waivers(args,trusted,workspace)
        if name=="build_work"and args.get("action")=="check":
            if set(args)-{"action","task_id","check","expected_inputs_sha256","timeout_seconds","request_id","compiler_memory_cap","test_filter","feature_profile","ui_tests","source","python_tests"}:
                raise ValueError("Unsupported check arguments: "+", ".join(sorted(set(args)-{"action","task_id","check","expected_inputs_sha256","timeout_seconds","request_id","compiler_memory_cap","test_filter","feature_profile","ui_tests","source","python_tests"})))
            return self.cargo_request({"task_id":args.get("task_id"),"task":args.get("check","check"),"expected_inputs_sha256":args.get("expected_inputs_sha256"),"timeout_seconds":args.get("timeout_seconds",600),**({"request_id":args["request_id"]} if "request_id" in args else {}),**({"compiler_memory_cap":args["compiler_memory_cap"]}if "compiler_memory_cap"in args else{}),**({"test_filter":args["test_filter"]}if "test_filter"in args else{}),**({"feature_profile":args["feature_profile"]}if "feature_profile"in args else{}),**({"ui_tests":args["ui_tests"]}if "ui_tests"in args else{}),**({"python_tests":args["python_tests"]}if "python_tests"in args else{}),**({"source":args["source"]}if "source"in args else{})},trusted,workspace)
        with self.lock:
            if name == "build_service_maintenance":
                if not(trusted.get("local_caller") or self.administrator(trusted)) or set(args)-{"action","task_id"} or args.get("action") not in {"status","drain","resume"}:raise PermissionError("Operator or administrator maintenance required")
                if args["action"]!="status":
                    state={"drained":args["action"]=="drain","task_id":args.get("task_id") if args["action"]=="drain" else None}
                    temporary=self.maintenance_file.with_suffix(".tmp")
                    fd=os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_TRUNC|os.O_NOFOLLOW,0o600)
                    with os.fdopen(fd,"w") as stream:json.dump(state,stream);stream.flush();os.fsync(stream.fileno())
                    os.replace(temporary,self.maintenance_file)
                    self.log_event("maintenance_drain"if state["drained"]else"maintenance_resume",detail={"task_id":state["task_id"],"local":bool(trusted.get("local_caller"))},
                                   session_name=session_name(trusted),session_id=trusted["session_id"])
                    if not state["drained"]:
                        self._start_next()
                return {**self._maintenance(),"held_by":self._queue_hold(serving=True),"busy":bool(self.active or self.active_ui or any(j["status"]=="running"for j in self.jobs.values())),"queued":sum(j["status"]=="queued" for j in self.jobs.values())}
            read_actions={"heartbeat","status","review","preflight","receipt","list","get","read","search","job","artifact","reservations","resources","takeover_preview","note","notes"}
            read_names={"v3_build_status","v3_worker_job","v3_build_dashboard","v3_build_audit","v3_supply_chain","v3_opt_in_tests","v3_build_result","administrator_host_lease","administrator_host_revoke","v3_build_cancel","v3_build_leftovers","v3_build_progress","v3_source_list","v3_source_read","v3_source_read_batch","v3_source_search","v3_source_receipt","file_list","file_read","file_search"}
            # Isolated task work (edits, checks, finish) is admitted while drained; _start_next holds its jobs until resume.
            task_work=name in {"build_work","v3_build_work","v3_cargo_task","v3_source_prepare","v3_source_apply","v3_source_apply_prepared","file_edit","file_write"}and args.get("action")not in {"reconcile_release","reload_resource_policy","reload_memory_policy"}
            if name not in read_names and args.get("action") not in read_actions and not task_work and not self._maintenance_allowed(trusted,args):raise PermissionError("Build service drained; new work disabled")
            if name == "performance_work":
                return self.performance.handle(trusted, workspace, args)
            if name == "v3_build_scheduler":
                if not self.administrator(trusted):raise PermissionError("Administrator scheduler denied")
                self._incoming_lease(trusted)
                return self.scheduler.handle(args,trusted,workspace)
            if name == "v3_build_audit":
                return self.audit_request(request, args, trusted, workspace)
            if name == "build_work":
                return self.unified_build(request, args)
            if name in ("file_list", "file_read", "file_search", "file_edit", "file_write"):
                return self.unified_files(request, trusted, workspace, args)
            if name == "v3_build_rebuild_checkout":
                return self.rebuild_checkout(args, trusted, workspace)
            if name == "v3_build_adopt_release":
                if (not trusted.get("local_caller") or trusted["user_id"] not in scheduler_module.LOCAL_OPERATORS
                        or workspace != LOCAL_WORKSPACE or set(args) not in ({"job_id"}, {"job_id", "accept_ui_failure", "reason"})):
                    raise PermissionError("local release reconciliation required")
                if "accept_ui_failure" in args:
                    return self._accept_ui_failure(args, trusted, workspace)
                job = self.jobs.get(args["job_id"])
                if self._release_in_flight():
                    raise self._queue_busy_error()
                if not job:
                    raise ValueError("Unknown broker job")
                if any(other["status"] == "uncertain" and other.get("effects_started")
                       and other.get("finished_at", 0) > job.get("finished_at", 0)
                       for other in self.jobs.values()):
                    raise ValueError("newer uncertain release requires review")
                if job.get("operation")=="plugin_deploy" and job.get("phase")=="checking_ui":
                    return self._reconcile_plugin_publication(job,trusted,workspace)
                if job.get("operation")=="build_deploy" and job.get("phase")=="checking_ui":
                    return self._reconcile_build_ui_check(job,trusted,workspace)
                if (job.get("operation")=="build_deploy" and job.get("phase") in ADOPTABLE_PHASES
                        and (self.state/job["job_id"]/"admitted_base.tar").is_file()):
                    return self._reconcile_build_promotion(job,trusted)
                if not self._runtime_release_matches(job):
                    raise ValueError("uncertain release does not match healthy runtime")
                job["operator_adopted_at"] = time.time()
                job["reason"] = ("healthy deployed images accepted as queue base; "
                                 "checkout promotion conflict remains")
                self._save(job)
                self._start_next()
                return {"job_id": job["job_id"], "status": job["status"],
                        "operator_adopted": True, "checkout_promotion": "conflicted"}
            if name == "v3_build_mark_not_installed":
                if (not trusted.get("local_caller") or trusted["user_id"] not in scheduler_module.LOCAL_OPERATORS
                        or workspace != LOCAL_WORKSPACE or set(args) != {"job_id"}):
                    raise PermissionError("local release reconciliation required")
                return self._mark_not_installed(args["job_id"])
            if name == "v3_build_extend_park":
                return self._extend_park(args, trusted, workspace)
            if name == "v3_build_cancel":
                return self._cancel_job(args, trusted, workspace)
            if name == "v3_build_reconcile":
                # The Builds page's reconcile button: the same bounded session reconcile agents use.
                if set(args) - {"job_id", "reconcile", "reason", "request_id"}:
                    raise ValueError("unsupported reconcile argument")
                self._dashboard_cache = None
                return self._session_reconcile(args, trusted, workspace)
            if name == "v3_build_retention_clearance":
                if (not trusted.get("local_caller") or trusted["user_id"] not in scheduler_module.LOCAL_OPERATORS
                        or workspace != LOCAL_WORKSPACE):
                    raise PermissionError("local operator reconciliation required")
                if set(args) != {"notice_id", "unique_work_preserved", "effects_reconciled"} or args["unique_work_preserved"] is not True or args["effects_reconciled"] is not True:
                    raise ValueError("Explicit unique-work and effect reconciliation required")
                if self.active or self.active_ui or any(j.get("status") in {"queued", "running", "needs_decision"} for j in self.jobs.values()):
                    raise ValueError("build queue must be idle")
                self._reconcile_leftover_state()
                key, item = next(((k,t) for k,t in self.work.items()
                    if t.get("leftover_notice", {}).get("id") == args["notice_id"]), (None, None))
                if not item or item.get("status") != "closed" or item.get("job_id") == "4f605f3b-4444-4447-a511-3a9d4b9677df":
                    raise ValueError("unchanged unpinned terminal task notice required")
                job = self.jobs.get(item.get("job_id"), {})
                if job.get("status") not in {"failed", "interrupted", "uncertain", "stale"}:
                    raise ValueError("unresolved terminal job required")
                root = self.work_dir / "trees" / key
                source_digest = context_digest(release.snapshot(root, TASK_CONTEXT, context_digest))[0]
                item["retention_clearance"] = {"at": time.time(), "source_digest": source_digest,
                    "job_digest": hashlib.sha256(canonical(job)).hexdigest(),
                    "notice_id": args["notice_id"], "unique_work_preserved": True, "effects_reconciled": True}
                self._save_work()
                return {"task_id": item["task_id"], "status": "cleared_for_retention",
                        "grace_seconds": 7200}
            if name == "v3_build_leftovers":
                if args:
                    raise ValueError("Leftover notice read takes no arguments")
                self._incoming_lease(trusted)
                policy = self._reconcile_leftover_state()
                rows = self._leftover_views(trusted, workspace)
                return {"notices": rows[:20], "total": len(rows), "policy": policy}
            if name == "v3_build_leftover_review":
                return self._review_leftover(args, trusted, workspace)
            if name == "v3_opt_in_tests":
                # Report-only view of the nightly opt-in test run for the Dashboard card and its alert.
                if args or not (self.administrator(trusted) or trusted.get("local_caller") is True):
                    raise PermissionError("administrator opt-in test report denied")
                self._incoming_lease(trusted)
                return opt_in_tests_summary()
            if name == "v3_supply_chain":
                # Report-only view for the administrator Dashboard card and its alerts.
                if args or not self.administrator(trusted):
                    raise PermissionError("administrator supply-chain report denied")
                self._incoming_lease(trusted)
                return supply_chain_summary()
            if name == "v3_build_result":
                if (not self.administrator(trusted)
                        or set(args) != {"job_id"}
                        or not isinstance(args["job_id"], str)
                        or not re.fullmatch(r"[0-9a-f-]{36}", args["job_id"])):
                    raise PermissionError("administrator build result denied")
                self._incoming_lease(trusted)
                job = self.jobs.get(args["job_id"])
                if job is None:
                    return {"job": None}
                # Return a single durable job, including older jobs outside the
                # dashboard's 20-row window; never expose its host lease.
                view = self._view(job, administrator=True, detail="full")
                view.pop("access_fingerprint", None)
                view["started_at"] = job.get("started_at")
                view["finished_at"] = job.get("finished_at")
                view["phase_history"] = job.get("phase_history", [])[-32:]
                view["rust_tests"] = self._rust_test_result(job)
                view["resources"]=self.resources.snapshot(job["job_id"])
                return {"job": view}
            if name in ("administrator_host_lease", "administrator_host_revoke"):
                if args:
                    raise ValueError("internal lease control takes no arguments")
                incoming = self._incoming_lease(trusted) if name == "administrator_host_lease" else None
                # A workspace operation (source report, workspace seed) renews a transient
                # entry under its own fingerprint. That lease is not build authority, so it
                # neither revokes nor renews the session's build jobs, and a build renewal
                # leaves a running operation's entry alone; only an explicit revoke ends it.
                # A revoke names why, and the job's failure shows it.
                reason = trusted.get("revoke_reason")
                reason = reason[:120] if isinstance(reason, str) and reason.startswith("revoked: ") else "revoked: host job authorization withdrawn"
                presented = incoming[1] if incoming else trusted.get("access_fingerprint")
                operation = any(
                    job.get("workspace") == workspace and job["access_fingerprint"] == presented
                    for job in self.workspace_leases.values())
                updated = self.performance.leases(trusted, workspace, incoming)
                for job in list(self.workspace_leases.values()):
                    if not self._session_owned(job, trusted, workspace):
                        continue
                    if incoming:
                        if job["lease_until"] > time.time() and job["access_fingerprint"] == incoming[1] and not job.get("revoked"):
                            job["lease_until"] = incoming[0]
                            updated += 1
                    elif not operation or job["access_fingerprint"] == presented:
                        # A cancelled workspace operation ends only its own entry.
                        job["revoked"] = True
                        updated += 1
                if operation:
                    return {"updated": updated}
                if incoming:
                    # The session's live authority also keeps its open tasks owned while it waits on the user.
                    self.scheduler.store.keep_alive(self.scheduler.owner(trusted, workspace), SESSION_TASK_KEEP_ALIVE_SECONDS)
                for job in self.jobs.values():
                    if not self._session_owned(job, trusted, workspace) or job["status"]not in ("queued","running"):
                        continue
                    if incoming:
                        deadline, fingerprint = incoming
                        if job.get("revoked"):
                            continue
                        if job.get("access_fingerprint") != fingerprint:
                            job["revoked"] = True
                            job["revoke_reason"] = "revoked: build permission changed"
                            self._save(job)
                            updated += 1
                            continue
                        # Expired authorization cannot be revived by renewal.
                        if job.get("lease_until", 0) <= time.time():
                            continue
                        # A queued isolated release or deployment keeps its bounded
                        # commit lease while still accepting live revocation.
                        job["lease_until"] = max(job["lease_until"], deadline) if job.get("effects_started") or job.get("isolated") else deadline
                    else:
                        job["revoked"] = True
                        job["revoke_reason"] = reason
                    self._save(job)
                    updated += 1
                return {"updated": updated}
            if name == "v3_source_read_batch":
                if set(args) != {"task_id", "requests"} or not isinstance(args["requests"], list) or not 1 <= len(args["requests"]) <= 4:
                    raise ValueError("one to four task source reads required")
                results = []
                for part in args["requests"]:
                    if not isinstance(part, dict):
                        raise ValueError("source read request must be an object")
                    nested = {"name": "v3_source_read", "arguments": {"task_id": args["task_id"], **part},
                              "trusted": trusted, "workspace": workspace}
                    results.append(self.handle(nested))
                if len(canonical(results)) > 48000:
                    raise ValueError("batch source read exceeds result bound")
                return {"task_id": args["task_id"], "results": results}
            if name == "v3_source_search":
                if set(args) - {"task_id", "query", "limit", "path", "regex"} or not {"task_id", "query"} <= set(args):
                    raise ValueError("task_id and query required")
                regex = args.get("regex", False)
                if type(regex) is not bool:
                    raise ValueError("regex must be true or false")
                task_id, query = args["task_id"], args["query"]
                limit, scope = args.get("limit", 30), args.get("path", "")
                if (not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id)
                        or not isinstance(query, str) or not 1 <= len(query) <= 120
                        or any(ord(char) < 32 for char in query)
                        or type(limit) is not int or not 1 <= limit <= 50
                        or not isinstance(scope, str) or len(scope) > 240
                        or (scope and (not re.fullmatch(r"[A-Za-z0-9_./-]+", scope)
                            or any(part in ("", ".", "..") for part in scope.split("/"))))):
                    raise ValueError("bounded task search required")
                key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
                item = self.work.get(key)
                if not item or item.get("mode") != "isolated" or item["status"] != "open":
                    raise ValueError("open isolated task required")
                key = item.get("key", key)
                root = self.work_dir / "trees" / key
                source = root / "v3"
                if regex:
                    try:
                        re.compile(query)
                    except re.error as error:
                        raise ValueError("invalid regex: " + str(error)) from None
                matches = []
                regex_files = []
                scanned = skipped = 0
                # A path narrows the walk to one file or folder; otherwise every source folder.
                folders = (scope,) if scope else ("src", "crates", "abilities", "plugins", "tests", "ui", "web", "tools", "docs", "config", "build-service")
                for folder in folders:
                    top = source
                    for part in folder.split("/"):
                        top = top / part
                        if top.is_symlink(): raise ValueError("task search path contains symlink")
                    if scope and not top.exists():
                        raise missing_search_path(source, scope)
                    for path in ([top] if top.is_file() else sorted(top.rglob("*"))):
                        if path.is_symlink() or not path.is_file():
                            continue
                        if path.suffix.lower() not in TASK_SEARCH_SUFFIXES:
                            # A silently empty result for a file type the scan skips reads as
                            # "no matches"; say the type is unsupported instead.
                            if top.is_file():
                                raise ValueError("unsupported task search file type: "
                                                 + (path.suffix or "no extension")
                                                 + "; use file_read, or search a supported source file")
                            skipped += 1
                            continue
                        scanned += 1
                        if scanned > 3000:
                            raise ValueError("task source search exceeds file bound")
                        if regex:
                            regex_files.append(path)
                            continue
                        data = path.read_bytes()
                        if len(data) > 1024 * 1024 or b"\0" in data:
                            continue
                        for line_no, line in enumerate(data.decode("utf-8", "replace").splitlines(), 1):
                            if query in line:
                                matches.append({"path": path.relative_to(source).as_posix(),
                                                "line": line_no, "text": line[:200]})
                                if len(matches) >= limit:
                                    return {"task_id": task_id, "matches": matches, "truncated": True}
                if not scanned and skipped:
                    raise ValueError("unsupported task search path: no searchable source file under "
                                     + (scope or ".") + "; use file_read for other file types")
                if regex:
                    found, truncated = regex_search(query, regex_files, limit)
                    matches = [{"path": regex_files[index].relative_to(source).as_posix(), "line": line_no, "text": text}
                               for index, line_no, text in found]
                    return {"task_id": task_id, "matches": matches, "truncated": truncated}
                return {"task_id": task_id, "matches": matches, "truncated": False}
            if name == "v3_source_list":
                if set(args) - {"task_id", "path", "offset", "limit", "pattern"} or "task_id" not in args:
                    raise ValueError("source list requires task_id and optional directory path and pattern")
                task_id, name_path = args["task_id"], args.get("path", "")
                offset, limit = args.get("offset", 0), args.get("limit", 100)
                if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
                    raise ValueError("bounded task ID required")
                if not isinstance(name_path, str) or len(name_path) > 240:
                    raise ValueError("bounded source directory path required")
                parts = name_path.split("/") if name_path else []
                if (name_path and (not re.fullmatch(r"[A-Za-z0-9_./-]+", name_path)
                        or any(part in ("", ".", "..") for part in parts)
                        or (parts[0] not in SOURCE_LIST_DIRS and name_path not in {"services","services/system-monitoring"}
                            and not monitoring_component.package_path("v3/"+name_path) and not release.inspection_path("v3/" + name_path)))):
                    raise ValueError("source list path denied")
                if type(offset) is not int or offset < 0 or type(limit) is not int or not 1 <= limit <= 100:
                    raise ValueError("bounded source list page required")
                key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
                item = self.work.get(key)
                if not item or item.get("mode") != "isolated" or item["status"] != "open":
                    raise ValueError("open isolated task required")
                key = item.get("key", key)
                root = self.work_dir / "trees" / key
                source_root = root / "v3"
                source = source_root
                for part in parts:
                    source = source / part
                    if source.is_symlink():
                        raise ValueError("source list path denied")
                if not source.exists():
                    raise ValueError("source directory does not exist")
                if not source.is_dir() or not source.resolve().is_relative_to(source_root.resolve()):
                    raise ValueError("source path is not a directory")
                pattern = args.get("pattern")
                if pattern is not None:
                    # A pattern lists matching files at any depth below path, by whole file name.
                    if not isinstance(pattern, str) or not 1 <= len(pattern) <= 200:
                        raise ValueError("source list pattern must be a 1-200 character glob")
                    import fnmatch
                    entries, scanned = [], 0
                    for child in source.rglob("*"):
                        scanned += 1
                        if scanned > 200000:
                            raise ValueError("source list pattern scan exceeds the 200000-entry bound; narrow path")
                        relative = child.relative_to(source_root).as_posix()
                        segments = relative.split("/")
                        if (child.is_symlink() or not child.is_file() or not fnmatch.fnmatchcase(child.name, pattern)
                                or (not parts and segments[0] not in SOURCE_LIST_DIRS | SOURCE_LIST_FILES)
                                or any(s in (".git", "target", "node_modules", "__pycache__") for s in segments)
                                or not re.fullmatch(r"[A-Za-z0-9_./-]{1,240}", relative)):
                            continue
                        entries.append({"name": child.name, "path": relative, "kind": "file"})
                        if len(entries) > 3000:
                            raise ValueError("source list pattern matches exceed the 3000-entry bound; narrow path or pattern")
                    entries.sort(key=lambda entry: entry["path"])
                    page = entries[offset:offset + limit]
                    return {"task_id": task_id, "path": name_path, "pattern": pattern, "entries": page,
                            "offset": offset, "next_offset": offset + len(page),
                            "has_more": offset + len(page) < len(entries),
                            "workspace_inputs_sha256": context_digest(
                                release.snapshot(root, TASK_CONTEXT, context_digest))[0]}
                # The broker task owns these files; session workspace seeding is unrelated.
                entries = []
                for child in source.iterdir():
                    if child.is_symlink():
                        continue
                    relative = child.relative_to(source_root).as_posix()
                    if not parts and child.name not in SOURCE_LIST_DIRS | SOURCE_LIST_FILES:
                        continue
                    if not re.fullmatch(r"[A-Za-z0-9_./-]{1,240}", relative):
                        continue
                    if child.is_dir():
                        kind = "directory"
                    elif child.is_file():
                        kind = "file"
                    else:
                        continue
                    entries.append({"name": child.name, "path": relative, "kind": kind})
                    if len(entries) > 3000:
                        raise ValueError("source directory exceeds entry bound")
                entries.sort(key=lambda entry: entry["name"])
                page = entries[offset:offset + limit]
                return {"task_id": task_id, "path": name_path, "entries": page,
                        "offset": offset, "next_offset": offset + len(page),
                        "has_more": offset + len(page) < len(entries),
                        "workspace_inputs_sha256": context_digest(
                            release.snapshot(root, TASK_CONTEXT, context_digest))[0]}
            if name == "v3_source_read":
                if set(args) - {"task_id", "path", "offset", "limit", "outline", "focus"} or not {"task_id", "path"} <= set(args):
                    raise ValueError("source read requires task_id and path")
                if args.get("outline") not in (None, True, False) or args.get("focus") is not None and not (
                        isinstance(args["focus"], str) and 3 <= len(args["focus"]) <= 300):
                    raise ValueError("source read outline must be true or false and focus a 3-300 character sentence")
                if args.get("outline") is True and args.get("focus") is not None:
                    raise ValueError("source read takes outline or focus, not both")
                task_id, name_path = args["task_id"], args["path"]
                if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
                    raise ValueError("bounded task ID required")
                if not isinstance(name_path, str) or not re.fullmatch(r"[A-Za-z0-9_./-]{1,240}", name_path):
                    raise ValueError("bounded source path required")
                parts = name_path.split("/")
                if (any(part in ("", ".", "..") for part in parts) or parts[0] == "workspaces"
                        or (parts[0] == "data" and not release.inspection_path("v3/" + name_path))):
                    raise ValueError("source read path denied")
                offset, limit = args.get("offset", 1), args.get("limit", 200)
                if type(offset) is not int or offset < 1 or type(limit) is not int or not 1 <= limit <= 200:
                    raise ValueError("bounded source line range required")
                key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
                item = self.work.get(key)
                if not item or item.get("mode") != "isolated" or item["status"] != "open":
                    raise ValueError("open isolated task required")
                key = item.get("key", key)
                root = self.work_dir / "trees" / key
                source = root / "v3"
                for part in parts:
                    source = source / part
                    if source.is_symlink():
                        raise ValueError("source file unavailable")
                if source.is_symlink() or not source.resolve().is_relative_to((root / "v3").resolve()):
                    raise ValueError("source file unavailable")
                if source.is_dir():
                    raise ValueError("source path is a directory; use v3_source_list")
                if not source.exists():
                    raise source_not_found("source file does not exist: " + name_path)
                if not source.is_file():
                    raise ValueError("source file unavailable")
                if release.inspection_path("v3/" + name_path) and source.suffix in {".db", ".sqlite", ".sqlite3"}:
                    result = read_sqlite_snapshot(source, offset, limit)
                    return {"task_id": task_id, "path": name_path, "offset": offset,
                            **result, "workspace_inputs_sha256": context_digest(
                                release.snapshot(root, TASK_CONTEXT, context_digest))[0]}
                data = source.read_bytes()
                if b"\0" in data:
                    raise ValueError("source read refused: %s is binary (contains NUL bytes); only text files are read" % name_path)
                if len(data) > 1024 * 1024:
                    raise ValueError("source read exceeds the 1 MiB (1048576-byte) text bound: %s is %d bytes; use file_search "
                                     "on this path, then read the matching lines" % (name_path, len(data)))
                text = data.decode("utf-8")
                lines = text.splitlines()
                digest = context_digest(release.snapshot(root, TASK_CONTEXT, context_digest))[0]
                if args.get("outline") is True:
                    return {"task_id": task_id, "path": name_path, "outline": source_outline(name_path, lines),
                            "total_lines": len(lines), "workspace_inputs_sha256": digest}
                selected = lines[offset - 1:offset - 1 + limit]
                focus = args.get("focus")
                # A focus read trims its plain page to the bound: Scout narrows the whole text instead.
                while focus is not None and selected and len(canonical(selected)) > 16000:
                    selected.pop()
                size = len(canonical(selected))
                if size > 16000:
                    raise ValueError("source read result exceeds the 16000-byte page bound (%d bytes for %d lines): "
                                     "request fewer lines with limit, or pass focus" % (size, len(selected)))
                result = {"task_id": task_id, "path": name_path, "offset": offset,
                          "lines": selected,
                          "total_lines": len(lines),
                          "workspace_inputs_sha256": digest}
                if focus is not None:
                    # The worker read's shape: the engine's Scout step keeps only the part matching the focus.
                    result["scout_source"] = {"text": text, "blocks": source_outline(name_path, lines)}
                return result
            if name == "v3_source_receipt":
                if set(args) != {"task_id", "request_id"}:
                    raise ValueError("bridge source receipt request denied")
                item = self.work.get(hashlib.sha256(canonical([trusted["user_id"], workspace, args["task_id"]])).hexdigest())
                receipt = item.get("applies", {}).get(args["request_id"]) if item else None
                if not receipt:
                    raise ValueError("source receipt unavailable: receipts cover source writes by their request_id, "
                                     "not releases; for any release cite its job ID (review shows a closed task's release)")
                return dict(receipt)
            if name == "v3_source_prepare":
                if set(args) != {"task_id", "files", "expected_inputs_sha256"}:
                    raise ValueError("source prepare requires task_id, files and input digest")
                task_id = args["task_id"]
                if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
                    raise ValueError("bounded task ID required")
                item = self.work.get(hashlib.sha256(canonical(
                    [trusted["user_id"], workspace, task_id])).hexdigest())
                if not item or item["status"] != "open" or item.get("mode") != "isolated":
                    raise ValueError("open isolated task required")
                tree = self.work_dir / "trees" / item["key"]
                current, _ = context_digest(release.snapshot(tree, TASK_CONTEXT, context_digest))
                if current != args["expected_inputs_sha256"]:
                    raise ValueError("stale source inputs")
                patch = prepare_new_source_files(args["files"])
                if any((tree / "v3" / entry["path"]).exists() for entry in args["files"]):
                    raise ValueError("prepare accepts only new files")
                paths, patch = inspect_source_patch_corrected(tree / "v3", patch)
                prepared = item.setdefault("prepares", {})
                if len(prepared) >= 8:
                    raise ValueError("task has too many prepared patches")
                prepared_id = uuid.uuid4().hex
                prepared[prepared_id] = {"patch": patch, "inputs_sha256": current,
                                         "patch_sha256": hashlib.sha256(patch.encode()).hexdigest(),
                                         "paths": paths}
                self._save_work()
                return {"task_id": task_id, "prepared_id": prepared_id, "patch": patch,
                        "patch_sha256": prepared[prepared_id]["patch_sha256"],
                        "paths": paths, "workspace_inputs_sha256": current}
            if name in ("v3_source_apply", "v3_source_apply_prepared"):
                # Distinct model schemas converge on one checked, receipted broker write.
                required = ({"task_id", "request_id", "prepared_id", "expected_inputs_sha256"}
                            if name == "v3_source_apply_prepared" else
                            {"task_id", "request_id", "patch", "expected_inputs_sha256"})
                if set(args) != required:
                    raise ValueError("source apply arguments do not match tool")
                task_id, request_id = args["task_id"], args["request_id"]
                if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id) or not isinstance(request_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", request_id):
                    raise ValueError("bounded task and request IDs required")
                item = self.work.get(hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest())
                if not item or item["status"] != "open":
                    raise ValueError("registered open bridge task required")
                if name == "v3_source_apply_prepared":
                    prepared_id = args["prepared_id"]
                    if not isinstance(prepared_id, str) or not re.fullmatch(r"[0-9a-f]{32}", prepared_id):
                        raise ValueError("bounded prepared_id required")
                    prepared = item.get("prepares", {}).get(prepared_id)
                    if not prepared or prepared["inputs_sha256"] != args["expected_inputs_sha256"]:
                        raise ValueError("prepared patch unavailable or stale")
                    patch = prepared["patch"]
                else:
                    patch = args["patch"]
                if not isinstance(patch, str) or not 0 < len(patch.encode()) <= 1024 * 1024:
                    raise ValueError("bounded text patch required")
                digest = hashlib.sha256(canonical(args)).hexdigest()
                receipt = item.setdefault("applies", {}).get(request_id)
                if receipt:
                    if receipt["request_sha256"] != digest:
                        raise ValueError("request_id reused with changed source apply")
                    return dict(receipt)
                isolated = item.get("mode") == "isolated"
                if (self.active is not None or self.active_ui is not None) and not isolated:
                    raise ValueError("build active; source apply denied")
                tree = self.work_dir / "trees" / item["key"] if isolated else self.runner.source
                before_blob = release.snapshot(tree, TASK_CONTEXT, context_digest) if isolated else self.runner.snapshot()
                current, _ = context_digest(before_blob)
                queued = item.get("queued_patch") if isolated else None
                # Only the exact stored request may still use its pre-refresh digest, and only for the
                # acquisition that refreshed the tree after it was stored (another call took the grant).
                # Anything else is judged against the current digest.
                stored = bool(queued and queued["request_id"] == request_id and queued["request_sha256"] == digest
                              and args["expected_inputs_sha256"] == queued["inputs_sha256"] != current
                              and item.get("acquisition_revision") != queued["acquisition_revision"])
                if current != args["expected_inputs_sha256"] and not stored:
                    raise ValueError("stale source inputs")
                source = tree / "v3"
                base_at = (tree / "baseline.tar").stat().st_mtime if isolated else time.time()
                before, from_release = None, False
                if stored:
                    paths, patch, before, base_at = queued["paths"], queued["patch"], queued["base"], queued["base_at"]
                else:
                    try:
                        paths, patch = inspect_source_patch_corrected(source, patch)
                    except ValueError:
                        # A replacement for a queued patch that stopped fitting is made on the current
                        # release; the waiting tree still holds the old base.
                        if not (queued and self.scheduler.waiting(item)):
                            raise
                        paths, patch, before = self._inspect_against_release(patch)
                        base_at, from_release = time.time(), True
                try:
                    self.scheduler.guard(item,trusted,workspace,paths,request_id,patch=patch)
                except scheduler_module.Conflict as conflict:
                    if not isolated:
                        raise
                    if stored:
                        summary = {"request_id": queued["request_id"], "paths": queued["paths"], "fit": queued.get("fit")}
                    else:
                        if before is None:
                            before = file_digests(blob_files(before_blob, paths))
                        summary = self._queue_patch(item, request_id, digest, patch, paths, current, before, base_at)
                    raise scheduler_module.Conflict({**conflict.details, "queued_patch": summary}) from None
                rebase = None
                if isolated:
                    after_blob = release.snapshot(tree, TASK_CONTEXT, context_digest)
                    onto = context_digest(after_blob)[0]
                    if stored or onto != current:
                        # The grant moved the tree to current source: move the patch with it when it
                        # still fits cleanly. One acquisition, one use of the stored patch.
                        item.pop("queued_patch", None)
                        if before is None:
                            before = file_digests(blob_files(before_blob, paths))
                        changed, reasons = queued_patch_fit(source, patch, paths, before,
                                                            file_digests(blob_files(after_blob, paths)))
                        if reasons:
                            self._save_work()
                            where = "; ".join(f"{p} ({r})" for p, r in sorted(reasons.items()))
                            raise ValueError("Queued task refreshed to current source; the patch no longer fits: " + where
                                             + ". The claims stay held: reread these files and apply a corrected patch "
                                             "with a new request_id and expected_inputs_sha256 " + onto
                                             + " (the task's other files are current already)")
                        rebase = {"rebased": True, "rebased_onto": onto, "base_changed_paths": changed,
                                  "base_commits": self._base_commits(changed, base_at - 60),
                                  "check_evidence": "stale: earlier check results ran on a different base; "
                                                    "check again or rely on the release build, which re-runs every test"}
                    elif from_release:
                        raise ValueError("replacement patch does not apply to the task tree")
                    elif queued:
                        item.pop("queued_patch", None)
                receipt = {"task_id": task_id, "request_id": request_id, "request_sha256": digest,
                           "patch_sha256": hashlib.sha256(patch.encode()).hexdigest(),
                           "status": "dispatching", "paths": paths, **(rebase or {})}
                if rebase:
                    item["rebased"] = {"request_id": request_id, **rebase}
                item["applies"][request_id] = receipt
                self._save_work()
                try:
                    source_git(source, ["apply", "--unidiff-zero", "--whitespace=error", "-"], patch.encode())
                except Exception:
                    receipt.update(status="uncertain", reason="source apply outcome requires review")
                else:
                    receipt.update(status="success", reason="checked patch applied")
                    self.scheduler.edited(item,trusted,workspace,request_id)
                self._save_work()
                return dict(receipt)
            if name == "v3_build_work":
                extra = set(args) - {"action", "task_id", "summary", "expected_inputs_sha256", "mode", "sync_decision", "expected_sync_digest", "offset", "compiler_memory_cap", "package_memory_cap", "expected_paths", "expected_operation", "paths", "if_checked", "intent", "criterion", "evidence", "checks", "requests", "part"}
                if args.get("action") in ("abandon", "suspend", "take_over"):
                    extra -= {"task_key", "reason"}
                if extra:
                    raise ValueError("unsupported work argument: " + ", ".join(sorted(map(str, extra))))
                action = args.get("action")
                if action == "status":
                    if set(args) not in ({"action"}, {"action", "task_id"}):
                        raise ValueError("status accepts only an optional task_id")
                    selected = args.get("task_id")
                    if selected is not None:
                        _, chosen = self._task_lookup(selected, trusted, workspace)
                        rows = [chosen] if chosen is not None and self._owned(chosen, trusted, workspace) else []
                        # #308: another session's task is readable by label or id, as a bounded read-only row.
                        others = ([] if rows else [chosen] if chosen is not None else
                                  [i for i in self.work.values() if i.get("task_id") == selected])[:5]
                    else:
                        rows = [i for i in self.work.values() if self._owned(i, trusted, workspace)]
                    def status_row(i):
                        """One task's truth: ownership state, claims, attempts and whether it promoted."""
                        try:
                            ownership = self.scheduler.store.get(i["key"])
                        except ValueError:
                            ownership = {}
                        latest = self.jobs.get(i.get("job_id")) if i.get("job_id") else None
                        promoted = self._job_promoted(latest)
                        sync = i.get("synchronization")
                        if isinstance(sync, dict):
                            sync = dict(sync)
                            if (not promoted and latest is not None
                                    and latest.get("status") in {"failed", "cancelled", "stale"}
                                    and not latest.get("effects_started")):
                                # A conflict report keeps its own status; anything else that
                                # promoted nothing is never shown as synchronized.
                                if sync.get("status") != "conflict":
                                    sync.update(status="unpromoted",
                                                guidance="This attempt did not promote; reopen or abandon the task before another release.")
                                sync.update(promoted=False, job_id=latest["job_id"], job_status=latest.get("status"))
                            else:
                                sync.setdefault("promoted", promoted)
                        value = dict(id=i["key"], task_id=i["task_id"], status=i["status"], state=ownership.get("state"),
                                     summary=i["summary"], inputs_sha256=i.get("inputs_sha256"),
                                     job_id=i.get("job_id"), last_check_job_id=i.get("last_check_job_id"),
                                     mode=i.get("mode", "shared"), workspace_path=i.get("workspace_path"),
                                     # host_admin broker_install names the task tree by this hash.
                                     tree_hash=i["key"] if i.get("mode") == "isolated" else None,
                                     promoted=promoted, release_attempts=self._release_attempts(i),
                                     synchronization=sync,
                                     workspace_inputs_sha256=(self._tree_inputs_digest(self.work_dir / "trees" / i["key"])
                                         if i.get("mode") == "isolated" and i["status"] == "open" else None))
                        if selected is not None:
                            releasable = bool((i["status"] == "open" or self.scheduler.failed_release(i))
                                              and self.scheduler.settled(i))
                            value.update(revision=ownership.get("revision"), epoch=ownership.get("epoch"),
                                         scopes=ownership.get("scopes", []),
                                         claims=[{"scope": scope, "releasable": releasable}
                                                 for scope in ownership.get("scopes", [])])
                        if latest is not None:
                            value["progress_note"] = progress_note(latest)
                            if latest.get("failure_line"): value["failure_line"] = latest["failure_line"]
                            if latest.get("failing_tests"): value["failing_tests"] = latest["failing_tests"]
                            if latest.get("status") == "queued":
                                value["queue"] = self._queue_block(latest)
                        value["deployed"] = promoted
                        commit = i.get("release_commit") or release_commit(latest)
                        if commit: value["release_commit"] = commit
                        if i.get("owner_history"): value["owner_history"] = i["owner_history"]
                        if self.scheduler.failed_release(i):
                            value["next_step"] = failed_release_reopen(self.scheduler.store, i)
                        return value
                    def brief_status(value):
                        keys = ("task_id", "status", "state", "summary", "inputs_sha256", "job_id",
                                "last_check_job_id", "mode", "workspace_path", "promoted", "deployed",
                                "progress_note", "failure_line", "failing_tests", "next_step", "workspace_inputs_sha256",
                                "release_commit")
                        row = {key: value[key] for key in keys if key in value}
                        if row.get("summary"): row["summary"] = str(row["summary"])[:120]
                        if value.get("synchronization") is not None:
                            sync = value["synchronization"]
                            row["synchronization"] = ({key: sync.get(key) for key in ("status", "digest", "guidance", "total", "affected", "promotion_conflicts") if key in sync}
                                                      if isinstance(sync, dict) else sync)
                        if value.get("queue"): row["queue"] = value["queue"]
                        return row
                    # Digest only the rows returned; a tree digest walks the whole task tree.
                    if selected is not None:
                        own = [status_row(i) for i in (rows or [])]
                        for value in own:
                            if len(canonical(value)) > 3500:
                                value["release_attempts"] = [
                                    ({key: attempt.get(key) for key in ("job_id", "status", "phase", "promoted", "effects_started", "reason") if key in attempt}
                                     | ({"reason": str(attempt.get("reason", ""))[:240]} if attempt.get("reason") else {}))
                                    for attempt in (value.get("release_attempts") or [])[-3:]]
                                if isinstance(value.get("synchronization"), dict):
                                    sync = dict(value["synchronization"])
                                    if isinstance(sync.get("files"), list):
                                        sync["files_total"] = len(sync["files"])
                                        sync["files"] = sync["files"][:3]
                                    value["synchronization"] = sync
                    else:
                        own = [brief_status(status_row(i)) for i in rows[-10:]]
                    other = [self._other_task_row(i) for i in others] if selected is not None else []
                    return {"open_count": len(self._open_work()), "own": own, **({"other": other} if other else {}),
                            "total_own": len(rows), "truncated": selected is None and len(rows) > len(own),
                            "busy": self.active is not None or self.active_ui is not None}
                if action not in ("begin", "finish", "abandon", "suspend", "preflight", "decide", "release_claims", "take_over", "evidence"):
                    raise ValueError("unsupported work action")
                if action == "release_claims":
                    return self.unified_build(request, args)
                if action == "evidence":
                    task_id = args.get("task_id")
                    key, item = self._task_lookup(task_id, trusted, workspace)
                    if not item:
                        raise ValueError("task_id not registered in this session")
                    audit_id = item.get("audit_id")
                    if not audit_id:
                        raise ValueError("this task has no build audit")
                    result = self.audit.submit_evidence(audit_id, args.get("criterion"), args.get("evidence"), args.get("checks"))
                    self._audit_advance(audit_id)
                    return {"task_id": task_id, "evidence": result, "audit": self.audit.snapshot(audit_id)}
                task_id = args.get("task_id")
                if not isinstance(task_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", task_id):
                    raise ValueError("bounded stable task_id required")
                if action == "begin":
                    key = hashlib.sha256(canonical([trusted["user_id"], workspace, task_id])).hexdigest()
                    item = self.work.get(key)
                else:
                    key, item = self._task_lookup(task_id, trusted, workspace)
                    if item is not None:
                        if not self._owned(item, trusted, workspace) and not (
                                action in ("abandon", "suspend", "take_over") and self.administrator(trusted)):
                            raise PermissionError("task is outside this caller namespace")
                        task_id = item["task_id"]
                if action in ("preflight", "decide"):
                    allowed = {"action", "task_id", "offset"} if action == "preflight" else {"action", "task_id", "sync_decision", "expected_sync_digest"}
                    unsupported = sorted(set(args) - allowed)
                    if unsupported:
                        raise ValueError(f"{action} selects the task by broker_id or task_id and accepts only {', '.join(sorted(allowed))}; remove {', '.join(unsupported)}")
                    if not item or item.get("mode") != "isolated":
                        raise ValueError(f"Owned isolated task required: {task_id} is not an open isolated task selected by broker_id or task_id; begin it with mode isolated")
                    folder = self.work_dir / "trees" / key
                    job = self.jobs.get(item.get("job_id"))
                    if job:
                        base = (self.state / job["job_id"] / "base.tar").read_bytes()
                        task = (self.state / job["job_id"] / "task.tar").read_bytes()
                    elif item["status"] == "open":
                        base = (folder / "baseline.tar").read_bytes()
                        task = release.snapshot(folder, TASK_CONTEXT, context_digest)
                    else:
                        raise ValueError("Task cannot be checked or decided")
                    if job and job.get("batch_parent"):
                        parent = self.jobs[job["batch_parent"]]
                        parent_task = next((i["task_id"] for i in self.work.values() if i.get("job_id") == parent["job_id"]), None)
                        return {"status": "needs_decision", "decision_task_id": parent_task,
                                "synchronization": parent.get("synchronization")}
                    if job and job["status"] == "needs_decision" and (self.state / job["job_id"] / "admitted_base.tar").is_file():
                        base = (self.state / job["job_id"] / "admitted_base.tar").read_bytes()
                        task = (self.state / job["job_id"] / "candidate.tar").read_bytes()
                    live = self._current_release_blob()
                    # The task's own changes, needed by the conflict report before any merge succeeds.
                    _, changed = release.candidate(base, task, base, context_digest, allow_empty=True)
                    edited_changed = changed
                    try:
                        candidate, changed = release.candidate(base, task, live, context_digest, allow_empty=True)
                    except release.SourceConflict as conflict:
                        # A two-sided conflict cannot be merged, so report it as the decision
                        # object with the actions that unblock the task; create nothing.
                        report = self._task_conflict_report(live, base, task, conflict.conflicts, changed, task_open=job is None)
                        return {"task_id": task_id, "status": "conflict", "synchronization": report,
                                "release_plan": None, "release_attempts": self._release_attempts(item)}
                    candidate, changed = self._docs_index_candidate(candidate, changed)
                    offset = args.get("offset", 0)
                    if type(offset) is not int or offset < 0:
                        raise ValueError("Nonnegative offset required")
                    report = self._sync_report(live, candidate, changed, offset,
                                               self._task_base(job) if job else base)
                    if action == "preflight":
                        if job:
                            plan = {"operation": job["operation"], "changed_paths": sorted(job.get("changed_paths", []))}
                        else:
                            own_blob, own_changed = release.candidate(base, task, base, context_digest, allow_empty=True)
                            _, own_changed = self._docs_index_candidate(own_blob, own_changed)
                            plan = self._release_plan(own_changed, edited_changed, candidate, base, trusted)
                        mine = {p.removeprefix("v3/") for p in plan["changed_paths"]}
                        # Waiting tasks whose queued patch touches files this release changes: their
                        # patch is moved onto this release at their turn, or refused if it no longer fits.
                        waiting = [{"task_id": i["task_id"], "session": self.scheduler.session(i["key"]),
                                    "paths": sorted(mine & set(i["queued_patch"]["paths"]))}
                                   for i in self.work.values() if i is not item and i.get("status") == "open"
                                   and i.get("queued_patch") and mine & set(i["queued_patch"]["paths"])]
                        try:
                            authorship = self.authorship_report(mine)
                        except (OSError, subprocess.SubprocessError) as error:
                            authorship = {"mode": CONFIG["scheduler"].get("authorship_gate", "report"),
                                          "error": scrub(str(error), self.runner.secrets)[:200]}
                        refusal = plan.get("refusal")
                        if refusal is None and authorship.get("mode") == "enforce" and (authorship.get("count") or authorship.get("error")):
                            refusal = ("Checkout paths changed with no authorship entry: " + ", ".join(authorship.get("unjournaled", [])[:10])
                                       + "; record operator edits with buildctl authorship-adopt PATH --reason TEXT")
                        # rebuild_checkout quotes the checkout's own drift (live against live), not this task's.
                        own_drift = self._sync_report(live, live, (), base=None)
                        checkout_drift = ({"checkout_drift": {"digest": own_drift["digest"], "total": own_drift["total"],
                                                              "paths": [row["path"] for row in own_drift["files"]]}}
                                          if own_drift["total"] else {})
                        # A task whose base predates a promoted release may miss files it reads; report it, never rewrite it.
                        base_behind = None
                        try:
                            began = folder / "baseline.tar"
                            base_behind = self._base_behind_report(live, base, task, plan["changed_paths"],
                                                                   began.stat().st_mtime if began.is_file() else None)
                        except (ValueError, OSError):
                            base_behind = None
                        # Broker installs: report up front which installed files this tree would revert (and whose they are).
                        install_conflict = None
                        if plan.get("broker_install_required") and CONFIG.get("install_root"):
                            try:
                                import importlib.util
                                spec = importlib.util.spec_from_file_location("lifecycle_conflict", _broker_module_file("lifecycle.py"))
                                lifecycle = importlib.util.module_from_spec(spec); spec.loader.exec_module(lifecycle)
                                install_conflict = lifecycle.install_conflict(self.state / "coordination/trees" / key, Path(CONFIG["service_dir"]),
                                                                              CONFIG["checkout_root"], CONFIG["install_root"], self.state)
                                # Another open task's uncommitted install is the running broker: this install stacks on it
                                # (its bytes are merged in; "stale" rows are the files merged, a same-lines change refuses).
                                holder = lifecycle.foreign_install(self.state / "coordination/trees" / key, lifecycle.read_lineage(CONFIG["install_root"]),
                                                                   lifecycle.task_states(self.state), lifecycle.task_sessions(self.state),
                                                                   running=Path(CONFIG["service_dir"]).name)
                                if holder:
                                    install_conflict["stacks_on"] = holder
                            except Exception as error:
                                install_conflict = {"error": scrub(str(error), self.runner.secrets)[:200]}
                        return {"task_id": task_id, "tree_hash": key, "synchronization": report, "authorship": authorship, **checkout_drift,
                                **({"base_behind": base_behind} if base_behind else {}),
                                **({"install_conflict": install_conflict} if install_conflict and any(install_conflict.values()) else {}),
                                "release_plan": {"inputs_sha256": context_digest(task)[0], "operation": plan["operation"], "changed_paths": plan["changed_paths"],
                                    "refusal": refusal, "broker_install_required": plan.get("broker_install_required", False)},
                                **({"rebased": item["rebased"]} if item.get("rebased") else {}),
                                **({"waiting_overlaps": waiting[:20]} if waiting else {})}
                    if not job or job["status"] != "needs_decision":
                        raise ValueError("Only a paused pre-effect job can be decided; a finish that answered needs_decision is answered by finish again with sync_decision and expected_sync_digest")
                    if args.get("expected_sync_digest") != report["digest"]:
                        return {"task_id": task_id, "status": "needs_decision", "reason": "Synchronization decision is stale", "synchronization": report}
                    decision = args.get("sync_decision")
                    if decision == "synchronize":
                        # Copy deployed files the checkout lacks; ask again only if files this release changes still differ.
                        left = self._synchronize_checkout(live, candidate, changed, self._task_base(job))
                        report = self._sync_report(live, candidate, changed, base=self._task_base(job))
                        if report["affected"]:
                            return self._sync_left_reply(task_id, report, left)
                        decision = "proceed"
                    if decision == "cancel":
                        job.update(status="cancelled", phase="finished", reason="Cancelled before deployment", finished_at=time.time())
                    elif decision == "proceed":
                        deadline, fingerprint = self._incoming_lease(trusted)
                        if job.get("revoked") or job.get("access_fingerprint") != fingerprint:
                            raise PermissionError("Deployment authorization changed")
                        # The proceed path needs the same four-hour host lease as a normal finish;
                        # an app caller's short incoming lease otherwise expires mid-release.
                        job.update(status="queued", phase="waiting", sync_ack_digest=report["digest"],
                                   lease_until=max(deadline, time.time() + 4 * 3600),
                                   synchronization=report, sync_resume=True)
                    else:
                        raise ValueError("Choose synchronize, proceed or cancel")
                    self._save(job)
                    if decision == "cancel":
                        self._mirror_batch(job)
                    self._start_next()
                    return {"task_id": task_id, "job_id": job["job_id"], "status": job["status"], "synchronization": report}
                if action == "begin":
                    if set(args) not in (
                            {"action", "task_id", "summary"},
                            {"action", "task_id", "summary", "mode"},
                            {"action", "task_id", "summary", "paths"},
                            {"action", "task_id", "summary", "mode", "paths"}):
                        raise ValueError("begin requires task_id and summary")
                    intended = args.get("paths")
                    if intended is not None and (not isinstance(intended, list) or not 1 <= len(intended) <= 128
                                                 or any(not isinstance(p, str) or not p or len(p) > 240 for p in intended)):
                        raise ValueError("begin paths takes 1 to 128 source paths")
                    mode = args.get("mode", "shared")
                    if mode not in ("shared", "isolated"):
                        raise ValueError("unsupported source work mode")
                    if self.scheduler.mode=="enforce"and mode!="isolated":raise ValueError("Enforced ownership requires isolated source tasks")
                    if any(work.get("mode", "shared") != mode for work in self._open_work()):
                        raise ValueError("shared and isolated work modes cannot overlap")
                    if mode == "shared" and any(job.get("isolated") and job["status"] in ("queued", "running") for job in self.jobs.values()):
                        raise ValueError("isolated release queue active")
                    summary = args["summary"]
                    if not isinstance(summary, str) or not 1 <= len(summary) <= 200 or any(ord(c) < 32 for c in summary):
                        raise ValueError("bounded summary required")
                    if item:
                        if item["summary"] != summary or item.get("mode", "shared") != mode:
                            raise ValueError("task_id reused with changed summary or mode")
                        # A repeated begin also carries the current digest the next write expects.
                        digest = (context_digest(release.snapshot(Path(item["workspace_path"]).parent, TASK_CONTEXT, context_digest))[0]
                                  if item.get("workspace_path") and item["status"] == "open" else None)
                        holders = (self.scheduler.path_awareness(intended, trusted, workspace, exclude_key=item["key"])
                                   if intended else {})
                        return {"task_id": task_id, "status": item["status"],
                                "open_count": len(self._open_work()),
                                "workspace_path": item.get("workspace_path"),
                                "workspace_inputs_sha256": digest,
                                **({"holders": holders} if holders and (holders["held_by"] or holders["queued"]) else {})}
                    if mode == "shared" and (self.active is not None or self.active_ui is not None):
                        raise ValueError("build or deployment active; wait before beginning new work")
                    if len(self.work) >= 1000:
                        raise ValueError("coordination registry full; administrator maintenance required")
                    item = {"task_id": task_id, "user_id": trusted["user_id"],
                            "workspace": workspace, "summary": summary, "status": "open",
                            "created_at": time.time(), "mode": mode, "key": key, "applies": {},
                            "provenance":{"origin":"operator"if trusted.get("local_caller")else"webagent",
                                "session_id":None if trusted.get("local_caller")else workspace,
                                "session_name":session_name(trusted)}}
                    record_owner(item, "begin", trusted, item["provenance"]["session_id"])
                    if mode == "isolated":
                        blob = self._current_release_blob()
                        released = release.entries(blob, context_digest)
                        files = self._with_checkout_live(dict(released))
                        # Only authenticated admin and the fixed local operator receive
                        # private troubleshooting snapshots, never another task owner.
                        if trusted.get("administrator") is True or (
                                trusted.get("local_caller") is True and
                                trusted["user_id"] in scheduler_module.LOCAL_OPERATORS and workspace == LOCAL_WORKSPACE):
                            inspection = release.entries(self.runner.snapshot(inspection=True), context_digest)
                            files.update({name: value for name, value in inspection.items()
                                          if release.inspection_path(name)})
                        if files != released:
                            blob = release.archive(files, context_digest)
                        folder = self.work_dir / "trees" / key
                        release.extract(folder, blob, context_digest)
                        # Persist the baseline before acknowledging/registering the task.
                        with (folder / "baseline.tar").open("xb") as stream:
                            stream.write(blob); stream.flush(); os.fsync(stream.fileno())
                        directory = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
                        try:
                            os.fsync(directory)
                        finally:
                            os.close(directory)
                        item["workspace_path"] = str(folder / "v3")
                        item["base_inputs_sha256"] = context_digest(blob)[0]
                    if not item.get("audit_id") and self._audit_applies(item):
                        created = self.audit.create_audit(
                            task_id, workspace, None, tuple(args.get("paths") or ()),
                            str(item.get("summary") or "")[:500],
                        )
                        item["audit_id"] = created["id"]
                    self.work[key] = item
                    self._save_work()
                    self.scheduler.ensure(item,trusted,workspace)
                    holders = (self.scheduler.path_awareness(intended, trusted, workspace, exclude_key=key)
                               if intended else {})
                    audit_view = None
                    if item.get("audit_id"):
                        snap = self.audit.snapshot(item["audit_id"])
                        audit_view = {"id": snap["id"], "state": snap["state"], "tier": snap["tier"]}
                    return {"task_id": task_id, "status": "open", "open_count": len(self._open_work()),
                            "workspace_path": item.get("workspace_path"),
                            "workspace_inputs_sha256": item.get("base_inputs_sha256"),
                            **({"audit": audit_view} if audit_view else {}),
                            **({"holders": holders} if holders and (holders["held_by"] or holders["queued"]) else {})}
                reason = None
                if action in ("abandon", "suspend", "take_over") and ("task_key" in args or "reason" in args or (action == "take_over" and self.administrator(trusted))):
                    # Administrators act on any task by task_id + reason; task_key is an optional exact disambiguator.
                    if not self.administrator(trusted):
                        raise PermissionError("Administrator " + action + " required")
                    reason = args.get("reason")
                    if action == "take_over" and reason is None:
                        reason = "Administrator takeover"
                    # take_over may omit reason (it defaults above); abandon and suspend must give one.
                    allowed = {"action", "task_id", "reason"} | ({"task_key"} if "task_key" in args else set()) | ({"request_id"} if "request_id" in args else set())
                    if action == "take_over" and "reason" not in args:
                        allowed.discard("reason")
                    if (set(args) != allowed or not isinstance(reason, str)
                            or not 1 <= len(reason) <= 500):
                        raise ValueError("administrator " + action + " takes task_id and reason (optional exact task_key)")
                    if "task_key" in args:
                        if not isinstance(args["task_key"], str) or not re.fullmatch(r"[a-f0-9]{64}", args["task_key"]):
                            raise ValueError("administrator " + action + " takes task_id and reason (optional exact task_key)")
                        item = self.work.get(args["task_key"])
                        if not item or item["task_id"] != task_id:
                            raise ValueError("task_key does not name that task")
                    else:
                        key, item = self._task_lookup(task_id, trusted, workspace)
                        if item is None and isinstance(task_id, str):
                            matches = [i for i in self.work.values() if i.get("task_id") == task_id]
                            if len(matches) == 1:
                                item = matches[0]
                                key = item["key"]
                            elif len(matches) > 1:
                                raise ValueError("Ambiguous task label; use the exact 64-hex task id: " + ", ".join(m["key"][:12] for m in matches[:5]))
                        if item is None:
                            raise ValueError("task_id not registered")
                elif action in ("abandon", "suspend") and set(args) - {"request_id"} != {"action", "task_id"}:
                    raise ValueError(action + " takes only task_id, or task_id and reason as an administrator")
                elif action == "take_over" and set(args) - {"request_id"} != {"action", "task_id"}:
                    raise ValueError("take_over takes task_id (and optional reason as administrator)")
                if action == "take_over":
                    if not item or item.get("status") != "open" or item.get("mode") != "isolated":
                        raise ValueError("only an open isolated task may be taken over")
                    settled = self.scheduler.settled(item)
                    live = [j for j in self.scheduler.task_jobs(item) if j.get("status") not in {"failed","cancelled","stale","completed"} and not scheduler_module.unstarted_interruption(j)]
                    effects = [j for j in self.scheduler.task_jobs(item) if scheduler_module.live_effect(j)]
                    if not settled:
                        return {"task_id": task_id, "status": "blocked", "blocker_kind": "uncertain_effects" if effects else "active_jobs",
                                "settled": False,
                                "active_jobs": [{"job_id": j.get("job_id"), "status": j.get("status"), "phase": j.get("phase"), "effects_started": bool(j.get("effects_started"))} for j in (effects or live)[:10]],
                                "available_actions": ["cancel" if live and not effects else "reconcile" if effects else "wait"],
                                "message": "Task cannot be taken over until active work is settled. Cancel running/queued jobs, or reconcile uncertain live effects, then retry."}
                    try:
                        before = self.scheduler.store.get(item["key"])
                    except ValueError as error:
                        raise ValueError("Task has no ownership record to take over") from error
                    owner = self.scheduler.owner(trusted, workspace)
                    admin = self.administrator(trusted)
                    same_owner = before["owner"] == owner
                    same_principal = item.get("user_id") == trusted.get("user_id")
                    if not (same_owner or same_principal or admin):
                        raise PermissionError("Same owner or administrator authorization required")
                    if before["state"] in {"complete", "abandoned", "takeover_pending"}:
                        raise ValueError("Task is " + before["state"] + ", not reclaimable")
                    # Takeover needs no stall wait; a heartbeat inside the last two minutes means another
                    # session may still be working on it, so the reply warns that its next step will fail.
                    idle = int(self.scheduler.store.clock() - before["heartbeat"])
                    warning = None if before["state"] == "orphaned" or idle >= 120 or same_owner else (
                        "Task was active " + str(idle) + "s ago in session \"" + str(self.scheduler.session(before["id"])) +
                        "\"; that session's next step on it will fail. Tell the user you interrupted live work.")
                    reason = reason or ("Owner recovered orphaned task" if same_owner or same_principal else "Administrator takeover")
                    if same_owner and before["state"] == "orphaned":
                        # Same owner/session: renew ownership with a fresh heartbeat.
                        request_id = args.get("request_id") or ("take-over-" + hashlib.sha256(canonical([item["key"], owner, before["revision"], before["epoch"], reason])).hexdigest()[:16])
                        try:
                            ownership = self.scheduler.store.heartbeat(before["id"], owner, before["revision"], before["epoch"], request_id)
                        except ValueError:
                            # Epoch/revision drift: reclaim preserves claims and fences old epoch.
                            ownership = self.scheduler.store.reclaim(before["id"], owner, request_id, reason=reason, administrator=bool(admin))
                    else:
                        request_id = args.get("request_id") or ("take-over-" + hashlib.sha256(canonical([item["key"], owner, before.get("revision"), before.get("epoch"), reason, time.time()])).hexdigest()[:16])
                        ownership = self.scheduler.store.reclaim(before["id"], owner, request_id, reason=reason, administrator=bool(admin or not same_owner))
                    item["ownership_epoch"] = ownership["epoch"]
                    item.pop("suspended_by", None)
                    # The taking chat now works on the task: record it on the task, so that chat's lookups by label
                    # find it and the creating chat is refused. The key, draft folder and ownership record stay.
                    operator = bool(trusted.get("local_caller"))
                    record_owner(item, "takeover", trusted, None if operator else workspace, reason=reason)
                    item["user_id"] = trusted["user_id"]
                    item["workspace"] = workspace
                    item["provenance"] = {"origin": "operator" if operator else "webagent",
                                          "session_id": None if operator else workspace, "session_name": session_name(trusted)}
                    if isinstance(self.work, WorkTable):
                        self.work.alias(item)
                    self._save_work()
                    rebase = self.rebase_draft(item) if item.get("workspace_path") else None
                    # Reconcile task base against current source; report conflicts but keep the draft/claims.
                    sync = None
                    folder = self.work_dir / "trees" / item["key"]
                    if folder.is_dir() and (folder / "baseline.tar").is_file():
                        try:
                            base_blob = (folder / "baseline.tar").read_bytes()
                            task_blob = release.snapshot(folder, TASK_CONTEXT, context_digest)
                            live = self._current_release_blob()
                            try:
                                _, changed = release.candidate(base_blob, task_blob, live, context_digest, allow_empty=True)
                                sync = dict(release.checkout_drift(live, self.runner.snapshot(), task_blob, changed, context_digest, 0, base_blob))
                                sync["status"] = "conflict" if sync.get("total") else "clean"
                            except release.SourceConflict as conflict:
                                changed = []
                                try:
                                    _, changed = release.candidate(base_blob, task_blob, base_blob, context_digest, allow_empty=True)
                                except Exception:
                                    changed = []
                                sync = self._task_conflict_report(live, base_blob, task_blob, conflict.conflicts, changed)
                        except Exception as error:
                            sync = {"status": "unknown", "message": str(error)[:300]}
                    result = {"task_id": item["task_id"], "status": "open", "taken_over": True,
                              "previous_owner": before.get("owner"), "previous_state": before.get("state"),
                              "owner": ownership.get("owner"), "state": ownership.get("state"),
                              "revision": ownership.get("revision"), "epoch": ownership.get("epoch"),
                              "generation": ownership.get("generation"),
                              "scopes": ownership.get("scopes", []), "requested": ownership.get("requested", []),
                              "workspace_path": item.get("workspace_path"), "draft_preserved": True,
                              "base_reconciliation": sync, "rebase": rebase}
                    if warning:
                        result["warning"] = warning
                    if sync and sync.get("status") == "conflict":
                        result["available_actions"] = ["reapply_conflicts_then_finish", "abandon"]
                        result["message"] = "Ownership taken over and draft preserved, but the task base conflicts with current source. Re-apply the conflicted changes onto current source before check/finish, or abandon."
                    else:
                        result["message"] = "Ownership taken over. Draft, claims and workspace preserved; heartbeat renewed."
                    if rebase and rebase.get("status") == "conflict":
                        result["message"] += " " + rebase["message"]
                    return result
                if action == "suspend":
                    # Free the claims and queued requests but keep the task open with its edits;
                    # its next edit or apply requests them again.
                    if not item or item["status"] != "open" or item.get("mode") != "isolated":
                        raise ValueError("only an open isolated task may be suspended")
                    if not self.scheduler.settled(item):
                        raise ValueError("the task has a queued or running job; cancel it before suspending")
                    before = self.scheduler.store.get(item["key"])
                    after = self.scheduler.store.retire(item["key"], "Task suspended by its owner" if reason is None
                                                        else "Task suspended by administrator: " + reason)
                    # The owner keeps the task: carry the advanced epoch so its next edit reacquires.
                    item["ownership_epoch"] = after["epoch"]
                    if reason is not None:
                        item["suspended_by"] = {"administrator": trusted["user_id"], "reason": reason}
                    self._save_work()
                    self.scheduler.notify_waiters(item["task_id"],before["scopes"],
                        "Task suspended by its owner" if reason is None else "Task suspended by administrator: "+reason)
                    return {"task_id": task_id, "status": "open", "suspended": True,
                            "released_scopes": len(before["scopes"]), "cleared_requests": len(before["requested"])}
                if action == "abandon":
                    # A completed release whose commit-and-release closeout failed keeps its claims; abandon retries that
                    # closeout (commit, then free the claims) instead of dropping the released task.
                    if item and self.scheduler.closeout_failed(item):
                        job = self.jobs[item["job_id"]]
                        self._rebuild_closeout(job)
                        closeout = job["rebuild_closeout"]
                        # An administrator's recorded reason drops the claims of a closeout that cannot
                        # succeed (e.g. pruned release files); the owner's abandon only retries it.
                        if closeout.get("status") == "complete" or reason is None:
                            return {"task_id": task_id, "status": item["status"], "closeout": closeout,
                                    "message": "Release closeout retried: " + ("committed and claims released." if closeout.get("status") == "complete"
                                                else "still " + str(closeout.get("status")) + ": " + str(closeout.get("reason", "")))}
                        item["closeout_waived"] = {"administrator": trusted["user_id"], "reason": reason, "closeout": closeout}
                    elif not item or not (item["status"] == "open" or self.scheduler.failed_release(item)
                                        or self.scheduler.adopted_release(item)):
                        raise ValueError("only an open task, a closed task whose release failed without effects, a closed task"
                                         " whose uncertain release was adopted (reconcile adopt), or a completed release whose"
                                         " closeout failed (abandon retries the closeout) may be abandoned")
                    settled = self.scheduler.settled(item)
                    live = [j for j in self.scheduler.task_jobs(item) if j.get("status") not in {"failed","cancelled","stale","completed"} and not scheduler_module.unstarted_interruption(j)]
                    effects = [j for j in self.scheduler.task_jobs(item) if scheduler_module.live_effect(j)]
                    if not settled:
                        return {"task_id": task_id, "status": "blocked", "blocker_kind": "uncertain_effects" if effects else "active_jobs",
                                "ownership_state": (self.scheduler.store.get(item["key"]).get("state") if item.get("key") else None),
                                "settled": False,
                                "active_jobs": [{"job_id": j.get("job_id"), "status": j.get("status"), "phase": j.get("phase"), "effects_started": bool(j.get("effects_started"))} for j in (effects or live)[:10]],
                                "available_actions": ["cancel" if live and not effects else "reconcile" if effects else "wait"],
                                "message": "Task cannot be abandoned until active work is settled. Cancel running/queued jobs, or reconcile uncertain live effects, then abandon."}
                    record_owner(item, "abandon", trusted, workspace, reason=reason)
                    if reason is not None:
                        item["abandoned_by"] = {"administrator": trusted["user_id"], "reason": reason}
                    self.mark_abandoned(item)
                    released = {"scopes": [], "requested": []}
                    previous_state = None
                    if item.get("mode") == "isolated" and self.scheduler.mode == "enforce":
                        try: before = self.scheduler.store.get(item["key"])
                        except ValueError: before = None
                        if before is not None:
                            previous_state = before.get("state")
                            self.scheduler.store.retire(item["key"], "Task abandoned by its owner" if reason is None
                                                      else "Task abandoned by administrator: " + reason, abandon=True)
                            released = {"scopes": before["scopes"], "requested": before["requested"]}
                            self.scheduler.notify_waiters(item["task_id"],before["scopes"],
                                "Task abandoned by its owner" if reason is None else "Task abandoned by administrator: " + reason)
                    return {"task_id": task_id, "status": "abandoned", "open_count": len(self._open_work()),
                            "previous_state": previous_state,
                            "released_scopes": len(released["scopes"]), "cleared_requests": len(released["requested"]),
                            "released_scope_list": released["scopes"][:40],
                            "draft_preserved": bool(item.get("workspace_path"))}
                # summary is refused: the begin summary is the release note.
                # intent is the server-supplied user intent the audit freezes before admission.
                extra = set(args) - {"action", "task_id", "expected_inputs_sha256", "sync_decision", "expected_sync_digest", "compiler_memory_cap", "package_memory_cap", "expected_paths", "expected_operation", "if_checked", "intent", "requests", "part"}
                if extra:
                    raise ValueError("finish does not accept: " + ", ".join(sorted(map(str, extra)))
                                     + ". finish takes task_id and expected_inputs_sha256 (sync_decision and expected_sync_digest only after needs_decision);"
                                     " the begin summary is the release note")
                if "if_checked" in args and args["if_checked"] is not True:
                    raise ValueError("if_checked must be true when sent")
                # requests cites the u labels of the user messages this task delivers; part names its stage.
                cites = args.get("requests")
                if cites is not None and (not isinstance(cites, list) or not 1 <= len(cites) <= 16 or not all(
                        isinstance(label, str) and re.fullmatch(r"u[1-9][0-9]{0,5}", label) for label in cites)):
                    raise ValueError("requests must be 1-16 request labels like u7, the user messages this task delivers")
                if args.get("part") is not None and (not isinstance(args["part"], str) or len(args["part"]) > 200):
                    raise ValueError("part must be text of at most 200 characters naming this task's stage, e.g. 'R2 of 3: the expiry notice'")
                # A null or missing digest names only that field, so the caller fixes the right one.
                missing = [name for name in ("task_id", "expected_inputs_sha256") if args.get(name) in (None, "")]
                if missing:
                    raise ValueError("finish requires " + " and ".join(missing))
                expected = args["expected_inputs_sha256"]
                if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
                    raise ValueError("expected_inputs_sha256 must be 64 lowercase hex characters (the digest from review or the last write)")
                if not item:
                    raise ValueError("task_id not registered in this session")
                if item["status"] == "closed":
                    if item["inputs_sha256"] != expected:
                        raise ValueError("closed task digest cannot change")
                    job_id = (item.get("job_id") if item.get("mode") == "isolated"
                              else self._auto_schedule(item, trusted, workspace))
                    # Repeat finish is idempotent, but it must not read as a success when the
                    # latest release failed or is still running: report the job's own truth.
                    job = self.jobs.get(job_id, {})
                    if job.get("status") == "needs_decision":
                        return {"task_id": task_id, "status": "needs_decision", "job_id": job_id,
                                "synchronization": job.get("synchronization"), "promoted": False,
                                "next": "The release is paused before any effect. Use build_work action=decide "
                                        "with sync_decision and expected_sync_digest from this report; finish does not resume it."}
                    return {"task_id": task_id, "status": "closed", "job_id": job_id,
                            "job_status": job.get("status"), "promoted": self._job_promoted(job),
                            "open_count": len(self._open_work()),
                            **({"next_step": failed_release_reopen(self.scheduler.store, item)}
                               if self.scheduler.failed_release(item) else {})}
                if item.get("mode") == "isolated":
                    folder = self.work_dir / "trees" / key
                    task_blob = release.snapshot(folder, TASK_CONTEXT, context_digest)
                    current, _ = context_digest(task_blob)
                    if current != expected:
                        try:
                            paths = release.changed_paths((folder / "baseline.tar").read_bytes(), task_blob, context_digest)
                        except Exception:  # noqa: BLE001 - the refusal still stands without its path list
                            paths = ["(unavailable)"]
                        raise ValueError("stale work inputs: the draft now hashes to " + current[:12] + " (you sent "
                                         + expected[:12] + ") and changes " + (", ".join(paths[:20]) or "no files")
                                         + " against its base. Restore any path that is not yours, then review and"
                                         + " finish with the new digest.")
                    check_evidence = None
                    if args.get("if_checked"):
                        check_job = self.jobs.get(item.get("last_check_job_id") or "")
                        def refused(detail, next_step):
                            raise ValueError("finish --if-checked refused: " + detail + " Next: " + next_step)
                        if not check_job:
                            refused("this task has no check job.", "Run check=test or check=ui_test for these inputs, then finish --if-checked.")
                        if check_job.get("status") != "completed":
                            refused("the latest check job " + str(check_job.get("job_id"))[:8] + " is " + str(check_job.get("status")) + ".",
                                    "Wait for it or fix it, then run the check again for these inputs.")
                        if check_job.get("inputs_sha256") not in checked_digests(item, current, check_job.get("check_task")):
                            refused("the latest check ran on different inputs (" + str(check_job.get("inputs_sha256") or "none")[:12] + ").",
                                    "Run check again on these inputs, then finish --if-checked.")
                        if check_job.get("check_source") == "published" or check_job.get("probe"):
                            refused("a published-source probe check is never release evidence.", "Run check on the task draft.")
                        task_kind = check_job.get("check_task")
                        if task_kind == "test":
                            if (check_job.get("rust_tests") or {}).get("status") != "passed":
                                refused("the latest check=test did not pass.", "Fix the failing tests, rerun check=test, then finish --if-checked.")
                        elif task_kind == "check":
                            # The lighter merge route (README "Merged releases"): a passed default or live compile check
                            # on these exact inputs; a merged build still runs the whole suite.
                            if check_job.get("feature_profile") not in (None, "default", "live"):
                                refused("a core-profile compile check is not release evidence.", "Run check=check (default or live) or check=test on these inputs.")
                        elif task_kind == "ui_test":
                            ui = check_job.get("ui_test_result") or {}
                            if ui.get("partial") or ui.get("probe"):
                                refused("a partial or probe ui_test check is not release evidence.", "Run a full check=ui_test on these inputs.")
                            if ui.get("status") not in {"passed", "passed_with_waivers"}:
                                refused("the latest check=ui_test did not pass.", "Fix the UI failures, rerun check=ui_test, then finish --if-checked.")
                        else:
                            refused(str(task_kind or "this") + " check is not release evidence.", "Run check=test, a full check=ui_test or check=check, then finish --if-checked.")
                        check_evidence = {"job_id": check_job["job_id"], "check_task": task_kind,
                                          "route": "compile" if task_kind == "check" else "test",
                                          "status": "passed", "inputs_sha256": current, "checked_inputs_sha256": check_job.get("inputs_sha256"),
                                          "selection": check_job.get("ui_test_selection") if task_kind == "ui_test" else None}
                    base_blob = (folder / "baseline.tar").read_bytes()
                    _, changed = release.candidate(base_blob, task_blob, base_blob, context_digest, allow_empty=True)
                    # Refuse a mismatched or uninstalled-broker plan before any reservation or job exists.
                    live = self._current_release_blob()
                    try:early, early_changed = release.candidate(base_blob, task_blob, live, context_digest, allow_empty=True)
                    except release.SourceConflict as conflict:
                        # Do not seal a job that can only fail: report the conflict, keep the
                        # task open with its claims and draft, and name the unblocking actions.
                        report = self._task_conflict_report(live, base_blob, task_blob, conflict.conflicts, changed, task_open=True)
                        item["synchronization"] = report
                        self._save_work()
                        return {"task_id": task_id, "status": "conflict", "promoted": False,
                                "synchronization": report, "release_attempts": self._release_attempts(item)}
                    except ValueError:
                        early = release.archive({name: value for name, value in release.entries(task_blob, context_digest).items()
                                                 if not release.inspection_path(name)}, context_digest)
                        early_changed = changed
                    early, indexed_changed = self._docs_index_candidate(early, early_changed)
                    self._require_expected_plan(args, self._release_plan(indexed_changed, early_changed, early, base_blob, trusted))
                    self.scheduler.submit(item,trusted,workspace,changed,current)
                    live = self._current_release_blob()
                    try:
                        candidate, current_changed = release.candidate(base_blob, task_blob, live, context_digest, allow_empty=True)
                    except release.SourceConflict as conflict:
                        # Live source moved after the early check: report the conflict object
                        # and keep the task open rather than sealing a job that must fail.
                        report = self._task_conflict_report(live, base_blob, task_blob, conflict.conflicts, changed, task_open=True)
                        item["synchronization"] = report
                        self._save_work()
                        return {"task_id": task_id, "status": "conflict", "promoted": False,
                                "synchronization": report, "release_attempts": self._release_attempts(item)}
                    except ValueError:
                        candidate = release.archive({name: value for name, value in release.entries(task_blob, context_digest).items()
                                                     if not release.inspection_path(name)}, context_digest)
                        current_changed = changed
                    candidate, indexed_current = self._docs_index_candidate(candidate, current_changed)
                    report = self._sync_report(live, candidate, indexed_current, base=base_blob)
                    item["synchronization"] = report
                    self._save_work()
                    decision = args.get("sync_decision")
                    if decision is not None and decision not in ("synchronize", "proceed", "cancel"):
                        raise ValueError("Choose synchronize, proceed or cancel")
                    # Only drift in files this release changes needs a decision.
                    if report["affected"] or decision is not None:
                        if args.get("expected_sync_digest") != report["digest"]:
                            return {"task_id": task_id, "status": "needs_decision", "reason": "Fresh synchronization decision required", "synchronization": report,
                                    "next": "Send finish again with sync_decision (synchronize, proceed or cancel) and expected_sync_digest from this report; decide answers only a paused job."}
                        if decision == "cancel":
                            self.mark_abandoned(item)
                            return {"task_id": task_id, "status": "abandoned", "synchronization": report}
                        if decision is None:
                            return {"task_id": task_id, "status": "needs_decision", "synchronization": report, "next": "Send finish again with sync_decision (synchronize, proceed or cancel) and expected_sync_digest from this report; decide answers only a paused job."}
                        if decision == "synchronize":
                            left = self._synchronize_checkout(live, candidate, indexed_current, base_blob)
                            report = self._sync_report(live, candidate, indexed_current, base=base_blob)
                            item["synchronization"] = report
                            self._save_work()
                            if report["affected"]:
                                return self._sync_left_reply(task_id, report, left)
                            decision = "proceed"
                    package_cap=executor_module.package_cap(args.get("package_memory_cap"))
                    if package_cap is not None and (trusted.get("local_caller")is not True or not self.resources.enabled):raise PermissionError("Enforced package cap requires local operator")
                    cap=executor_module.compiler_cap(args.get("compiler_memory_cap"),CONFIG.get("scheduler",{}))
                    if cap is None and self.resources.enabled:cap=CONFIG.get("scheduler",{}).get("compiler_memory_default_bytes",12*1024**3)
                    if args.get("compiler_memory_cap")is not None and (trusted.get("local_caller")is not True or not self.resources.enabled):raise PermissionError("Enforced compiler cap requires local operator")
                    plan=self._release_plan(indexed_current,current_changed,candidate,base_blob,trusted)
                    if item.get("release_mode")=="stable":
                        # A stable release links ability crates into the binary: always a full build.
                        plan={**plan,"operation":"build_deploy","ui_only":False,"plugin_only":False,"index_only":False,"host_only":False}
                    # Recheck after reservation so a racing publication cannot change the stated plan.
                    self._require_expected_plan(args,plan)
                    ui_only,plugin_only,index_only,host_only=plan["ui_only"],plan["plugin_only"],plan["index_only"],plan["host_only"]
                    lease_until, fingerprint = self._incoming_lease(trusted)
                    # A local operator task carries no audit, even one opened before audits skipped it.
                    audit_id = item.get("audit_id") if self._audit_applies(item) else None
                    config = self._audit_config() if self._audit_applies(item) else None
                    if not audit_id and config:
                        created = self.audit.create_audit(task_id, workspace, None, tuple(current_changed), str(item.get("summary") or "")[:500])
                        audit_id = created["id"]
                        item["audit_id"] = audit_id
                        self._save_work()
                    if audit_id and config:
                        snap = self.audit.snapshot(audit_id)
                        if snap["state"] == "intent_draft":
                            self.audit.recompute_tier(audit_id, current_changed)
                            intent = args.get("intent") if isinstance(args.get("intent"), dict) else {}
                            raw = [m for m in (intent.get("raw_messages") or [])
                                   if isinstance(m, dict) and isinstance(m.get("text"), str) and m.get("text").strip()]
                            # The task's criteria are the requests the finish cites, else those its task list
                            # cites, else only the newest; other recent requests go to the auditor as context.
                            task_list = intent.get("task_list") if isinstance(intent.get("task_list"), dict) else {}
                            try:
                                cited, labels, others, source = audit_sibling().select_requests(
                                    raw, args.get("requests") or [], task_list, self._last_released_task(item))
                            except audit_sibling().AuditError as error:
                                raise ValueError(str(error))
                            if not cited:
                                raise ValueError(audit_sibling().NO_CRITERIA)
                            self.audit.snapshot_intent(audit_id, cited, task_list, labels, args.get("part") or "",
                                                       others, source)
                            record = self.audit.intent_record(audit_id)
                            criteria = audit_sibling().intent_criteria(record.get("raw_messages") or [], record.get("part"))
                            self.audit.freeze_intent(audit_id, criteria, "broker", "Frozen from server-side raw user messages and task list before build admission")
                    job_id = str(uuid.uuid4())
                    private = self.state / job_id
                    private.mkdir(mode=0o700)
                    (private / "base.tar").write_bytes(base_blob)
                    (private / "task.tar").write_bytes(task_blob)
                    job = {"job_id": job_id, "request_key": "task-" + key,
                           "body_digest": hashlib.sha256(canonical([task_id, current,cap,package_cap])).hexdigest(),
                           "user_id": trusted["user_id"], "workspace": workspace,
                           "administrator": trusted.get("administrator") is True,
                           "publication_policy_version":1 if CONFIG.get("scheduler",{}).get("concurrent_ui_preparation",False)else 0, "operation": plan["operation"], "task_id":task_id, "isolated": True, "inputs_sha256": current,
                           **({'audit_id': audit_id} if audit_id else {}),
                           "created_at": time.time(), "status": "queued", "phase": "waiting", "compiler_memory_cap":cap,"package_memory_cap":package_cap,
                           "images": {}, "log": "", "tool_name": "v3_build_work",
                           "lease_until": max(lease_until, time.time() + 4 * 3600),
                           "access_fingerprint": fingerprint, "revoked": False,
                           "base_release": self._published_release_identity()}
                    if decision == "proceed":
                        job["sync_ack_digest"] = report["digest"]
                    job["synchronization"] = report
                    if host_only:
                        job["rust_tests"]={"status":"not_required","summary":"Exact installed host broker and its docs/tests only; application runtime unchanged"}
                        job["broker_install"]={"service_dir":CONFIG["service_dir"],"paths":[p for p in current_changed if p.startswith("v3/build-service/")]}
                    elif plan["broker_install_required"]:
                        job["broker_install"]={"required":True,"paths":[p for p in current_changed if p.startswith("v3/build-service/")],
                            "note":"This release does not install the broker; install the task tree and restart it"}
                    if ui_only:
                        job["rust_tests"] = {"status": "not_required",
                            "summary": "Compatible assets/plugin; no core Rust build required"}
                    job.update(ownership_id=item["key"],ownership_epoch=item.get("ownership_epoch"),source_generation=item.get("source_generation",0),
                               release_mode=item.get("release_mode","dev"))
                    if item.get("rebuild"):job["rebuild"]=dict(item["rebuild"])
                    if check_evidence is not None:job["check_evidence"]=check_evidence
                    # A queued patch is an edit finish has not applied. Name it before closing so it is
                    # never dropped silently; keep it on the closed record for recovery.
                    queued_finish = item.get("queued_patch")
                    queued_notice = None
                    if queued_finish:
                        queued_notice = {"request_id": queued_finish.get("request_id"),
                                         "paths": list(queued_finish.get("paths") or []),
                                         "fits": (queued_finish.get("fit") or {}).get("fits"),
                                         "warning": "This task still had a queued patch when finish closed it. "
                                                    "The patch was not applied; send it again on a new task or apply it "
                                                    "to that task's draft. Its paths are listed here."}
                        item["dropped_queued_patch"] = {**queued_notice, "dropped_at": time.time(),
                                                        "job_id": job_id}
                    self._save(job)
                    self.jobs[job_id] = job
                    item.update(status="closed", inputs_sha256=current, job_id=job_id,
                                finished_at=time.time())
                    self._save_work()
                    # These attested archives were persisted above; do not overlap their inspection buffers with build preparation.
                    test_advice=test_change_advice(current_changed,release.entries(base_blob,context_digest),release.entries(candidate,context_digest))
                    del base_blob,task_blob,live,candidate
                    if ui_only and self._can_start_parallel_ui():
                        self._start_parallel_ui(job)
                    else:
                        self._start_next()
                    advice=" ".join(a for a in(ui_test_advice(list(self.jobs.values()),task_id,current,current_changed),test_advice)if a)
                    return {"task_id": task_id, "status": "closed",
                            "open_count": len(self._open_work()), "job_id": job_id,
                            "inputs_sha256": current, **({"advice": advice} if advice else {}),
                            **({"check_route": check_evidence["route"]} if check_evidence else {}),
                            **({"queued_patch": queued_notice} if queued_notice else {})}
                if self.active is not None or self.active_ui is not None:
                    raise ValueError("build or deployment active; close after it finishes")
                current, _ = context_digest(self.runner.snapshot())
                if current != expected:
                    raise ValueError("stale work inputs")
                item.update(status="closed", inputs_sha256=current, finished_at=time.time())
                self._save_work()
                job_id = self._auto_schedule(item, trusted, workspace)
                return {"task_id": task_id, "status": "closed", "open_count": len(self._open_work()),
                        "job_id": job_id, "inputs_sha256": current}
            if name == "v3_build_status":
                if args:
                    raise ValueError("status takes no arguments")
                digest, count = context_digest(self.runner.snapshot())
                containers = {}
                for role, target in zip(("api", "loop"), TARGETS):
                    try:
                        value = self.runner.inspect(target)
                        containers[role] = {"image_id": value["Image"], "state": value["State"]["Status"], "health": value["State"].get("Health", {}).get("Status", "unknown")}
                    except Exception:
                        containers[role] = {"state": "unavailable"}
                # Select before viewing: a view scrubs the job's whole log, and the operator owns hundreds of jobs.
                owned = [j for j in sorted(self.jobs.values(), key=lambda j: j["created_at"], reverse=True) if self._owned(j, trusted, workspace)][:3]
                jobs = [self._view(j) for j in owned]
                live = self._current_release_blob()
                return {"inputs_sha256": digest, "input_files": count, "containers": containers, "jobs": jobs, "busy": self.active is not None or self.active_ui is not None,
                        "synchronization": self._sync_report(live, live, ())}
            if name == "v3_build_progress":
                if set(args) != {"job_id"}:
                    raise ValueError("job_id required")
                job = self.jobs.get(args["job_id"])
                participant = any(self._owned(item, trusted, workspace) and item.get("job_id") == args["job_id"]
                                  for item in self.work.values())
                # The administrator dashboard reads any job's stages (the in-app Broker card page),
                # as it may cancel any job; it is not the owner, so it never keeps a task alive.
                owner = bool(job) and (self._owned(job, trusted, workspace) or participant)
                dashboard = not owner and self.administrator(trusted)
                if not job or not (owner or dashboard):
                    raise ValueError("job not available to this session")
                completed = sum(1 for j in self.jobs.values() if j.get("status") == "completed")
                if getattr(self, "_stage_baselines", (None,))[0] != completed:
                    self._stage_baselines = (completed, stage_baselines(list(self.jobs.values())))
                if not dashboard:
                    self._touch_job_task(job, trusted, workspace)
                cache = self.__dict__.setdefault("_progress_cache", {})
                hit = cache.get(job["job_id"])
                if hit and time.monotonic() - hit[0] < READ_CACHE_SECONDS:
                    value = copy.deepcopy(hit[1])
                else:
                    if len(cache) > 256:
                        cache.clear()
                    group = self.jobs.get((job.get("merge") or {}).get("group"))
                    if scheduler_module.merge_quiet(job) and job["status"] == "running" and group is not None:
                        # The merged build's shared stage timings only: no failed tests, background or log.
                        value = {key: item for key, item in job_progress(group, self._stage_baselines[1], time.time()).items()
                                 if key not in ("failed_tests", "background")}
                        value.update(job_id=job["job_id"], status=job["status"], idle_seconds=0)
                    else:
                        value = job_progress(job, self._stage_baselines[1], time.time())
                    if scheduler_module.merge_quiet(job):
                        value["merge_quiet"] = True
                    # Step-level detail for the Builds card and buildctl (progress_detail).
                    if getattr(self, "_step_plans", (None,))[0] != completed:
                        self._step_plans = (completed, step_baselines(list(self.jobs.values())))
                    value["detail"] = progress_detail(
                        job, self.jobs, self._step_plans[1], time.time(),
                        session_of=lambda task_id: task_session(next((i for i in self.work.values() if i.get("task_id") == task_id), None)),
                        clean=lambda text: scrub(text, self.runner.secrets), cls=value.get("class"))
                    cache[job["job_id"]] = (time.monotonic(), copy.deepcopy(value))
                value["progress_note"] = progress_note(job)
                if job.get("status") == "queued":
                    value["queue"] = self._queue_block(job)
                    # Who this job waits behind: task, owning session (session= in its summary) and phase.
                    items = {item.get("task_id"): item for item in self.work.values()}
                    def session(task_id):
                        return task_session(items.get(task_id))
                    # Queued jobs count as ahead only in _start_next's own order: a broker install's release passes
                    # older queued work, so it was shown "behind" jobs it would start before (12-20 032cee7c).
                    first = set(self._install_owner())
                    mine = self._start_order(job, first)
                    value["queued_behind"] = [{"job_id": other["job_id"], "task_id": other.get("task_id"), "session": session(other.get("task_id")),
                                               "status": other.get("status"), "phase": other.get("phase")}
                                              for other in sorted(self.jobs.values(), key=lambda j: j.get("created_at") or 0)
                                              if other is not job and other.get("status") in {"queued", "running"}
                                              and other.get("check_task") != "merge_precheck"
                                              and not (scheduler_module.merge_member(job) and scheduler_module.merge_member(other))
                                              and (other.get("status") == "running" or self._start_order(other, first) < mine)][:8]
                    # An uncertain release starts nothing but holds every queued job until it is reconciled.
                    # The exact reconcile action rides along, so a waiting session can pass it on (or act, if it owns it).
                    hold = str(self._unresolved_release_error(job["job_id"]) or "")
                    value["queued_behind"] += [{"job_id": other["job_id"], "task_id": other.get("task_id"), "session": session(other.get("task_id")),
                                                "status": "uncertain", "phase": other.get("phase"), "next": hold}
                                               for other in self._unresolved_releases(job["job_id"])][:4]
                item = next((i for i in self.work.values() if i.get("job_id") == job["job_id"]), None)
                if item is not None:
                    # Blocker board: notes left on this job's task, and any wait cycle it is part of.
                    board = self.scheduler.board.notes(item.get("task_id"))
                    value["notes"] = (board or {}).get("notes", [])
                    value["wait_cycles"] = self.wait_cycles(item["key"])
                return value
            if name == "v3_worker_job":
                if "job_id" not in args or set(args) - {"job_id", "log_cursor", "detail", "offset", "whole_log"}:
                    raise ValueError("job_id with optional log_cursor, detail, offset and whole_log required")
                if "log_cursor" in args and (type(args["log_cursor"]) is not int or not 0 <= args["log_cursor"] <= 2**63-1):
                    raise ValueError("Invalid log cursor")
                if "detail" in args and args["detail"] not in DETAIL_SECTIONS:
                    raise ValueError("detail must be one of " + ", ".join(DETAIL_SECTIONS))
                offset = args.get("offset", 0)
                if type(offset) is not int or offset < 0:
                    raise ValueError("Invalid detail offset")
                job = self._job_lookup(args["job_id"])
                participant = any(self._owned(item, trusted, workspace) and item.get("job_id") == job["job_id"]
                                  for item in self.work.values())
                if not (self._owned(job, trusted, workspace) or participant):
                    raise ValueError("job not available to this session")
                self._incoming_lease(trusted)
                self._touch_job_task(job, trusted, workspace)
                view = self._view(job, log_cursor=args.get("log_cursor"), detail=args.get("detail"), offset=offset)
                if args.get("whole_log") is True and args.get("detail") == "log":
                    raw = scrub(job.get("log", ""), self.runner.secrets)
                    view = {**view, "scout_source": raw[-SCOUT_LOG_BYTES:]}
                return view
            operation = ("build_deploy" if name == "administrator_auto_build_deploy"
                         else "build" if name == "v3_build_image" else args.get("operation"))
            allowed = {"request_id", "expected_inputs_sha256"} | ({"operation", "job_id"} if name == "v3_worker_submit" else set())
            if name not in ("v3_build_image", "v3_worker_submit", "administrator_auto_build_deploy") or set(args) - allowed or operation not in ("build", "deploy", "build_deploy"):
                raise ValueError("unsupported fixed build operation")
            if name == "v3_worker_submit" and operation == "build_deploy":
                raise ValueError("unsupported fixed build operation")
            if self.stopping:
                raise PermissionError("host broker is stopping")
            lease_until, access_fingerprint = self._incoming_lease(trusted)
            request_id, expected = args.get("request_id"), args.get("expected_inputs_sha256")
            if not isinstance(request_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]{8,80}", request_id):
                raise ValueError("bounded stable request_id required")
            if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
                raise ValueError("expected_inputs_sha256 required")
            request_key = hashlib.sha256(canonical([trusted["user_id"], workspace, request_id])).hexdigest()
            body_digest = hashlib.sha256(canonical([name, args])).hexdigest()
            if request_key in self.requests:
                job = self.jobs[self.requests[request_key]]
                if job["body_digest"] != body_digest:
                    raise ValueError("request_id reused with changed body")
                return self._view(job)
            if self.active is not None or self.active_ui is not None:
                raise ValueError("shared V3 build target busy; coordinate writers before retry")
            if self._open_work():
                raise ValueError("registered V3 source work remains open")
            if len(self.jobs) >= 1000:
                raise ValueError("durable job limit reached; administrator maintenance required")
            blob = self.runner.snapshot()
            current, _ = context_digest(blob)
            if current != expected:
                raise ValueError("stale build inputs")
            live = self._current_release_blob()
            report = self._sync_report(live, blob, ())
            if report["total"]:
                return {"status": "needs_synchronization", "synchronization": report,
                        "reason": "Legacy checkout builds require synchronization first; use an isolated task to preserve deployed changes"}
            images = {}
            source_job = None
            if operation == "deploy":
                source_job = self.jobs.get(args.get("job_id"))
                if not source_job or not self._owned(source_job, trusted, workspace) or source_job["operation"] != "build" or source_job["status"] != "completed" or source_job["inputs_sha256"] != current:
                    raise ValueError("deploy requires this session's successful unchanged build")
                images = dict(source_job["images"])
            elif "job_id" in args:
                raise ValueError("build does not accept job_id")
            job_id = str(uuid.uuid4())
            job = {"job_id": job_id, "request_key": request_key, "body_digest": body_digest,
                   "user_id": trusted["user_id"], "workspace": workspace, "operation": operation,
                   "inputs_sha256": current, "created_at": time.time(), "status": "queued",
                   "phase": "admitted", "images": images, "log": "",
                   "tool_name": name, "lease_until": lease_until, "access_fingerprint": access_fingerprint, "revoked": False}
            if source_job:
                job["source_job_id"] = source_job["job_id"]
            self._save(job)
            self.jobs[job_id] = job
            self.requests[request_key] = job_id
            self.active = job_id
            self.pool.submit(self._run, job, blob)
            return self._view(job)

    def _record_restart_cause(self, job):
        """Best effort: tell the app which deploy and session restart it (read at recovery)."""
        # A merged build has no task (task_id None): it names no session rather than an unrelated one.
        task = next((item for item in self.work.values()
                     if job.get("task_id") is not None and item.get("task_id") == job.get("task_id")), {})
        summary = task.get("summary") or ""
        found = re.search(r"session=([^;\]]{1,80})", summary)
        cause = {"job_id": job["job_id"], "session": found.group(1).strip() if found else None}
        with contextlib.suppress(OSError):
            temporary = RESTART_CAUSE.with_suffix(".tmp")
            temporary.write_text(json.dumps(cause))
            os.chown(temporary, CONFIG["app_uid"], CONFIG["app_gid"])
            os.chmod(temporary, 0o640)
            os.replace(temporary, RESTART_CAUSE)

    def _phase(self, job, phase):
        with self.lock:
            self._batch_lease(job)
            job["phase"] = phase
            job["progress_note"] = progress_note({**job, "phase": phase, "progress_note": None})
            job.setdefault("phase_history", []).append({"phase": phase, "at": time.time()})
            job["phase_history"] = job["phase_history"][-32:]
            self._save(job)

    @contextlib.contextmanager
    def host_phase(self, job, name):
        """Attribute host-side publication work in phase_timings (P3b)."""
        with host_phase(job, name):
            yield

    def _rebase_after_ui(self, job, blob, tested_runtime=False, live_blob=None, precompile=False):
        """Rebase a candidate onto the live release, or with precompile only prove the rebase is still safe."""
        live = self._current_release_blob()if live_blob is None else live_blob
        live_digest = context_digest(live)[0]
        if live_digest == job["base_inputs_sha256"]:
            return blob
        folder = self.state / job["job_id"]
        merged = live
        changed = set()
        checkout = self._checkout_live()
        parts = ([self.jobs[key] for key in job["merge_members"]] if job.get("merge_members")
                 else (job, *(self.jobs[key] for key in job.get("batch_members", []))))
        for part in parts:
            part_dir = self.state / part["job_id"]
            merged, paths = release.candidate(
                (part_dir / "base.tar").read_bytes(),
                (part_dir / "task.tar").read_bytes(), merged, context_digest,
                checkout=checkout)
            changed.update(paths)
        merged, indexed = self._docs_index_candidate(merged, sorted(changed))
        changed.update(indexed)
        patterns = release.live_patterns(release.entries(merged, context_digest))
        if tested_runtime:
            old_ui = release.entries(blob, context_digest)
            new_ui = release.entries(merged, context_digest)
            core_inputs=self.runner.core_compile_inputs()if hasattr(self.runner,"core_compile_inputs")else set()
            # Before compilation no built-input attestation exists yet; exempting notes early
            # only defers a late failure, it can never create one.
            built_inputs={}if precompile else job.get("linked_stable",{}).get("compiled_inputs",{})
            docs_attested=isinstance(core_inputs,set)and "v3/src/main.rs"in core_inputs and (precompile or isinstance(built_inputs,dict)and "v3/src/main.rs"in built_inputs)
            def ordinary_note(name):
                # Both installed and built compiler evidence must exclude a note.
                # Live files are read from the checkout, so their released bytes never reach the runtime.
                return docs_attested and (name.startswith("v3/docs/")and name.endswith(".md") or release.is_live(name,patterns))and name not in core_inputs and name not in built_inputs
            before = {name: item for name, item in old_ui.items()
                      if not hot_source_path(name)and not ordinary_note(name)and not generic_package_path(name,blob,old_ui)}
            after = {name: item for name, item in new_ui.items()
                     if not hot_source_path(name)and not ordinary_note(name)and not generic_package_path(name,merged,new_ui)}
            if before != after:
                delta={name for name in set(before)|set(after) if before.get(name)!=after.get(name)}
                # Only a fully installed host-only broker source release may rebase
                # a tested application image without rebuilding that image.
                if not self.host_source_only(delta,merged,{"local_caller":True}):
                    raise ValueError("runtime build inputs changed during UI release")
            if any(old_ui.get(name)!=new_ui.get(name)for name in set(core_inputs)|set(built_inputs)):
                raise ValueError("Compiler-attested runtime input changed during rebase")
            if precompile:
                return merged
            job["built_inputs_sha256"] = job["inputs_sha256"]
            job["rust_tests"] = {"status": "passed",
                "summary": "Runtime inputs tested before UI asset rebase; UI assets validated separately"}
        elif not all(hot_source_path(path)or release.is_live(path,patterns)or generic_package_path(path,blob)or generic_package_path(path,merged)for path in changed):
            # A broker release publishes only bytes broker_install already installed (host_source_only); other
            # releases moving live meanwhile change nothing it runs, so it rebases instead of failing (12-20 cf27852c).
            if not(job.get("operation")=="host_service_deploy"and self.host_source_only(changed,merged,{"local_caller":True})):
                raise ValueError("parallel UI release changed runtime inputs")
        digest = context_digest(merged)[0]
        release_root = folder / ("release-rebased-" + digest[:16])
        if release_root.exists():
            prepared = release.snapshot(release_root, CONTEXT, context_digest)
            if context_digest(prepared)[0] != digest:
                raise ValueError("rebased release snapshot changed")
        else:
            release.extract(release_root, merged, context_digest)
        (folder / "candidate.tar").write_bytes(merged)
        with self.lock:
            job.update(inputs_sha256=digest, base_inputs_sha256=live_digest,
                       changed_paths=sorted(changed), release_root=str(release_root))
            for member_id in job.get("batch_members", []):
                member = self.jobs[member_id]
                (self.state / member_id / "candidate.tar").write_bytes(merged)
                member.update(inputs_sha256=digest, base_inputs_sha256=live_digest)
                self._save(member)
            self._save(job)
        return merged

    def attest_release_base(self,job,blob):
        """Fail in seconds when a concurrent release already makes this job's deferred rebase unsafe."""
        if job.get("operation")!="build_deploy"or not job.get("isolated")or job.get("prepared_publication"):
            return
        self._rebase_after_ui(job,blob,tested_runtime=True,precompile=True)

    @contextlib.contextmanager
    def boot_effect_lease(self,job=None):
        """Serialize publication/container replacement against the trusted boot host."""
        path=Path(CONFIG["install_root"]).parent/"boot-supervisor/effects.lock"
        if not path.exists():
            if path.with_name("ui.sock").exists():raise ValueError("Boot effect lease missing")
            yield;return
        fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW)
        try:
            info=os.fstat(fd)
            if not stat.S_ISREG(info.st_mode)or info.st_uid!=0 or info.st_nlink!=1 or info.st_mode&0o022:raise ValueError("Boot effect lease identity")
            if job is None:fcntl.flock(fd,fcntl.LOCK_EX)
            else:
                def probe():
                    try:fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB);return True
                    except BlockingIOError:return False
                self.ui_publication.wait_for(job,"boot_effect_lease",probe)
            yield
        finally:os.close(fd)

    def _run_ui_hot(self, job, blob):
        """Compile independent packages outside publication, then rebase and revalidate under its short lock."""
        if any(engine_component_source_path(path)for path in job.get("changed_paths",[]))and not self.runner.engine_hot_swappable():
            raise ValueError("Independent engine replacement requires live mode; publish a coordinated core release")
        if self.scheduler.mode=="enforce"and job["operation"]=="plugin_deploy":
            self._phase(job,"compiling_plugins")
            job["plugin_artifacts"]=self.runner.build_ability_artifacts(job["job_id"],source_root=Path(job["release_root"]))
            job["engine_artifacts"]=self.runner.build_engine_artifacts(job["job_id"],source_root=Path(job["release_root"]))
        # A broker release first passes every broker test file that reaches a changed module (new
        # failures only). Run it before publication starts, so a failure is an ordinary failed
        # release (reopenable, queue free) rather than an uncertain one holding the release queue.
        if job["operation"]=="host_service_deploy"and"python_gate"not in job:
            targets=broker_gate_tests(job["release_root"],job.get("changed_paths",()))
            job["python_gate"]=self.python_test_check(job,Path(job["release_root"]),targets,540)if targets else None
            self._save(job)
        if self.ui_publication.enabled(job):
            return self.ui_publication.run(job,blob,self._run_ui_hot_locked)
        with self.deploy_lock,self.boot_effect_lease():
            self._run_ui_hot_locked(job, blob)

    def _run_ui_hot_locked(self, job, blob):
        if any(engine_component_source_path(path)for path in job.get("changed_paths",[]))and not self.runner.engine_hot_swappable():
            raise ValueError("Independent engine replacement requires live mode; publish a coordinated core release")
        if self._has_unresolved_release(job["job_id"]):
            raise ValueError("uncertain release must be reconciled before UI switch")
        if not self._audit_deploy_allowed(job):
            return
        if not job.get("prepared_publication"):
            blob = self._rebase_after_ui(job, blob)
        with self.lock:
            job["hot_assets"] = True
            self._save(job)
        if not job.get("prepared_publication"):
            if not self._sync_job(job, self._current_release_blob(), blob, job.get("changed_paths", ())):return
            self._phase(job, "indexing_source")
            self.runner.stage_assets(blob, job["job_id"])
            self.runner.validate_ui(job["job_id"], job["changed_paths"], baseline=job["operation"]=="plugin_deploy")
        # Normally already run by _run_ui_hot before publication; kept for direct callers.
        if job["operation"]=="host_service_deploy"and"python_gate"not in job:
            targets=broker_gate_tests(job["release_root"],job.get("changed_paths",()))
            if targets:job["python_gate"]=self.python_test_check(job,Path(job["release_root"]),targets,540)
        self._save(job)
        prepared = release.snapshot(Path(job["release_root"]), CONTEXT, context_digest)
        if context_digest(prepared)[0] != job["inputs_sha256"]:
            raise ValueError("frozen UI release changed")
        if context_digest(self._current_release_blob())[0] != job["base_inputs_sha256"]:
            raise ValueError("release base changed before UI switch")
        previous = {role: self.runner.inspect(name)
                    for role, name in zip(("api", "loop"), TARGETS)}
        with self.lock:
            job["images"] = {role: previous[role]["Image"] for role in ("api", "loop")}
            job["consumer_before"]={role:{"id":previous[role]["Id"],"image":previous[role]["Image"]}for role in ("api","loop")}
            job["asset_previous"] = self.runner.current_asset_id()
            self._save(job)
        self._phase(job, "switching_ui")
        with self.lock:
            self._batch_lease(job)
            job["effects_started"] = True
            self._save(job)
        self.runner.activate_assets(job["job_id"])
        self.runner.promote_live_ui(self._current_release_blob(), blob, job["changed_paths"], self._task_base(job))
        self._phase(job, "checking_ui")
        self.runner.verify_ui(job["changed_paths"])
        for role, name in zip(("api", "loop"), TARGETS):
            if not self.runner.healthy(name, job["images"][role]):
                raise RuntimeError("V3 " + role + " unhealthy after UI switch")
        if job["operation"]=="plugin_deploy":
            self._promote_live_abilities(job,blob,self._task_base(job))
            if hasattr(self.runner,"verify_plugin_adoption"):
                job["consumer_adoption"]=self.runner.verify_plugin_adoption(job["job_id"])
                job["engine_execution_modes"]=self.runner.engine_execution_modes(job["job_id"])
            for role,name in zip(("api","loop"),TARGETS):
                if self.runner.inspect(name).get("Id")!=previous[role].get("Id"):
                    raise RuntimeError("Unrelated container replaced during plugin publication")
        self._phase(job, "promoting_checkout")
        self.runner.promote_checkout(self._current_release_blob(), blob, job["changed_paths"], self._task_base(job))
        job["synchronization"] = self._sync_report(blob, blob, ())
        with self.lock:
            self._batch_lease(job)
            drift = self.helper_drift() if job["operation"]=="host_service_deploy" else None
            if drift and not drift["current"]:job["host_helper"]=drift
            job.update(status="completed", phase="finished", reason=("Installed host service source published; application images unchanged"
                       + ("; " + drift["text"] if drift and not drift["current"] else "")) if job["operation"]=="host_service_deploy" else "Ability assets and packages published; application images unchanged" if job["operation"]=="plugin_deploy" else "Standalone monitoring artifact published; activation deferred" if monitoring_component.only_paths(job.get("changed_paths",[])) else "UI assets served from frozen release",
                       finished_at=time.time())
            job.setdefault("phase_history", []).append(
                {"phase": "finished", "at": job["finished_at"]})
            self._save(job)
        if job.get("status") == "completed" and job.get("audit_id"):
            try:
                self.audit.mark_deployed(job["audit_id"], job["job_id"])
                self._audit_advance(job["audit_id"])
            except Exception as error:
                broker_log("audit deploy record failed: " + type(error).__name__)
        if self._closes_itself(job):
            self._rebuild_closeout(job)

    def _start_early(self, job, blob):
        """Overlap a build_deploy's work that the build does not feed: saving the live images for
        rollback, and the candidate's UI fixtures. Either can be redone at its usual step."""
        executor = getattr(self.runner, "executor", None)
        if executor is None or job["operation"] != "build_deploy":
            return {}
        # Each records its duration in phase_timings (early_rollback_save, early_ui_tests).
        def record(key, error):
            # Record a failure when it happens, so progress and the monitor see it before the join (B1).
            with self.lock:
                job.setdefault("early_work", {})[key] = failure_summary(scrub(str(error), self.runner.secrets))
        def rollback():
            try:
                with host_phase(job, "early_rollback_save"):
                    images = [self.runner.inspect(name)["Image"] for name in TARGETS]
                    path = self.state / "execution" / job["job_id"] / "rollback-early.tar"
                    path.parent.mkdir(parents=True, exist_ok=True)
                    self.runner.export(images, path)
                    return images, path
            except Exception as error:
                record("rollback", error)
                raise
        def ui():
            try:
                with host_phase(job, "early_ui_tests"):
                    return self.ui_publication.prewarm(job, blob)
            except Exception as error:
                record("ui", error)
                raise
        early = {"rollback": executor.background(rollback, "early-rollback")}
        if self.ui_publication.enabled(job):
            early["ui"] = executor.background(ui, "early-ui-tests")
        return early

    def _join_early(self, job, early):
        """Wait for overlapped work; a failure there only costs the time it would have saved."""
        results = {}
        for name, handle in early.items():
            try:
                results[name] = handle.result()
            except Exception as error:
                with self.lock:
                    job.setdefault("early_work", {}).setdefault(name, failure_summary(scrub(str(error), self.runner.secrets)))
        ui = results.get("ui")
        if ui:
            with self.lock:
                job.setdefault("early_work", {})["ui"] = {"executed": len(ui.get("executed_tests", ())), "reused": len(ui.get("reused_tests", ()))}
        return results

    def _run(self, job, blob):
        """Execute a sealed job; hot plugins compile before rebasing and stage immutable assets only afterward."""
        with self.lock:
            event = self.job_cancellations.setdefault(job["job_id"], threading.Event())
            if job.get("cancel_request"):
                event.set()
        if hasattr(self.runner, "job_context"):
            self.runner.job_context.job = job
            self.runner.job_context.event = event
        mutated = False
        deploy_locked = False
        boot_guard = None
        publication_started = None
        early = {}
        ready = {}
        try:
            with self.lock:
                self._batch_lease(job)
                job["status"] = "running"
                job["started_at"] = time.time()
                self._save(job)
                if job["operation"] == "build_deploy":
                    # A start never waits for an ahead-of-time check; the build gets the sidekick back.
                    self._precheck_cancel("a build started")
            if job.get("audit_resume"):
                blob, proceed = self._rebase_resumed(job, blob)
                if not proceed:
                    return
            if not job.get("audit_resume"):
                self._audit_start_job(job)
            self._retry_failed_first(job)
            if job["operation"]=="host_service_deploy":
                # A chat administrator publishes the host tree broker_install already installed; the byte check stays.
                authority={"local_caller":job["user_id"] in scheduler_module.LOCAL_OPERATORS,"administrator":job.get("administrator") is True}
                if not self.administrator(authority):raise PermissionError("Host source release needs the local operator or an administrator session; this job carries neither")
                if not self.host_source_only(job["changed_paths"],blob,authority):raise PermissionError("Installed host source changed after admission: the installed broker no longer matches this task's broker files; install this task tree again, then finish")
                if not self.runner.ui_hot_swappable():raise ValueError("Host source publication requires frozen asset mounts")
                self._run_ui_hot(job,blob)
                return
            if job["operation"]=="plugin_deploy" and not self.runner.plugin_hot_swappable():
                raise ValueError("General ability runtime contract unavailable; core migration required")
            if job["operation"]=="plugin_deploy" and not self.runner.ui_hot_swappable():
                raise ValueError("Index maintenance requires hot publication; container replacement is forbidden")
            if job["operation"] in HOT_OPERATIONS and self.runner.ui_hot_swappable():
                self._run_ui_hot(job, blob)
                return
            # A release resumed after parking keeps the images it built before it parked.
            if job["operation"] in ("build", "build_deploy") and not job.get("audit_resume"):
                if job.get("isolated") and job["operation"]=="build_deploy" and not job.get("packaging_resume") and not job.get("merge_members"):
                    previous=sorted((prior for prior in self.jobs.values()
                        if prior["job_id"]!=job["job_id"] and prior.get("task_id")==job.get("task_id")
                        and prior.get("status")=="failed" and not prior.get("effects_started")
                        and prior.get("inputs_sha256")==context_digest(blob)[0] and set(prior.get("images",{}))=={"api","loop"}),
                        key=lambda prior:prior.get("finished_at",0),reverse=True)
                    if previous:
                        # Recovery is an optimization: an unprovable prior pair means a fresh build.
                        try:
                            if not self.package_cache.enabled:raise ValueError("Persistent dependency cache required before failed image recovery")
                            self.package_cache.ready(blob)
                            proof=image_reuse_module.legacy_pair(self.runner,previous[0],blob)
                        except ValueError as error:
                            with self.lock:
                                job["legacy_image_rejection"]=scrub(str(error),self.runner.secrets)
                                self._save(job)
                        else:
                            with self.lock:
                                job["legacy_image_proof"]=proof
                                self._save(job)
                if job.get("legacy_image_proof"):self.runner.check_space(MIN_DEPLOY_FREE)
                else:self.runner.prepare_build_space()
                # Capture current environment values privately solely to scrub
                # any accidental occurrence in compiler output.
                for target in TARGETS:
                    try:
                        self.runner.inspect(target)
                    except Exception:
                        pass
                early = self._start_early(job, blob)
                for role in ("api", "loop"):
                    self.runner.check_space(MIN_DEPLOY_FREE)
                    self._phase(job, "building_" + role)
                    if role == "api":
                        with self.lock:
                            job["rust_tests"] = {"status": "running"}
                            self._save(job)
                    # The api build runs the compile and the tests: it is never repeated; the loop image is.
                    image, log = (self._repeat_step(job, "building_loop", lambda: self.runner.build(blob, job["job_id"], role))
                                  if role == "loop" else self.runner.build(blob, job["job_id"], role))
                    with self.lock:
                        job["images"][role] = image
                        if role == "api":
                            job["rust_tests"] = {"status": "passed",
                                "summary": "Locked Rust tests passed in the tested image build"}
                        job["log"] = scrub(job["log"] + log, self.runner.secrets)
                        self._save(job)
                self.runner.check_space(MIN_DEPLOY_FREE)
                if self.scheduler.mode=="enforce":
                    self._phase(job,"preparing_plugins")
                    # Prepare confined artifacts first; freeze assets only after the final locked rebase.
                    job["engine_artifacts"]=self._repeat_step(job,"preparing_plugins",
                        lambda:self.runner.build_engine_artifacts(job["job_id"],source_root=Path(job["release_root"])))
                    job["plugin_artifacts"]=self._repeat_step(job,"preparing_plugins",
                        lambda:self.runner.build_ability_artifacts(job["job_id"],source_root=Path(job["release_root"])))
            ready, early = self._join_early(job, early), {}
            if job["operation"] in ("deploy", "build_deploy", "ui_deploy", "plugin_deploy"):
                if not self._audit_deploy_allowed(job, park=not job.get("batch_members")):
                    return
                if self.ui_publication.enabled(job):
                    admitted=self.ui_publication.admit(job,blob,tested_runtime=job["operation"]=="build_deploy")
                    if admitted is None:return
                    blob,boot_guard=admitted;deploy_locked=True;publication_started=time.monotonic()
                else:
                    self.deploy_lock.acquire();deploy_locked = True
                    boot_guard=self.boot_effect_lease();boot_guard.__enter__()
                if self._has_unresolved_release(job["job_id"]):
                    raise ValueError("uncertain release must be reconciled before deployment")
                if not job.get("prepared_publication"):
                    if job.get("isolated") and job["operation"] == "build_deploy":
                        blob = self._rebase_after_ui(job, blob, tested_runtime=True)
                    if job.get("merge_members"):
                        self._merge_sync(job, blob)
                    elif job.get("isolated") and not self._sync_job(job, self._current_release_blob(), blob, job.get("changed_paths", ())):return
                    self._phase(job, "indexing_source")
                    self.runner.stage_assets(blob, job["job_id"])
                    self.runner.validate_ui(job["job_id"], job.get("changed_paths", ()), baseline=job["operation"]=="plugin_deploy")
                self._save(job)
                with self.lock:
                    job["asset_previous"] = self.runner.current_asset_id()
                    self._save(job)
                self._phase(job, "capturing_rollback")
                previous = {role: self.runner.inspect(name) for role, name in zip(("api", "loop"), TARGETS)}
                if job["operation"] in HOT_OPERATIONS:
                    job["images"] = {role: previous[role]["Image"] for role in ("api", "loop")}
                private = self.state / job["job_id"]
                private.mkdir(mode=0o700, exist_ok=bool(job.get("isolated")))
                # Credentials remain in protected host state, never tool output.
                fd = os.open(private / "container-config.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
                with os.fdopen(fd, "wb") as stream:
                    stream.write(canonical(previous))
                    stream.flush()
                    os.fsync(stream.fileno())
                with host_phase(job,"rollback_export"):
                    wanted = [previous[r]["Image"] for r in ("api", "loop")]
                    saved = ready.get("rollback")
                    if saved and saved[0] == wanted:
                        # Saved while the build ran, and the live images have not changed since.
                        os.replace(saved[1], private / "rollback-images.tar")
                        directory = os.open(private, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
                        try:
                            os.fsync(directory)
                        finally:
                            os.close(directory)
                    else:
                        # The export writes a temporary file and replaces the destination: safe to repeat.
                        self._repeat_step(job, "rollback_export", lambda: self.runner.export(wanted, private / "rollback-images.tar"))
                if job.get("isolated"):
                    prepared = release.snapshot(Path(job["release_root"]), CONTEXT, context_digest)
                    if context_digest(prepared)[0] != job["inputs_sha256"]:
                        raise ValueError("frozen release changed before deployment")
                    if context_digest(self._current_release_blob())[0] != job["base_inputs_sha256"]:
                        raise ValueError("release base changed before deployment")
                elif context_digest(self.runner.snapshot())[0] != job["inputs_sha256"]:
                    raise ValueError("build inputs changed before deployment")
                if self._open_work() and not job.get("isolated"):
                    raise ValueError("registered V3 source work reopened before deployment")
                with self.lock:
                    job["rollback"] = {"api": TARGETS[0] + "-pre-build-" + job["job_id"], "loop": TARGETS[1] + "-pre-build-" + job["job_id"]}
                    self._save(job)
                # Packaging and final preparation may be separated by a rebase.
                # An absent output must fail while both original consumers still run.
                self._phase(job, "checking_candidate_images")
                with host_phase(job,"checking_candidate_images"):
                    self._repeat_step(job,"checking_candidate_images",lambda:self.runner.preflight_deploy_images(job["images"],job["job_id"]))
                self._phase(job,"checking_runtime_mounts")
                # Production Runner always implements this gate; legacy test adapters can omit it.
                if hasattr(self.runner,"preflight_runtime_mounts"):
                    with host_phase(job,"checking_runtime_mounts"):
                        self._repeat_step(job,"checking_runtime_mounts",lambda:self.runner.preflight_runtime_mounts(job,previous))
                # Create both replacements stopped beside the running consumers, so a
                # rejected configuration fails before anything they serve changes.
                self._phase(job, "creating_candidates")
                staged = {role: candidate_name(name, job["job_id"]) for role, name in zip(("api", "loop"), TARGETS)}
                created = []
                with host_phase(job, "creating_candidates"):
                    try:
                        for role, name in zip(("api", "loop"), TARGETS):
                            identity = self.runner.create(name, job["images"][role], previous[role],
                                                          job["release_root"] if job.get("isolated") else None, as_name=staged[role])
                            created.append(role)
                            if job.get("isolated") and isinstance(identity, str) and re.fullmatch(r"[a-f0-9]{64}", identity):
                                with self.lock:
                                    job.setdefault("candidate_containers", {})[role] = identity
                                    self._save(job)
                    except Exception:
                        for role, name in zip(("api", "loop"), TARGETS):
                            if role in created:
                                # Quarantine, never delete; the original error is the job's reason.
                                with contextlib.suppress(Exception):
                                    self.runner.rename(staged[role], name + "-failed-build-" + job["job_id"])
                        raise
                # Record intent before each externally visible mutation. On a
                # crash the next broker only reconciles, never retries it.
                self._phase(job, "stopping_loop")
                with self.lock:
                    self._batch_lease(job)
                    # The API cannot renew while it replaces itself. A bounded
                    # commit lease covers container health and keeps revocation live.
                    job["lease_until"] = max(job["lease_until"], time.time() + 180 + LOOP_DRAIN_STOP_SECONDS)
                    for member_id in [*job.get("batch_members", []), *job.get("merge_members", [])]:
                        member = self.jobs[member_id]
                        member["lease_until"] = max(member["lease_until"], job["lease_until"])
                        self._save(member)
                    job["effects_started"] = True
                    self._save(job)
                mutated = True
                with host_phase(job,"stopping_loop"):
                    self._record_restart_cause(job)
                    self.runner.stop(TARGETS[1], LOOP_DRAIN_STOP_SECONDS)
                self._phase(job, "stopping_api")
                with host_phase(job,"stopping_api"):
                    self.runner.stop(TARGETS[0])
                # A predecessor that came back during its drain would keep the loop lease
                # from its replacement; stop it again or fail while restore still applies.
                for role, name in zip(("api", "loop"), TARGETS):
                    if self.runner.inspect(name)["State"]["Status"] == "running":
                        self.runner.stop(name)
                        if self.runner.inspect(name)["State"]["Status"] == "running":
                            raise RuntimeError("previous V3 " + role + " restarted while stopping")
                self._phase(job, "switching_ui")
                with host_phase(job,"switching_ui"):
                    self.runner.activate_assets(job["job_id"])
                settings = self._changed_settings(job, blob)
                if settings:
                    # Before the new containers start, so they read the released values (see promote_settings).
                    self._phase(job, "promoting_settings")
                    with host_phase(job, "promoting_settings"):
                        self.runner.promote_settings(self._current_release_blob(), blob, settings, self._task_base(job), job["job_id"])
                for role, name in zip(("api", "loop"), TARGETS):
                    self._phase(job, "renaming_" + role)
                    self.runner.rename(name, job["rollback"][role])
                    self._phase(job, "activating_" + role)
                    with host_phase(job,"recreate_"+role):
                        self.runner.rename(staged[role], name)
                        self._phase(job, "starting_" + role)
                        self.runner.start(name)
                # API readiness depends on the loop heartbeat. Start both
                # replacements before waiting for either, retaining a durable
                # checkpoint and live lease check for every health phase.
                self._check_health_and_browser(job)
                self._sync_worker(job)
                if self.runner.ui_hot_swappable():
                    self.runner.promote_live_ui(self._current_release_blob(), blob, job.get("changed_paths", ()), self._task_base(job))
                    self._phase(job, "checking_ui")
                    with host_phase(job,"checking_ui"):
                        self.runner.verify_ui(job.get("changed_paths", ()))
            if hasattr(self.runner,"engine_execution_modes"):
                job["engine_execution_modes"]=self.runner.engine_execution_modes(job["job_id"])
            if job.get("isolated"):
                self._phase(job, "promoting_checkout")
                with host_phase(job,"promoting_checkout"):
                    self.runner.promote_checkout(self._current_release_blob(), blob, job["changed_paths"], self._task_base(job))
                job["synchronization"] = self._sync_report(blob, blob, ())
            after, _ = context_digest(
                release.snapshot(Path(job["release_root"]), CONTEXT, context_digest)
                if job.get("isolated") else self.runner.snapshot())
            with self.lock:
                self._batch_lease(job)
                job["status"] = "completed" if after == job["inputs_sha256"] else ("uncertain" if mutated else "stale")
                job["reason"] = "inputs unchanged" if after == job["inputs_sha256"] else "build inputs changed; artifact cannot be used for deployment"
                job["phase"] = "finished"
                job["finished_at"] = time.time()
                job.setdefault("phase_history", []).append({"phase": "finished", "at": job["finished_at"]})
                self._save(job)
            if job["status"] == "completed" and job["operation"] in ("deploy", "build_deploy", "ui_deploy", "plugin_deploy"):
                self._docs_release_launch(job)
            if job["status"] == "completed" and job.get("audit_id") and job["operation"] in ("deploy", "build_deploy", "ui_deploy", "plugin_deploy"):
                try:
                    self.audit.mark_deployed(job["audit_id"], job["job_id"])
                    self._audit_advance(job["audit_id"])
                except Exception as error:
                    broker_log("audit deploy record failed: " + type(error).__name__)
            if job.get("merge_members"):
                # Members' outcomes and closeouts never change the group's own outcome: a failure here is logged
                # and left for _merge_sweep (merge_settled stays false), never turned into an uncertain release.
                try:
                    with self.lock:
                        closing = self._merge_settle(job)
                        job["merge_settled"] = not self._merge_waiting(job)
                        self._save(job)
                    self._merge_close(closing)
                except Exception as error:  # noqa: BLE001 - the deployed group stays as it ended
                    broker_log("merged build " + job["job_id"][:8] + " member settle deferred: " + type(error).__name__
                               + ": " + scrub(str(error), self.runner.secrets)[:200])
            elif self._closes_itself(job):
                self._rebuild_closeout(job)
        except Exception as error:
            # A replacement that failed before any new consumer was healthy restores its
            # captured predecessor at once; the job stays running until that settles.
            restore = (job.get("effects_started") and job.get("phase") in AUTO_RESTORE_PHASES and job["operation"] == "build_deploy"
                       and job.get("publication_policy_version") == 1 and not isinstance(error, PermissionError) and not self.stopping)
            with self.lock:
                # A check the shutdown stopped stays running, so the restarted broker requeues it instead of cancelling it.
                requeue = job.get("shutdown_requeue") and isinstance(error, PermissionError) and not job.get("effects_started")
                job["status"] = "running" if restore or requeue else "uncertain" if mutated or job.get("effects_started") else ("cancelled" if isinstance(error, PermissionError) else "failed")
                job["reason"] = scrub(str(error), self.runner.secrets)
                job.update({key: (scrub(value, self.runner.secrets) if isinstance(value, str) else [scrub(name, self.runner.secrets) for name in value])
                           for key, value in failure_fields(error).items()})
                base_line = scrub("; ".join(p for p in (rust_rerun_line(job.get("rust_test_rerun")), rust_base_verdict_line(job.get("rust_test_base"))) if p), self.runner.secrets)
                if base_line:
                    current = job.get("failure_line") or ""
                    job["failure_line"] = (base_line + (" | " + current if current else ""))[:4000]
                if getattr(error, "log", None):
                    job["log"] = scrub(job.get("log", "") + error.log, self.runner.secrets)[-MAX_LOG:]
                job["finished_at"] = time.time()
                if job.get("isolated") and job.get("phase") == "promoting_checkout":
                    try:
                        job["synchronization"] = self._sync_report(self._current_release_blob(), blob, job.get("changed_paths", ()))
                        job["synchronization"]["post_deployment"] = True
                    except Exception:
                        job["synchronization"] = {"status": "unavailable", "guidance": "Inspect source synchronization before another release"}
                if job.get("rust_tests", {}).get("status") == "running":
                    job["rust_tests"] = {"status": "unconfirmed",
                        "summary": "Image build stopped before Rust test success was confirmed"}
                self._save(job)
                if job.get("merge_members") and not job.get("effects_started"):
                    self._merge_failed(job, error)
                    job["merge_settled"] = True
                    self._save(job)
            if restore:
                self._auto_restore(job)
            if job.get("merge_members") and job.get("effects_started") and job["status"] not in ("queued", "running"):
                with self.lock:
                    self._merge_settle(job)
                    job["merge_settled"] = not self._merge_waiting(job)
                    self._save(job)
        finally:
            self._join_early(job, early)
            (self.state / "execution" / job["job_id"] / "rollback-early.tar").unlink(missing_ok=True)
            if hasattr(self.runner, "job_context"):
                self.runner.job_context.job = None
                self.runner.job_context.event = None
            try:
                if publication_started is not None:
                    with self.lock:
                        job["preparation"]["publication_lock_seconds"]=time.monotonic()-publication_started;self._save(job)
            finally:
                try:
                    if boot_guard is not None:boot_guard.__exit__(None,None,None)
                finally:
                    if deploy_locked:self.ui_publication.release_locks(None)
            if job["status"] in ("cancelled", "failed") and hasattr(self, "resources"):
                # A cancel during container creation leaves a recovery_required phase that blocks all admission.
                try:
                    self.resources.reconcile_stopped(job)
                except Exception as error:
                    broker_log(f"job {job['job_id']} orphan phase cleanup deferred: {type(error).__name__}")
            with self.lock:
                self._mirror_batch(job)
                self.job_cancellations.pop(job["job_id"], None)
                if job.get("parallel_ui"):
                    self.active_ui = None
                    if job["status"] not in ("uncertain", "interrupted"):
                        self._maybe_start_parallel_ui()
                else:
                    self.active_jobs.discard(job["job_id"])
                    self.active=next(iter(self.active_jobs),None)
                if job["status"] not in ("uncertain", "interrupted"):
                    self._start_next()

    def _check_health_and_browser(self, job):
        """The API and loop health checks, with the browser moving to the new API image beside them (B5).

        The browser follows the image the API container now runs and readiness does not read the browser,
        so the two are independent. The browser sync never raises and is joined before a failed check goes
        on, so an automatic restore never races it (the restore moves it back)."""
        executor = getattr(self.runner, "executor", None)
        browser = executor.background(lambda: self._sync_browser(job), "browser-sync") if executor is not None else None
        try:
            for role, name in zip(("api", "loop"), TARGETS):
                self._phase(job, "checking_" + role)
                with host_phase(job, "checking_" + role):
                    if not self.runner.healthy(name, job["images"][role]):
                        raise RuntimeError("replacement V3 " + role + " not healthy; rollback material retained")
        finally:
            if browser is not None:
                browser.result()
        if browser is None:
            self._sync_browser(job)

    def _sync_worker(self, job):
        """Make the worker container follow the API (stream D4): on the API's image while the API runs
        the external-worker layout (`V3_EXTERNAL_WORKER=1`), stopped otherwise, so a rollback to an API
        that starts its own worker leaves this one stopped. Never raises and never fails a release;
        the outcome is `job["worker_sync"]`. Keeps one previous worker container for restoring."""
        runner = self.runner
        if not hasattr(runner, "inspect_recovery"):
            return
        job_id = job["job_id"]
        backup, candidate = WORKER + "-pre-build-" + job_id, WORKER + "-candidate-build-" + job_id
        moved = started = False
        try:
            api = runner.inspect(TARGETS[0])
            external = "V3_EXTERNAL_WORKER=1" in (api.get("Config", {}).get("Env") or [])
            previous = runner.inspect_recovery(WORKER)
            if not external:
                if previous is not None and previous.get("State", {}).get("Running"):
                    runner.stop(WORKER, 15)
                    job["worker_sync"] = {"status": "stopped"}
                else:
                    job["worker_sync"] = {"status": "off"}
                return
            image = api["Image"]
            if previous is not None and previous["Image"] == image and previous.get("State", {}).get("Running"):
                job["worker_sync"] = {"status": "current", "image": image}
                return
            with host_phase(job, "syncing_worker"):
                runner.create_body(worker_container_body(api, image), candidate)
                if previous is not None:
                    runner.stop(WORKER, 15)
                    runner.rename(WORKER, backup)
                    moved = True
                runner.rename(candidate, WORKER)
                started = True
                runner.start(WORKER)
                if not runner.healthy(WORKER, image):
                    raise RuntimeError("worker container not healthy on the new image")
            job["worker_sync"] = {"status": "completed", "image": image, **({"rollback": backup} if moved else {})}
            # Older worker backups are not needed: one previous container is enough to restore.
            for line in runner.command(["docker", "ps", "--all", "--format", "{{.Names}}", "--filter",
                                        "name=^/" + WORKER + "-pre-build-"], timeout=30).splitlines():
                if line.strip() and line.strip() != backup:
                    runner.remove(line.strip())
        except Exception as error:
            reason = scrub(str(error), runner.secrets)[:300]
            restored = False
            try:
                if started:
                    runner.stop(WORKER, 15)
                    runner.rename(WORKER, WORKER + "-failed-build-" + job_id)
                elif runner.inspect_recovery(candidate) is not None:
                    runner.rename(candidate, WORKER + "-failed-build-" + job_id)
                if moved:
                    runner.rename(backup, WORKER)
                    runner.start(WORKER)
                    restored = True
            except Exception as restore_error:
                reason += "; restore failed: " + scrub(str(restore_error), runner.secrets)[:200]
            job["worker_sync"] = {"status": "failed", "reason": reason, "restored": restored}
        finally:
            self._save(job)

    def _browser_image(self, job, api_image):
        """The image the browser container runs with the API on `api_image` (stream D6): the browser
        image packaged with that API image (this job's, or the job that built a reused or restored
        API image), when it still exists; otherwise the API image itself, as before D6."""
        own = (job.get("follower_images") or {}).get("browser")
        candidates = [own] if own and (job.get("images") or {}).get("api") in (None, api_image) else []
        for other in sorted(getattr(self, "jobs", {}).values(), key=lambda item: item.get("created_at") or 0, reverse=True):
            browser = (other.get("follower_images") or {}).get("browser")
            if browser and (other.get("images") or {}).get("api") == api_image:
                candidates.append(browser)
        for image in candidates:
            if not isinstance(image, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", image):
                continue
            try:
                if self.runner.command(["docker", "image", "inspect", "--format", "{{.Id}}", image], timeout=30).strip() == image:
                    return image
            except (OSError, RuntimeError, subprocess.SubprocessError):
                continue
        return api_image

    def _sync_browser(self, job):
        """Move the browser container onto the image the API now runs, keeping its own
        configuration; restore it on failure. Never raises: the outcome is recorded in
        `job["browser_sync"]` and a stale or stopped browser only affects browser tools."""
        runner = self.runner
        if not hasattr(runner, "inspect_recovery"):
            return
        job_id = job["job_id"]
        backup, candidate = BROWSER + "-pre-build-" + job_id, BROWSER + "-candidate-build-" + job_id
        moved = started = False
        try:
            previous = runner.inspect_recovery(BROWSER)
            if previous is None:
                return
            image = self._browser_image(job, runner.inspect(TARGETS[0])["Image"])
            if previous["Image"] == image:
                job["browser_sync"] = {"status": "current", "image": image}
                return
            with host_phase(job, "syncing_browser"):
                runner.create(BROWSER, image, previous, None, as_name=candidate)
                runner.stop(BROWSER)
                runner.rename(BROWSER, backup)
                moved = True
                runner.rename(candidate, BROWSER)
                started = True
                runner.start(BROWSER)
                if not runner.healthy(BROWSER, image):
                    raise RuntimeError("browser container not healthy on the new image")
            job["browser_sync"] = {"status": "completed", "image": image, "rollback": backup}
        except Exception as error:
            reason = scrub(str(error), runner.secrets)[:300]
            restored = False
            try:
                if started:
                    runner.stop(BROWSER)
                    runner.rename(BROWSER, BROWSER + "-failed-build-" + job_id)
                elif runner.inspect_recovery(candidate) is not None:
                    runner.rename(candidate, BROWSER + "-failed-build-" + job_id)
                if moved:
                    runner.rename(backup, BROWSER)
                    runner.start(BROWSER)
                    restored = True
            except Exception as restore_error:
                reason += "; restore failed: " + scrub(str(restore_error), runner.secrets)[:200]
            job["browser_sync"] = {"status": "failed", "reason": reason, "restored": restored}
        finally:
            self._save(job)

    def _auto_restore(self, job):
        """Bring the exact captured predecessor back after a failed replacement; record either outcome."""
        failure = job["reason"]
        args = self.ui_publication.auto_restore_args(job)
        # Held throughout, as operator recovery does, so readers see the outcome with its record.
        with self.lock:
            try:
                # auto_restore_backend puts promoted settings back first (ui_publication._reconcile).
                result = self.ui_publication.auto_restore_backend(job)
                outcome = {"status": "restored", "restored_release_id": result.get("restored_release_id")}
                self._sync_browser(job)
                self._sync_worker(job)
                note = "; the captured predecessor containers were restored automatically and the candidates quarantined"
            except Exception as restore_error:
                outcome = {"status": "failed", "reason": scrub(str(restore_error), self.runner.secrets)[:300]}
                note = ("; automatic restoration did not complete (" + outcome["reason"] + "); reconcile with recover "
                        "restore_captured_backend request_id " + args["request_id"])
            if job["status"] == "running":
                job["status"] = "uncertain"
            job["automatic_rollback"] = {**outcome, "request_id": args["request_id"], "at": time.time()}
            job["reason"] = failure + note
            self._save(job)

    def stall_watch(self, now=None):
        """Log once per quiet spell each running job idle past STALL_SECONDS; progress shows the same reading."""
        now = time.time() if now is None else now
        with self.lock:
            idle = [(job["job_id"], job.get("phase"), idle_seconds(job, now)) for job in self.jobs.values()
                    if job.get("status") == "running"]
        logged = self.__dict__.setdefault("_stalls_logged", {})
        stalled = []
        for job_id, phase, seconds in idle:
            spell = round(now - seconds)
            if seconds > STALL_SECONDS and logged.get(job_id) != spell:
                logged[job_id] = spell
                broker_log(f"job {job_id} ({phase}) issued no command and reported nothing for {seconds}s")
                stalled.append(job_id)
        return stalled

    def request_shutdown(self):
        with self.lock:
            self.stopping = True
            if hasattr(self.runner, "cancel"):
                self.runner.cancel.set()
            for job in self.jobs.values():
                # Startup keeps a queued isolated release that has not started; revoking it
                # here would make it fail on its first lease check after the restart.
                if job["status"] == "queued" and job.get("isolated") and not job.get("effects_started"):
                    continue
                # A release waiting in a merged build has no effect of its own: the stopping group sends it back to
                # the queue (_merge_failed), so it keeps its authority across the restart.
                if job["status"] == "running" and job.get("phase") == "batched_waiting" and scheduler_module.merge_member(job):
                    continue
                # A queued check that never started is rebuilt after the restart (_restore_queued_check).
                if job["status"] == "queued" and job.get("operation") == "check" and scheduler_module.never_started(job):
                    continue
                # A running check has no live effect: it stays running so the restarted broker queues it again.
                if (job["status"] == "running" and job.get("operation") == "check" and not job.get("effects_started")
                        and not job.get("cancel_request")):
                    job["shutdown_requeue"] = True
                    self._save(job)
                    continue
                if job["status"] in ("queued", "running"):
                    job["revoked"] = True
                    self._save(job)

    def shutdown(self):
        if hasattr(self,"resources"):self.resources.close()
        self.performance.shutdown()
        self.pool.shutdown(wait=True)
        self.ui_pool.shutdown(wait=True)
        # Unblock notices post on boards off the save path; let them finish before the state goes away.
        for notice in self.__dict__.get("_notices",[]):notice.join(timeout=5)
        if self.lease is not None:
            os.close(self.lease)
            self.lease = None


SLOW_REQUEST_SECONDS = 10
# Read-only operations an operator caller may share with an identical in-flight request.
COALESCED_READS = {"v3_build_status", "v3_build_progress", "v3_worker_job", "v3_build_leftovers",
                   "build_work.status", "build_work.reservations", "v3_build_work.status"}


async def serve(broker, listener):
    inflight = {}
    async def client(reader, writer):
        request = None
        try:
            sock = writer.get_extra_info("socket")
            _, uid, _ = struct.unpack("3i", sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            if uid not in (CONFIG["service_uid"],CONFIG["app_uid"]):
                raise ValueError("broker caller identity denied")
            raw = await asyncio.wait_for(reader.readline(), 5)
            if len(raw) > 2 * 1024 * 1024 or not raw.endswith(b"\n"):
                raise ValueError("bounded request required")
            request = json.loads(raw)
            if uid == CONFIG["service_uid"]:
                # A restricted key's forced command names its identity; the service account alone can.
                operator = request.pop("operator", scheduler_module.LOCAL_OPERATOR)
                if operator not in scheduler_module.LOCAL_OPERATORS:
                    raise ValueError("unknown operator identity")
                if set(request) - {"id", "name", "arguments"} or request.get("name") not in ("build_work", "file_list", "file_read", "file_search", "file_edit", "file_write", "v3_build_work", "v3_build_status", "v3_worker_job", "v3_source_prepare", "v3_source_apply", "v3_source_apply_prepared", "v3_source_receipt", "v3_source_read", "v3_source_list", "v3_source_read_batch", "v3_source_search", "v3_cargo_task", "build_service_maintenance", "workspace_seed", "source_review", "source_patch", "v3_workspace_status", "v3_workspace_action", "v3_build_adopt_release", "v3_build_mark_not_installed", "v3_build_uncertain_check", "v3_build_rebuild_checkout", "v3_build_cancel", "v3_build_leftovers", "v3_build_leftover_review", "v3_build_retention_clearance", "performance_work", "v3_build_progress", "build_service_sidekick", "v3_production"):
                    raise ValueError("local caller operation denied")
                request["workspace"] = LOCAL_WORKSPACE
                request["trusted"] = {"user_id": operator, "session_id": LOCAL_WORKSPACE,
                    "lease_until": time.time() + 4 * 3600,
                    "access_fingerprint": hashlib.sha256(b"local-codex-build").hexdigest(),
                    "local_caller": True}
            elif request.get("trusted", {}).get("local_caller") is not None:
                raise ValueError("local authority cannot be supplied by the app")
            action = (request.get("arguments") or {}).get("action") if isinstance(request.get("arguments"), dict) else None
            label = request_key(request.get("name"), action)
            started, read, written = time.monotonic(), *_process_io()
            try:
                # Operator tools retry after a timeout while the first read still runs; identical reads share it.
                key = (canonical([request.get("name"), request.get("arguments")])
                       if uid == CONFIG["service_uid"] and label in COALESCED_READS else None)
                work = inflight.get(key) if key else None
                if work is None:
                    def arrived(request, at=time.time()):
                        _ARRIVAL.at = at
                        try:
                            return broker.handle(request)
                        finally:
                            _ARRIVAL.at = None
                    work = asyncio.ensure_future(asyncio.to_thread(call_labelled, label, arrived, request))
                    if key:
                        inflight[key] = work
                        work.add_done_callback(lambda _, key=key: inflight.pop(key, None))
                # A caller that disconnects must not cancel work another caller shares.
                result = await asyncio.shield(work)
            finally:
                elapsed = time.monotonic() - started
                if elapsed > SLOW_REQUEST_SECONDS:
                    # Requests share the broker lock, so one slow request stalls the rest; leave a dated trace.
                    broker_log("slow broker request " + label + " took " + str(round(elapsed, 1)) + "s")
                record_request(request.get("name"), elapsed,
                               *(now - before for now, before in zip(_process_io(), (read, written))), action=action)
            response = {"id": request.get("id"), "status": "success", "output": result}
        except Exception as error:
            details = getattr(error, "details", scrub(str(error), broker.runner.secrets))
            response = {"id": request.get("id") if isinstance(request, dict) else None,
                        "status": "failed", "output": details,
                        "error_kind": rejection_kind(error, details)}
            if getattr(error, "no_effect", False):
                # The raise site proved nothing changed, so a repeat is not a duplicate.
                response["no_effect"] = True
        writer.write(canonical(response) + b"\n")
        await writer.drain()
        writer.close()
        await writer.wait_closed()
    # Root bound this inherited descriptor through its retained directory FD.
    # That /proc/self/fd address is not valid in the unprivileged child, and
    # Python 3.13+ socket cleanup tries to stat it. The supervisor owns cleanup.
    options = {"cleanup_socket": False} if "cleanup_socket" in inspect.signature(asyncio.get_running_loop().create_unix_server).parameters else {}
    server = await asyncio.start_unix_server(
        client, sock=listener, limit=2 * 1024 * 1024 + 8192, **options)
    async with server:
        await server.serve_forever()


def main():
    """Validate structured operator input and call the existing authenticated broker transport."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--listener-fd", type=int, required=True)
    parser.add_argument("--snapshot-helper")
    parser.add_argument("--snapshot-socket")
    arguments = parser.parse_args()
    if os.geteuid() != CONFIG["service_uid"]:
        raise SystemExit("broker must run as its configured service identity with a protected inherited listener")
    listener = socket.socket(fileno=arguments.listener_fd)
    if listener.family != socket.AF_UNIX:
        raise SystemExit("Unix listener required")
    broker = Broker(runner=Runner(snapshot_helper=arguments.snapshot_helper, snapshot_socket=arguments.snapshot_socket))
    # Accepted but unread keys: a warning only, so an operator does not tune a setting that does nothing.
    for key in _config_module.ignored_keys(CONFIG):
        broker_log("config key " + key + " is ignored (nothing reads it; failed releases keep claims for "
                   "scheduler.park_after_minutes); remove it from the installation config")
    # A changed `container_capacity` takes effect at broker start: running app containers are
    # updated live (no restart, no rebuild); only a cap added back after a live removal waits.
    for name in (*TARGETS, BROWSER):
        try:
            outcome = broker.runner.apply_capacity(name)
            if outcome:
                print("Container capacity " + outcome["role"] + ": " + ("updated" if outcome["updated"] else "unchanged")
                      + ("; processor cap waits for the next deploy" if outcome["cap_waits_for_deploy"] else ""), flush=True)
        except Exception:
            print("Container capacity update deferred", flush=True)
    async def run():
        task = asyncio.create_task(serve(broker, listener))
        async def notice_postprocess():
            while True:
                try:
                    await asyncio.to_thread(call_labelled, "reconcile_leftovers", broker.reconcile_leftovers)
                except Exception:
                    print("Leftover notice reconciliation deferred", flush=True)
                try:
                    result = await asyncio.to_thread(call_labelled, "prune_check_caches", broker.prune_check_caches)
                    if result.get("removed"):
                        print("Check-cache pruning: " + str(len(result["removed"])) + " folders removed", flush=True)
                except Exception:
                    # Fixed diagnostic only: Docker inspection contains private configuration.
                    print("Check-cache pruning deferred", flush=True)
                try:
                    commit = await asyncio.to_thread(call_labelled, "commit_live_files", broker.commit_live_files)
                    if commit:
                        print("Live file edits committed as " + commit[:12], flush=True)
                except Exception:
                    print("Live file commit deferred", flush=True)
                try:
                    await asyncio.to_thread(call_labelled, "scheduler_housekeeping", broker.scheduler_housekeeping)
                except Exception:
                    print("Scheduler housekeeping deferred", flush=True)
                try:
                    await asyncio.to_thread(call_labelled, "steward_tick", broker.steward_tick)
                except Exception:
                    print("Steward event spool deferred", flush=True)
                try:
                    await asyncio.to_thread(call_labelled, "stall_watch", broker.stall_watch)
                except Exception:
                    print("Stall watch deferred", flush=True)
                try:
                    broker.uncertain_watch_start()
                except Exception:
                    print("Uncertain release check deferred", flush=True)
                try:
                    await asyncio.to_thread(write_performance, broker.work_dir / "performance.json")
                except Exception:
                    print("Broker timings unavailable", flush=True)
                await asyncio.sleep(60)
        notices = asyncio.create_task(notice_postprocess())
        def stop():
            broker.request_shutdown()
            task.cancel()
        loop = asyncio.get_running_loop()
        for signum in (signal.SIGTERM, signal.SIGINT):
            loop.add_signal_handler(signum, stop)
        try:
            await task
        except asyncio.CancelledError:
            pass
        finally:
            notices.cancel()
            await asyncio.gather(notices, return_exceptions=True)
    try:
        asyncio.run(run())
    finally:
        broker.request_shutdown()
        broker.shutdown()


if __name__ == "__main__":
    main()
