---
status: wip
summary: Legacy backlog, partly done. One system prompt per bridge client.
---

# A system prompt in the bridge tailored to each client

## Status
partly done. Requested by the admin 2026-12-12 in session
`3a2ceb73-43b7-4926-a07c-f7be97f48513`. Released: job `73e91fa1`, where `OPENCODE_PROMPT`
names the native tools a headless run refuses and the WebAgent file tools to use instead.
Not yet checked live with a free OpenCode model. Open: fixes 1-3 (one prompt per client,
prompts kept next to each client's tool switches, bridge test).

## Category
feature, workflow friction

## Current state (verified 2026-12-12)
The harness bridge (`tools/harness-bridge/harness-bridge.py`) holds every instruction it
passes to a client, but only four prompt texts serve nine clients:

| Client | Prompt | Delivered by |
| --- | --- | --- |
| Claude | `AUTO_PROMPT` (line 273) | `--system-prompt` in `claude_command` (~2224); own tools limited to `--tools Read` |
| OpenCode | `OPENCODE_PROMPT` (line 278) | run config (`opencode_config`, ~610) |
| Kilo | `OPENCODE_PROMPT` | run config (`opencode_config`) |
| Freebuff | `FREEBUFF_PROMPT` | start of a new session's first message (`answer_freebuff`) |
| Codex | `CODEX_PROMPT` (~2533) | `-c developer_instructions=` (~2652); own tools off via `CODEX_OFF` |
| Antigravity | `ANTIGRAVITY_PROMPT = CODEX_PROMPT` (~2750) | first message (no system-prompt flag) |
| Gemini | `GEMINI_PROMPT = CODEX_PROMPT` (~2827) | |
| Grok | `GROK_PROMPT = CODEX_PROMPT` (~2901) | `--system-prompt-override` (~2946), `--tools mcp__webagent` |
| Copilot | `COPILOT_PROMPT = CODEX_PROMPT` (~2972) | long prompt written as the chat folder's `AGENTS.md` (~3056-3085), deleted after |

## Symptom
- The shared prompts do not tell a model what its own client actually offers. `CODEX_PROMPT`
  says "the tools of the MCP server named webagent" and "Never run shell commands or read
  files on this computer" for five clients whose tool naming and native tools differ.
- `OPENCODE_PROMPT` says "Never use your other tools: every use is rejected" without naming
  them. Free `opencode/` models keep their own tools at "ask" (`opencode_config`), which a
  headless run cannot answer, so the model spends steps on refused `grep` calls
  ("permission requested: external_directory …; cannot ask the user for permission",
  session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84` turns 77 and 92) before falling back to
  `webagent_file_search`. See
  [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md) item 1.
- Prompt text sits in one-line constants spread through a 4,000-line script, away from each
  client's tool switches, so a switch change can leave its prompt wrong.

## Proposed fix
1. One prompt per client, built from a shared core (act as the agent's model, tool hand-off,
   end the turn after tool calls, final text is the reply) plus a per-client part stating:
   - the exact name form of WebAgent tools in that client (`mcp__harness__<name>`,
     `webagent_<name>`, the `webagent` MCP server);
   - the client's own tools by name and what happens if used (switched off, refused, or
     "ask" that always fails), and the WebAgent tool to use instead (`file_search` for
     grep/glob, `file_read` for read, `shell` for bash);
   - client specifics already in code: images as files to Read (Claude), first-message delivery
     (Antigravity, Freebuff), `AGENTS.md`
     length handling (Copilot).
2. Keep the prompts in the bridge itself, in one table keyed by client next to each
   client's tool switches (`--tools`, `CODEX_OFF`, `opencode_config` permissions), so a
   prompt and its switches change together. WebAgent's agent instructions stay separate.
3. A bridge test that builds each client's command or config and checks it carries that
   client's prompt, and that each prompt names the native tools its config leaves
   refusable (for free OpenCode models: grep, glob, read, bash and the rest set to "ask").

## Unknowns
- Where bridge tests live, if any; find them before adding one.
- The full list of native tools each client exposes per version (OpenCode, Gemini,
  Copilot); read each client's config builder and help output rather than guessing.

## Acceptance
- Each client gets its own prompt (test above).
- A free OpenCode model asked to search code calls `webagent_file_search` first, with no
  refused native call in the run (bridge log shows no "permission requested").
- Claude, Codex and Grok runs behave as before (no new refused calls).

## Release lane
Bridge script (`tools/harness-bridge/`), non-Rust; check the live_plugin_publication skill
for how the bridge ships, and restart the bridge after release.

## Pitfalls
- Prompts are not enforcement: keep the hard switches (`--tools Read`, `CODEX_OFF`,
  OpenCode "deny" for paid models). Do not set free OpenCode models to "deny": the code
  comment says they then likely stop answering, so their prompt carries the rule.
- Keep each prompt short; it is sent on every fresh session.
- Antigravity's prompt is a user message, not a system prompt; word it so the model does
  not answer it as the user's request.

Back to the [improvement specs](README.md).
