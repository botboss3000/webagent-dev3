# Session scripts

## Usage

- Save a named sequence of read-only or Browser Control tool calls.
- Scope session (default): for this conversation and its sub-agents, saved at once; the same name replaces it.
- Scope saved: propose a reusable script for later conversations with this agent; it is saved only after the user approves it on the Artifacts page.
- A step that would need approval is refused

A session script is a named list of tool calls saved for this conversation tree: the
top-level conversation and every sub-agent session started from it, at any depth. Save
one when you or your sub-agents will run the same sequence more than once, for example
the same set of browser screenshots for several design options.

- `script_save {name, description, steps:[{tool, arguments}], params:[{name, description}]}` stores it
  for the tree; saving the same name again replaces it. Up to 20 steps and 100 scripts per
  tree (live limits in `loop-runtime.json`).
- `script_list {}` shows the tree's session scripts and this agent's saved scripts, each with
  its `scope`, name, description and params (long descriptions are cut to one line), and
  names saved-script proposals still awaiting approval.
- `script_run {name, args:{param: "text"}}` runs the steps in order and returns each
  step's result. It stops at the first step that fails; screenshots from steps attach as
  they do for direct calls. A session script runs before a saved one of the same name;
  pass `scope` to choose.

## Saved scripts

A saved script lasts across conversations: this user and this agent only, never other
users or agents. You decide the scope:

- Specific to the current work (this page, this design round, this conversation's IDs):
  keep it a session script.
- Reusable in later conversations with this agent: `script_save` with `"scope":"saved"`.
  This only proposes it. Nothing is saved until the user approves it on the agent's
  Artifacts page (the result's `review` route); tell them it is waiting. A new proposal
  with the same name replaces your earlier pending one, and approving it replaces the
  saved script. Up to 50 saved scripts per agent (live limit in `loop-runtime.json`).

Until it is approved, save the same steps as a session script if you need them now. Write
saved scripts with no conversation-specific values: everything that varies is a param.
The user can delete a saved script at any time.

`{{param}}` placeholders inside argument strings are replaced with the run's `args` text.
Arguments only fill text: they cannot add steps or choose tools.

Steps may be read-only tools and Browser Control tools (`browser_read`, `browser_input`,
`browser_test`, including their `script` action; never `browser_sign_in`). Saving refuses a step whose tool is a write outside that
set or would need approval here. Each step still runs through the normal permission
checks as if you called it: a script never gains permission, so a sub-agent whose
permissions differ may see a step denied.

Writing a script:

- Make anything that differs between callers a param: URLs, session or conversation IDs,
  labels, names. Never hard-code your own session or context.
- A session's browser can open only its own conversation. A script that views a conversation
  takes it as a param, and each caller passes its own: `/app?session_id=<your session id>`.
- Wait for what each step depends on, for example a `wait_for` visible step before reading
  or clicking something the page draws later.
- Keep it small and single-purpose. Keep the script description to one short sentence
  (about 150 characters) and describe each param in its own `description` (a few words).
- Test it once with `script_run` before telling sub-agents or siblings to use it.
- If a shared script does not fit your case, pass different args or save a variant under a
  new name; do not overwrite a script others use.

Sub-agents: the parent saves the script before starting them and names it in each
brief, with the args to pass. A sub-agent runs it with `script_run`; it does not need to
save its own copy. Session scripts are private to this user and agent and to this tree;
other conversations never see them, and they go away with the top-level conversation.
